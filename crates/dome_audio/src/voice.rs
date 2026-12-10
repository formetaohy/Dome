use crate::denormal;
use crate::slew::{GAIN_RAMP_FRAMES, Slew};
use crate::sound::Channels;
use crate::source::Input;
use std::f32::consts::{FRAC_PI_4, TAU};

const MIN_PITCH: f32 = 0.01;
const MAX_PITCH: f32 = 16.0;
const MIN_GAIN: f32 = 0.0;
const MAX_GAIN: f32 = 8.0;
const FADE_STEP: f32 = 1.0 / 256.0;
const FADE_FRAMES: f64 = 256.0;
const STALL_SECONDS: u64 = 2;

pub(crate) struct Settings {
    pub(crate) gain: f32,
    pub(crate) pan: f32,
    pub(crate) cutoff: f32,
    pub(crate) looping: bool,
    pub(crate) pitch: f32,
    pub(crate) start: u64,
}

pub(crate) struct Voice {
    input: Input,
    rate: u32,
    cursor: f64,
    step: Slew,
    pitch: f32,
    looping: bool,
    gain: f32,
    pan: f32,
    cutoff: f32,
    alpha: f32,
    states: [f32; 2],
    left: Slew,
    right: Slew,
    fade: f32,
    fading: bool,
    starved: u64,
    stalled: u64,
}

impl Voice {
    pub(crate) fn new(input: Input, settings: Settings, rate: u32) -> Self {
        let pitch = pitch_of(settings.pitch);
        let step = f64::from(input.sample_rate()) / f64::from(rate) * f64::from(pitch);
        let fade = fade_frames(input.end(), step) as f32;
        let cursor = input.origin(settings.start);
        let mut voice = Self {
            input,
            rate,
            cursor,
            step: Slew::new(step as f32, GAIN_RAMP_FRAMES),
            pitch,
            looping: settings.looping,
            gain: finite(settings.gain, MIN_GAIN, MAX_GAIN, 0.0),
            pan: finite(settings.pan, -1.0, 1.0, 0.0),
            cutoff: settings.cutoff,
            alpha: 1.0,
            states: [0.0; 2],
            left: Slew::new(0.0, fade),
            right: Slew::new(0.0, fade),
            fade: 1.0,
            fading: false,
            starved: 0,
            stalled: 0,
        };
        voice.aim();
        voice
    }

    pub(crate) fn replace(&mut self, input: Input, seek: u64, looping: bool) -> Input {
        let step = self.step_of(f64::from(input.sample_rate()));
        self.step.snap(step as f32);
        self.cursor = input.origin(seek);
        self.looping = looping;
        let held = std::mem::replace(&mut self.input, input);
        self.aim();
        held
    }

    pub(crate) fn release(self) -> Input {
        self.input
    }

    pub(crate) fn stop(&mut self) {
        self.fading = true;
    }

    pub(crate) fn position(&self) -> u64 {
        self.input.playhead(self.cursor)
    }

    pub(crate) fn starved(&self) -> u64 {
        self.starved
    }

    pub(crate) fn ready(&self) -> bool {
        self.input.ready()
    }

    pub(crate) fn update(&mut self, gain: f32, pan: f32, cutoff: f32, pitch: f32) {
        self.gain = finite(gain, MIN_GAIN, MAX_GAIN, 0.0);
        self.pan = finite(pan, -1.0, 1.0, 0.0);
        self.cutoff = cutoff;
        self.pitch = pitch_of(pitch);
        let step = self.step_of(f64::from(self.input.sample_rate()));
        self.step.set(step as f32);
        self.aim();
    }

    pub(crate) fn flush(&mut self) {
        denormal::flush(&mut self.states[0]);
        denormal::flush(&mut self.states[1]);
    }

    fn step_of(&self, sample_rate: f64) -> f64 {
        sample_rate / f64::from(self.rate) * f64::from(self.pitch)
    }

    fn aim(&mut self) {
        let (left, right) = self.targets();
        self.left.set(left);
        self.right.set(right);
    }

    pub(crate) fn mix(&mut self, out: &mut [f32]) -> bool {
        let frames = out.len() / 2;
        if frames == 0 {
            return false;
        }
        self.alpha = if self.cutoff.is_finite() && self.cutoff > 0.0 {
            let alpha = 1.0 - (-TAU * self.cutoff / self.rate as f32).exp();
            alpha.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut finished = false;
        let mut fade = self.fade;
        let held_step = f64::from(self.step.value());
        let end = if self.looping { None } else { self.input.end() };
        let span = end.map_or(0.0, |end| fade_frames(Some(end), held_step));
        let mut remaining = end.map_or(f64::INFINITY, |end| (end - self.cursor) / held_step);
        let wrap = self.looping.then(|| self.input.seam()).flatten();
        for frame in 0..frames {
            if self.input.finished(self.cursor, self.looping) {
                finished = true;
                break;
            }
            let tail = if span > 0.0 {
                (remaining / span).clamp(0.0, 1.0) as f32
            } else {
                1.0
            };
            let Some(held) = self.input.sample(self.cursor, self.looping) else {
                self.starved = self.starved.saturating_add(1);
                self.stalled = self.stalled.saturating_add((frames - frame) as u64);
                if self.stalled > STALL_SECONDS * u64::from(self.rate) {
                    self.input.stall_out(STALL_SECONDS);
                    finished = true;
                }
                break;
            };
            self.stalled = 0;
            let left = self.left.advance();
            let right = self.right.advance();
            self.states[0] += self.alpha * (held[0] - self.states[0]);
            self.states[1] += self.alpha * (held[1] - self.states[1]);
            out[frame * 2] += self.states[0] * left * fade * tail;
            out[frame * 2 + 1] += self.states[1] * right * fade * tail;
            self.cursor += f64::from(self.step.advance());
            remaining -= 1.0;
            if self.fading {
                fade -= FADE_STEP;
                if fade <= 0.0 {
                    fade = 0.0;
                    finished = true;
                    break;
                }
            }
            if let Some(seam) = wrap
                && self.cursor >= seam.period as f64
            {
                self.cursor = seam.rewrap(self.cursor);
            }
        }
        self.fade = fade;
        finished
    }

    fn targets(&self) -> (f32, f32) {
        match self.input.channels() {
            Channels::Mono => {
                let angle = (self.pan + 1.0) * FRAC_PI_4;
                (self.gain * angle.cos(), self.gain * angle.sin())
            }
            Channels::Stereo => (
                self.gain * (1.0 - self.pan).min(1.0),
                self.gain * (1.0 + self.pan).min(1.0),
            ),
        }
    }
}

fn fade_frames(end: Option<f64>, step: f64) -> f64 {
    end.map_or(FADE_FRAMES, |end| FADE_FRAMES.min(end / step * 0.5))
        .max(1.0)
}

fn pitch_of(pitch: f32) -> f32 {
    if pitch.is_finite() {
        pitch.clamp(MIN_PITCH, MAX_PITCH)
    } else {
        1.0
    }
}

fn finite(value: f32, low: f32, high: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

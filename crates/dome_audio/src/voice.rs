use crate::denormal;
use crate::playback::State;
use crate::slew::{GAIN_RAMP_FRAMES, Slew};
use crate::source::Input;
use crate::stream::Halt;
use std::f32::consts::{FRAC_PI_4, TAU};

const MIN_PITCH: f32 = 0.01;
const MAX_PITCH: f32 = 16.0;
const MIN_GAIN: f32 = 0.0;
const MAX_GAIN: f32 = 8.0;
const FADE_STEP: f32 = 1.0 / 256.0;
const FADE_FRAMES: f64 = 256.0;
const TIMEOUT_SECONDS: u64 = 2;
const CUTOFF_STRIDE: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    Priming { waited: u64 },
    Playing { stalled: u64 },
    Ended,
}

impl Stage {
    fn of(input: &Input) -> Self {
        if input.ready() {
            Self::Playing { stalled: 0 }
        } else {
            Self::Priming { waited: 0 }
        }
    }

    pub(crate) fn reported(self) -> State {
        match self {
            Self::Priming { .. } => State::Pending,
            Self::Playing { .. } => State::Playing,
            Self::Ended => State::Finished,
        }
    }

    pub(crate) fn ended(self) -> bool {
        matches!(self, Self::Ended)
    }
}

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
    cut: Slew,
    alpha: f32,
    states: [f32; 2],
    left: Slew,
    right: Slew,
    fade: f32,
    fading: bool,
    starved: u64,
    stage: Stage,
}

impl Voice {
    pub(crate) fn new(input: Input, settings: Settings, rate: u32) -> Self {
        let pitch = pitch_of(settings.pitch);
        let step = f64::from(input.sample_rate()) / f64::from(rate) * f64::from(pitch);
        let fade = fade_frames(input.end(), step) as f32;
        let cursor = input.origin(settings.start);
        let stage = Stage::of(&input);
        let mut voice = Self {
            input,
            rate,
            cursor,
            step: Slew::new(step as f32, GAIN_RAMP_FRAMES),
            pitch,
            looping: settings.looping,
            gain: finite(settings.gain, MIN_GAIN, MAX_GAIN, 0.0),
            pan: finite(settings.pan, -1.0, 1.0, 0.0),
            cut: Slew::new(cutoff_of(settings.cutoff, rate), GAIN_RAMP_FRAMES),
            alpha: 1.0,
            states: [0.0; 2],
            left: Slew::new(0.0, fade),
            right: Slew::new(0.0, fade),
            fade: 1.0,
            fading: false,
            starved: 0,
            stage,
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
        self.stage = Stage::of(&self.input);
        self.aim();
        held
    }

    pub(crate) fn release(self) -> Input {
        self.input
    }

    pub(crate) fn stop(&mut self) {
        self.fading = true;
        self.stage = match self.stage {
            Stage::Priming { .. } => Stage::Ended,
            stage => stage,
        };
    }

    pub(crate) fn position(&self) -> u64 {
        self.input.playhead(self.cursor)
    }

    pub(crate) fn starved(&self) -> u64 {
        self.starved
    }

    pub(crate) fn reported(&self) -> State {
        self.stage.reported()
    }

    pub(crate) fn update(&mut self, gain: f32, pan: f32, cutoff: f32, pitch: f32) {
        self.gain = finite(gain, MIN_GAIN, MAX_GAIN, 0.0);
        self.pan = finite(pan, -1.0, 1.0, 0.0);
        self.cut.set(cutoff_of(cutoff, self.rate));
        self.pitch = pitch_of(pitch);
        let step = self.step_of(f64::from(self.input.sample_rate()));
        self.step.set(step as f32);
        self.aim();
    }

    pub(crate) fn flush(&mut self) {
        denormal::flush(&mut self.states[0]);
        denormal::flush(&mut self.states[1]);
    }

    pub(crate) fn advance(&mut self, out: &mut [f32]) -> Stage {
        let frames = out.len() / 2;
        if frames == 0 {
            return self.stage;
        }
        match self.stage {
            Stage::Priming { waited } => {
                if self.input.ready() {
                    self.play(out, 0)
                } else {
                    self.await_frames(waited, frames as u64)
                }
            }
            Stage::Playing { stalled } => self.play(out, stalled),
            Stage::Ended => Stage::Ended,
        }
    }

    fn await_frames(&mut self, waited: u64, frames: u64) -> Stage {
        let waited = waited.saturating_add(frames);
        self.stage = if waited > TIMEOUT_SECONDS * u64::from(self.rate) {
            self.input.halt(Halt::Priming(TIMEOUT_SECONDS));
            Stage::Ended
        } else {
            Stage::Priming { waited }
        };
        self.stage
    }

    fn play(&mut self, out: &mut [f32], mut stalled: u64) -> Stage {
        let frames = out.len() / 2;
        self.alpha = self.coefficient(self.cut.value());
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
                stalled = stalled.saturating_add((frames - frame) as u64);
                if stalled > TIMEOUT_SECONDS * u64::from(self.rate) {
                    self.input.halt(Halt::Starved(TIMEOUT_SECONDS));
                    finished = true;
                }
                break;
            };
            stalled = 0;
            if frame.is_multiple_of(CUTOFF_STRIDE) {
                self.cut.chase(CUTOFF_STRIDE);
                self.alpha = self.coefficient(self.cut.value());
            }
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
        self.stage = if finished {
            Stage::Ended
        } else {
            Stage::Playing { stalled }
        };
        self.stage
    }

    fn coefficient(&self, cutoff: f32) -> f32 {
        if cutoff.is_finite() && cutoff > 0.0 {
            (1.0 - (-TAU * cutoff / self.rate as f32).exp()).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    fn step_of(&self, sample_rate: f64) -> f64 {
        sample_rate / f64::from(self.rate) * f64::from(self.pitch)
    }

    fn aim(&mut self) {
        let (left, right) = self.targets();
        self.left.set(left);
        self.right.set(right);
    }

    fn targets(&self) -> (f32, f32) {
        pan_gains(self.pan, self.gain)
    }
}

fn pan_gains(pan: f32, gain: f32) -> (f32, f32) {
    let angle = (pan + 1.0) * FRAC_PI_4;
    (gain * angle.cos(), gain * angle.sin())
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

fn cutoff_of(cutoff: f32, rate: u32) -> f32 {
    if cutoff.is_finite() {
        cutoff.clamp(0.0, 4.0 * rate as f32)
    } else {
        4.0 * rate as f32
    }
}

fn finite(value: f32, low: f32, high: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::pan_gains;

    #[test]
    fn pan_law_holds_constant_power_at_every_position() {
        for pan in [-1.0, -0.5, 0.0, 0.3, 1.0] {
            let (left, right) = pan_gains(pan, 2.0);
            let power = left * left + right * right;
            assert!((power - 4.0).abs() < 1e-5, "pan {pan} power {power}");
        }
    }

    #[test]
    fn pan_extremes_and_center_match_the_single_law() {
        let (left, right) = pan_gains(-1.0, 2.0);
        assert_eq!(left, 2.0);
        assert_eq!(right, 0.0);
        let (left, right) = pan_gains(0.0, 2.0);
        assert!(
            (left - std::f32::consts::FRAC_1_SQRT_2 * 2.0).abs() < 1e-6,
            "{left}"
        );
        assert_eq!(left, right);
        let (left, right) = pan_gains(1.0, 2.0);
        assert!(left.abs() < 1e-6, "{left}");
        assert_eq!(right, 2.0);
    }
}

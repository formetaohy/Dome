use crate::biquad::{Biquad, Coefficients};
use crate::bus::{AudioCompressor, AudioFilter, AudioReverb, FilterKind, decibels};
use crate::denormal;
use crate::slew::{Slew, effect_ramp_frames, swap_ramp_frames};
use std::f32::consts::FRAC_PI_2;

const COEFFICIENT_FRAMES: usize = 16;

#[derive(Clone, Copy)]
pub(crate) struct Blend {
    amount: Slew,
}

impl Blend {
    fn new(enabled: bool, frames: f32) -> Self {
        Self {
            amount: Slew::new(if enabled { 1.0 } else { 0.0 }, frames),
        }
    }

    fn follow(&mut self, enabled: bool) {
        self.amount.set(if enabled { 1.0 } else { 0.0 });
    }

    fn settle(&mut self, enabled: bool) {
        self.amount.snap(if enabled { 1.0 } else { 0.0 });
    }

    fn weights(&mut self) -> (f32, f32) {
        let wet = self.amount.advance();
        (1.0 - wet, wet)
    }

    fn idle(self) -> bool {
        self.amount.value() == 0.0 && self.amount.target() == 0.0
    }
}

pub(crate) struct Filter {
    rate: u32,
    kind: FilterKind,
    biquad: Biquad,
    previous: Option<(Biquad, Coefficients)>,
    swap: Slew,
    enabled: Blend,
    frequency: Slew,
    q: Slew,
    gain_db: Slew,
    coefficients: Coefficients,
}

impl Filter {
    pub(crate) fn new(settings: &AudioFilter, rate: u32) -> Self {
        let frames = effect_ramp_frames(rate);
        Self {
            rate,
            kind: settings.kind(),
            biquad: Biquad::new(),
            previous: None,
            swap: Slew::new(1.0, swap_ramp_frames(rate)),
            enabled: Blend::new(settings.enabled(), frames),
            frequency: Slew::new(settings.frequency(), frames),
            q: Slew::new(settings.q(), frames),
            gain_db: Slew::new(settings.gain_db(), frames),
            coefficients: Coefficients::of(
                settings.kind(),
                settings.frequency(),
                settings.q(),
                settings.gain_db(),
                rate,
            ),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.biquad.reset();
        self.previous = None;
        self.swap.snap(1.0);
    }

    pub(crate) fn flush(&mut self) {
        self.biquad.flush();
        if let Some((previous, _)) = &mut self.previous {
            previous.flush();
        }
    }

    pub(crate) fn follow(&mut self, settings: &AudioFilter) {
        self.frequency.set(settings.frequency());
        self.q.set(settings.q());
        self.gain_db.set(settings.gain_db());
        self.enabled.follow(settings.enabled());
    }

    pub(crate) fn settle(&mut self, settings: &AudioFilter) {
        self.frequency.snap(settings.frequency());
        self.q.snap(settings.q());
        self.gain_db.snap(settings.gain_db());
        self.enabled.settle(settings.enabled());
        self.kind = settings.kind();
        self.coefficients = Coefficients::of(
            self.kind,
            settings.frequency(),
            settings.q(),
            settings.gain_db(),
            self.rate,
        );
        self.previous = None;
        self.swap.snap(1.0);
    }

    pub(crate) fn process(&mut self, settings: &AudioFilter, buffer: &mut [f32]) {
        if buffer.is_empty() {
            return;
        }
        if settings.kind() != self.kind {
            self.switch(settings);
        }
        self.follow(settings);
        if self.enabled.idle() {
            self.frequency.settle();
            self.q.settle();
            self.gain_db.settle();
            self.coefficients = Coefficients::of(
                self.kind,
                self.frequency.value(),
                self.q.value(),
                self.gain_db.value(),
                self.rate,
            );
            self.biquad = Biquad::new();
            self.previous = None;
            self.swap.snap(1.0);
            return;
        }
        let frames = buffer.len() / 2;
        let mut at = 0;
        while at < frames {
            let count = (frames - at).min(COEFFICIENT_FRAMES);
            let moved = self
                .frequency
                .chase(count)
                .max(self.q.chase(count))
                .max(self.gain_db.chase(count));
            if moved > 0 {
                self.coefficients = Coefficients::of(
                    self.kind,
                    self.frequency.value(),
                    self.q.value(),
                    self.gain_db.value(),
                    self.rate,
                );
            }
            self.run(&mut buffer[at * 2..(at + count) * 2]);
            at += count;
        }
        if self.swap.value() >= 1.0 {
            self.previous = None;
        }
    }

    fn switch(&mut self, settings: &AudioFilter) {
        self.previous = Some((
            std::mem::replace(&mut self.biquad, Biquad::new()),
            self.coefficients,
        ));
        self.kind = settings.kind();
        self.frequency.snap(settings.frequency());
        self.q.snap(settings.q());
        self.gain_db.snap(settings.gain_db());
        self.coefficients = Coefficients::of(
            self.kind,
            settings.frequency(),
            settings.q(),
            settings.gain_db(),
            self.rate,
        );
        self.swap.snap(0.0);
        self.swap.set(1.0);
    }

    fn run(&mut self, buffer: &mut [f32]) {
        let Self {
            biquad,
            previous,
            coefficients,
            swap,
            enabled,
            ..
        } = self;
        for [left, right] in buffer.as_chunks_mut::<2>().0 {
            let dry_left = *left;
            let dry_right = *right;
            let held_left = biquad.sample(0, dry_left, coefficients);
            let held_right = biquad.sample(1, dry_right, coefficients);
            let angle = swap.advance() * FRAC_PI_2;
            let (old_weight, new_weight) = (angle.cos(), angle.sin());
            let (wet_left, wet_right) = match previous {
                Some((previous, held)) => (
                    previous.sample(0, dry_left, held) * old_weight + held_left * new_weight,
                    previous.sample(1, dry_right, held) * old_weight + held_right * new_weight,
                ),
                None => (held_left, held_right),
            };
            let (dry_weight, wet_weight) = enabled.weights();
            *left = dry_left * dry_weight + wet_left * wet_weight;
            *right = dry_right * dry_weight + wet_right * wet_weight;
        }
    }
}

#[derive(Clone, Copy)]
struct Controls {
    threshold: f32,
    makeup: f32,
    attack: f32,
    release: f32,
    exponent: f32,
}

impl Controls {
    fn of(
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_db: f32,
        rate: u32,
    ) -> Self {
        Self {
            threshold: decibels(threshold_db),
            makeup: decibels(makeup_db),
            attack: coefficient(attack_ms, rate),
            release: coefficient(release_ms, rate),
            exponent: 1.0 / ratio - 1.0,
        }
    }

    fn blend(self, other: Self, amount: f32) -> Self {
        Self {
            threshold: self.threshold + (other.threshold - self.threshold) * amount,
            makeup: self.makeup + (other.makeup - self.makeup) * amount,
            attack: self.attack + (other.attack - self.attack) * amount,
            release: self.release + (other.release - self.release) * amount,
            exponent: self.exponent + (other.exponent - self.exponent) * amount,
        }
    }
}

pub(crate) struct Compressor {
    rate: u32,
    envelope: f32,
    threshold_db: Slew,
    ratio: Slew,
    attack_ms: Slew,
    release_ms: Slew,
    makeup_db: Slew,
    controls: Controls,
    enabled: Blend,
}

impl Compressor {
    pub(crate) fn new(settings: &AudioCompressor, rate: u32) -> Self {
        let frames = effect_ramp_frames(rate);
        Self {
            rate,
            envelope: 0.0,
            threshold_db: Slew::new(settings.threshold_db(), frames),
            ratio: Slew::new(settings.ratio(), frames),
            attack_ms: Slew::new(settings.attack_ms(), frames),
            release_ms: Slew::new(settings.release_ms(), frames),
            makeup_db: Slew::new(settings.makeup_db(), frames),
            controls: Controls::of(
                settings.threshold_db(),
                settings.ratio(),
                settings.attack_ms(),
                settings.release_ms(),
                settings.makeup_db(),
                rate,
            ),
            enabled: Blend::new(settings.enabled(), frames),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.envelope = 0.0;
    }

    pub(crate) fn flush(&mut self) {
        denormal::flush(&mut self.envelope);
    }

    pub(crate) fn follow(&mut self, settings: &AudioCompressor) {
        self.threshold_db.set(settings.threshold_db());
        self.ratio.set(settings.ratio());
        self.attack_ms.set(settings.attack_ms());
        self.release_ms.set(settings.release_ms());
        self.makeup_db.set(settings.makeup_db());
        self.enabled.follow(settings.enabled());
    }

    pub(crate) fn settle(&mut self, settings: &AudioCompressor) {
        self.threshold_db.snap(settings.threshold_db());
        self.ratio.snap(settings.ratio());
        self.attack_ms.snap(settings.attack_ms());
        self.release_ms.snap(settings.release_ms());
        self.makeup_db.snap(settings.makeup_db());
        self.controls = self.levels();
        self.enabled.settle(settings.enabled());
    }

    pub(crate) fn process(&mut self, settings: &AudioCompressor, buffer: &mut [f32]) {
        if buffer.is_empty() {
            return;
        }
        self.follow(settings);
        if self.enabled.idle() {
            self.threshold_db.settle();
            self.ratio.settle();
            self.attack_ms.settle();
            self.release_ms.settle();
            self.makeup_db.settle();
            self.envelope = 0.0;
            self.controls = self.levels();
            return;
        }
        let frames = buffer.len() / 2;
        let span = self
            .threshold_db
            .chase(frames)
            .max(self.ratio.chase(frames))
            .max(self.attack_ms.chase(frames))
            .max(self.release_ms.chase(frames))
            .max(self.makeup_db.chase(frames));
        let target = self.levels();
        let start = self.controls;
        let Self {
            envelope, enabled, ..
        } = self;
        for (at, [left, right]) in buffer.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let controls = if span == 0 || at >= span {
                target
            } else {
                start.blend(target, (at + 1) as f32 / span as f32)
            };
            let peak = left.abs().max(right.abs());
            let coefficient = if peak > *envelope {
                controls.attack
            } else {
                controls.release
            };
            *envelope = coefficient * *envelope + (1.0 - coefficient) * peak;
            let over = *envelope / controls.threshold;
            let gain = if over > 1.0 {
                over.powf(controls.exponent) * controls.makeup
            } else {
                controls.makeup
            };
            let (dry_weight, wet_weight) = enabled.weights();
            let dry_left = *left;
            let dry_right = *right;
            *left = dry_left * dry_weight + dry_left * gain * wet_weight;
            *right = dry_right * dry_weight + dry_right * gain * wet_weight;
        }
        self.controls = target;
    }

    fn levels(&self) -> Controls {
        Controls::of(
            self.threshold_db.value(),
            self.ratio.value(),
            self.attack_ms.value(),
            self.release_ms.value(),
            self.makeup_db.value(),
            self.rate,
        )
    }
}

fn coefficient(milliseconds: f32, rate: u32) -> f32 {
    (-1.0 / (milliseconds * 0.001 * rate as f32)).exp()
}

const COMB: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;
const INPUT_GAIN: f32 = 0.015;

struct Comb {
    buffer: Vec<f32>,
    cursor: usize,
    store: f32,
}

impl Comb {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length],
            cursor: 0,
            store: 0.0,
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.cursor = 0;
        self.store = 0.0;
    }

    fn flush(&mut self) {
        denormal::flush(&mut self.store);
        denormal::flush(&mut self.buffer[self.cursor]);
    }

    fn process(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let output = self.buffer[self.cursor];
        self.store = output * (1.0 - damping) + self.store * damping;
        self.buffer[self.cursor] = input + self.store * feedback;
        self.cursor = (self.cursor + 1) % self.buffer.len();
        output
    }
}

struct Allpass {
    buffer: Vec<f32>,
    cursor: usize,
}

impl Allpass {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length],
            cursor: 0,
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.cursor = 0;
    }

    fn flush(&mut self) {
        denormal::flush(&mut self.buffer[self.cursor]);
    }

    fn process(&mut self, input: f32) -> f32 {
        let stored = self.buffer[self.cursor];
        let output = -input + stored;
        self.buffer[self.cursor] = input + stored * 0.5;
        self.cursor = (self.cursor + 1) % self.buffer.len();
        output
    }
}

#[derive(Clone, Copy)]
struct Mix {
    feedback: f32,
    damping: f32,
    mix: f32,
}

impl Mix {
    fn of(room: f32, damping: f32, mix: f32) -> Self {
        Self {
            feedback: 0.28 + room * 0.7,
            damping: damping * 0.4,
            mix,
        }
    }

    fn blend(self, other: Self, amount: f32) -> Self {
        Self {
            feedback: self.feedback + (other.feedback - self.feedback) * amount,
            damping: self.damping + (other.damping - self.damping) * amount,
            mix: self.mix + (other.mix - self.mix) * amount,
        }
    }
}

pub(crate) struct Reverb {
    combs: [[Comb; 8]; 2],
    allpasses: [[Allpass; 4]; 2],
    room: Slew,
    damping: Slew,
    mix: Slew,
    controls: Mix,
    enabled: Blend,
}

impl Reverb {
    pub(crate) fn new(settings: &AudioReverb, rate: u32) -> Self {
        let frames = effect_ramp_frames(rate);
        let scale = rate as f32 / 44_100.0;
        let length = |samples: usize, spread: usize| {
            (((samples + spread) as f32) * scale).round().max(1.0) as usize
        };
        Self {
            combs: std::array::from_fn(|channel| {
                std::array::from_fn(|at| {
                    Comb::new(length(COMB[at], if channel == 1 { SPREAD } else { 0 }))
                })
            }),
            allpasses: std::array::from_fn(|channel| {
                std::array::from_fn(|at| {
                    Allpass::new(length(ALLPASS[at], if channel == 1 { SPREAD } else { 0 }))
                })
            }),
            room: Slew::new(settings.room(), frames),
            damping: Slew::new(settings.damping(), frames),
            mix: Slew::new(settings.mix(), frames),
            controls: Mix::of(settings.room(), settings.damping(), settings.mix()),
            enabled: Blend::new(settings.enabled(), frames),
        }
    }

    pub(crate) fn reset(&mut self) {
        for channel in &mut self.combs {
            for comb in channel {
                comb.reset();
            }
        }
        for channel in &mut self.allpasses {
            for allpass in channel {
                allpass.reset();
            }
        }
    }

    pub(crate) fn flush(&mut self) {
        for channel in &mut self.combs {
            for comb in channel {
                comb.flush();
            }
        }
        for channel in &mut self.allpasses {
            for allpass in channel {
                allpass.flush();
            }
        }
    }

    pub(crate) fn follow(&mut self, settings: &AudioReverb) {
        self.room.set(settings.room());
        self.damping.set(settings.damping());
        self.mix.set(settings.mix());
        self.enabled.follow(settings.enabled());
    }

    pub(crate) fn settle(&mut self, settings: &AudioReverb) {
        self.room.snap(settings.room());
        self.damping.snap(settings.damping());
        self.mix.snap(settings.mix());
        self.controls = Mix::of(settings.room(), settings.damping(), settings.mix());
        self.enabled.settle(settings.enabled());
    }

    pub(crate) fn process(&mut self, settings: &AudioReverb, buffer: &mut [f32]) {
        if buffer.is_empty() {
            return;
        }
        self.follow(settings);
        if self.enabled.idle() {
            self.room.settle();
            self.damping.settle();
            self.mix.settle();
            self.controls = Mix::of(self.room.value(), self.damping.value(), self.mix.value());
            self.reset();
            return;
        }
        let frames = buffer.len() / 2;
        let span = self
            .room
            .chase(frames)
            .max(self.damping.chase(frames))
            .max(self.mix.chase(frames));
        let target = Mix::of(self.room.value(), self.damping.value(), self.mix.value());
        let start = self.controls;
        let Self {
            combs,
            allpasses,
            enabled,
            ..
        } = self;
        for (at, [left, right]) in buffer.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let controls = if span == 0 || at >= span {
                target
            } else {
                start.blend(target, (at + 1) as f32 / span as f32)
            };
            let (dry_weight, wet_weight) = enabled.weights();
            let dry_left = *left;
            let dry_right = *right;
            let wet_left = wet(combs, allpasses, 0, dry_left, controls);
            let wet_right = wet(combs, allpasses, 1, dry_right, controls);
            let held_left = dry_left * (1.0 - controls.mix) + wet_left * controls.mix;
            let held_right = dry_right * (1.0 - controls.mix) + wet_right * controls.mix;
            *left = dry_left * dry_weight + held_left * wet_weight;
            *right = dry_right * dry_weight + held_right * wet_weight;
        }
        self.controls = target;
    }
}

fn wet(
    combs: &mut [[Comb; 8]; 2],
    allpasses: &mut [[Allpass; 4]; 2],
    channel: usize,
    input: f32,
    controls: Mix,
) -> f32 {
    let mut wet = 0.0;
    for comb in &mut combs[channel] {
        wet += comb.process(input * INPUT_GAIN, controls.feedback, controls.damping);
    }
    for allpass in &mut allpasses[channel] {
        wet = allpass.process(wet);
    }
    wet
}

pub(crate) const GAIN_RAMP_FRAMES: f32 = 256.0;
const EFFECT_RAMP_SECONDS: f32 = 0.02;
const SWAP_RAMP_SECONDS: f32 = 0.012;

pub(crate) fn effect_ramp_frames(rate: u32) -> f32 {
    rate as f32 * EFFECT_RAMP_SECONDS
}

pub(crate) fn swap_ramp_frames(rate: u32) -> f32 {
    rate as f32 * SWAP_RAMP_SECONDS
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Slew {
    value: f32,
    target: f32,
    step: f32,
    remaining: f32,
    frames: f32,
}

impl Slew {
    pub(crate) fn new(value: f32, frames: f32) -> Self {
        assert!(value.is_finite(), "a slew holds the value {value}");
        assert!(
            frames.is_finite() && frames > 0.0,
            "a slew walks its ramp over {frames} frames",
        );
        Self {
            value,
            target: value,
            step: 0.0,
            remaining: 0.0,
            frames,
        }
    }

    pub(crate) fn value(self) -> f32 {
        self.value
    }

    pub(crate) fn target(self) -> f32 {
        self.target
    }

    pub(crate) fn set(&mut self, target: f32) {
        assert!(target.is_finite(), "a slew aims at the value {target}");
        if target == self.target {
            return;
        }
        self.target = target;
        let distance = target - self.value;
        if distance == 0.0 {
            self.step = 0.0;
            self.remaining = 0.0;
            return;
        }
        self.step = distance / self.frames;
        self.remaining = self.frames;
    }

    pub(crate) fn snap(&mut self, value: f32) {
        assert!(value.is_finite(), "a slew snaps to the value {value}");
        self.value = value;
        self.target = value;
        self.step = 0.0;
        self.remaining = 0.0;
    }

    pub(crate) fn settle(&mut self) {
        self.value = self.target;
        self.step = 0.0;
        self.remaining = 0.0;
    }

    pub(crate) fn advance(&mut self) -> f32 {
        self.chase(1);
        self.value
    }

    pub(crate) fn chase(&mut self, frames: usize) -> usize {
        let moving = self.remaining.min(frames as f32);
        if moving <= 0.0 {
            return 0;
        }
        let moved = moving.ceil() as usize;
        self.remaining -= moved as f32;
        self.value = if self.remaining <= 0.0 {
            self.target
        } else {
            self.value + self.step * moved as f32
        };
        moved
    }
}

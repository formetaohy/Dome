const IDLE_FRAMES: u32 = 240;
const SPARE: u64 = 4;

#[derive(Clone, Copy, Default)]
pub(crate) struct Watermark {
    idle: u32,
}

impl Watermark {
    pub(crate) const fn new() -> Self {
        Self { idle: 0 }
    }

    pub(crate) fn due(&mut self, resident: u64, used: u64) -> bool {
        if resident <= used.saturating_mul(SPARE) {
            self.idle = 0;
            return false;
        }
        self.idle += 1;
        if self.idle < IDLE_FRAMES {
            return false;
        }
        self.idle = 0;
        true
    }
}

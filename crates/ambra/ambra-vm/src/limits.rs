use std::time::{Duration, Instant};

const DEFAULT_INSTRUCTIONS: usize = 4 << 20;
const CLOCK_STRIDE: u32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub instructions: usize,
    pub timeout: Option<Duration>,
}

impl Limits {
    pub const fn instructions(instructions: usize) -> Self {
        Self {
            instructions,
            timeout: None,
        }
    }

    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            instructions: DEFAULT_INSTRUCTIONS,
            timeout: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exhausted {
    Instructions { limit: usize },
    Timeout { timeout: Duration },
}

pub struct Budget {
    limits: Limits,
    remaining: usize,
    deadline: Option<(Instant, Duration)>,
    stride: u32,
    exhausted: Option<Exhausted>,
}

impl Budget {
    pub fn new(limits: Limits) -> Self {
        let deadline = limits.timeout.map(|timeout| {
            let now = Instant::now();
            let at = now.checked_add(timeout).unwrap_or(now);
            (at, timeout)
        });
        Self {
            limits,
            remaining: limits.instructions,
            deadline,
            stride: 0,
            exhausted: None,
        }
    }

    pub fn used(&self) -> usize {
        self.limits.instructions.saturating_sub(self.remaining)
    }

    pub fn exhausted(&self) -> bool {
        self.exhausted.is_some()
    }

    pub(crate) fn spend(&mut self) -> Result<(), Exhausted> {
        if self.remaining == 0 {
            let held = Exhausted::Instructions {
                limit: self.limits.instructions,
            };
            self.exhausted = Some(held);
            return Err(held);
        }
        self.remaining -= 1;
        if let Some((deadline, timeout)) = self.deadline {
            if self.stride == 0 {
                if Instant::now() >= deadline {
                    let held = Exhausted::Timeout { timeout };
                    self.exhausted = Some(held);
                    return Err(held);
                }
                self.stride = CLOCK_STRIDE;
            } else {
                self.stride -= 1;
            }
        }
        Ok(())
    }
}

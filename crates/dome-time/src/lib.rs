use std::num::NonZeroU32;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Elapsed(Duration);

impl Elapsed {
    pub fn new(span: Duration) -> Option<Self> {
        (!span.is_zero()).then_some(Self(span))
    }

    pub fn duration(self) -> Duration {
        self.0
    }

    pub fn seconds(self) -> f32 {
        self.0.as_secs_f32()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Step(Duration);

impl Step {
    pub fn from_hz(hz: f64) -> Self {
        assert!(
            hz.is_finite() && hz > 0.0,
            "a fixed step of {hz} hertz keeps no time",
        );
        Self::from_duration(Duration::from_secs_f64(1.0 / hz))
    }

    pub fn from_duration(span: Duration) -> Self {
        assert!(!span.is_zero(), "a fixed step of {span:?} spans no time",);
        Self(span)
    }

    pub fn duration(self) -> Duration {
        self.0
    }

    pub fn seconds(self) -> f32 {
        self.0.as_secs_f32()
    }

    pub fn budget(self, steps: NonZeroU32) -> Duration {
        self.0
            .checked_mul(steps.get())
            .expect("a fixed step budget spans the clock")
    }
}

impl From<Step> for Elapsed {
    fn from(step: Step) -> Self {
        Self(step.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    Restart,
    Elapsed(Elapsed),
}

impl Span {
    pub fn of(span: Option<Duration>) -> Self {
        match span.and_then(Elapsed::new) {
            Some(held) => Self::Elapsed(held),
            None => Self::Restart,
        }
    }

    pub fn elapsed(self) -> Option<Elapsed> {
        match self {
            Self::Restart => None,
            Self::Elapsed(held) => Some(held),
        }
    }
}

use dome_time::{Elapsed, Step};
use std::num::NonZeroU32;
use std::time::Duration;

pub struct Time {
    step: Step,
    budget: Duration,
    accumulator: Duration,
    span: Option<Elapsed>,
    elapsed: Duration,
    frame: u64,
}

impl Time {
    pub fn new(step: Step, steps: NonZeroU32) -> Self {
        Self {
            step,
            budget: step.budget(steps),
            accumulator: Duration::ZERO,
            span: None,
            elapsed: Duration::ZERO,
            frame: 0,
        }
    }

    pub fn step(&self) -> Step {
        self.step
    }

    pub fn span(&self) -> Elapsed {
        self.span
            .expect("an application advances its clock before it reads the span")
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    pub fn alpha(&self) -> f32 {
        self.accumulator.as_secs_f32() / self.step.duration().as_secs_f32()
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub(crate) fn advance(&mut self, span: Elapsed) -> u32 {
        let span = span.duration();
        self.elapsed = self.elapsed.saturating_add(span);
        let held = span.min(self.budget);
        self.span = Elapsed::new(held);
        self.accumulator = self.accumulator.saturating_add(held).min(self.budget);
        let steps = self.accumulator.as_nanos() / self.step.duration().as_nanos();
        u32::try_from(steps).expect("a clamped accumulator spans its step budget")
    }

    pub(crate) fn consume(&mut self) {
        self.accumulator = self
            .accumulator
            .checked_sub(self.step.duration())
            .expect("a stepped step draws on the accumulator it counted");
    }

    pub(crate) fn settle(&mut self) {
        self.frame += 1;
    }
}

impl dome_ecs::State for Time {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        state.feed_u64(self.step.duration().as_nanos() as u64);
        state.feed_u64(self.budget.as_nanos() as u64);
        state.feed_u64(self.accumulator.as_nanos() as u64);
        state.feed_u64(self.elapsed.as_nanos() as u64);
        state.feed_u64(self.frame);
        match self.span {
            Some(span) => {
                state.feed_bool(true);
                state.feed_u64(span.duration().as_nanos() as u64);
            }
            None => state.feed_bool(false),
        }
    }
}

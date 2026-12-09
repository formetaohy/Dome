use crate::denormal;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const CEILING: f32 = 0.999;
const LOOKAHEAD_MILLISECONDS: f32 = 5.0;
const RELEASE_MILLISECONDS: f32 = 60.0;

pub(crate) struct Limiter {
    reduction: Arc<AtomicU64>,
    delay: Vec<f32>,
    lookahead: usize,
    release: f32,
    envelope: f32,
    hold: usize,
    gain: f32,
    cursor: usize,
}

impl Limiter {
    pub(crate) fn new(rate: u32, reduction: Arc<AtomicU64>) -> Self {
        assert!(
            CEILING.is_finite() && (0.0..1.0).contains(&CEILING),
            "a limiter holds the ceiling {CEILING} below unity",
        );
        let span = rate as f32 * LOOKAHEAD_MILLISECONDS * 0.001;
        assert!(
            span.is_finite() && span > 0.0,
            "a limiter of {rate} hertz looks ahead over {span} frames",
        );
        let lookahead = span.round() as usize;
        assert!(
            lookahead >= 1,
            "a limiter of {rate} hertz looks ahead over {lookahead} frames",
        );
        let release = (-1.0 / (RELEASE_MILLISECONDS * 0.001 * rate as f32)).exp();
        assert!(
            release.is_finite() && release > 0.0 && release < 1.0,
            "a limiter of {rate} hertz releases over the factor {release}",
        );
        Self {
            reduction,
            delay: vec![0.0; lookahead * 2],
            lookahead,
            release,
            envelope: 0.0,
            hold: 0,
            gain: 1.0,
            cursor: 0,
        }
    }

    pub(crate) fn flush(&mut self) {
        denormal::flush(&mut self.envelope);
        denormal::flush(&mut self.gain);
        denormal::flush(&mut self.delay[self.cursor * 2]);
    }

    pub(crate) fn process(&mut self, frames: &mut [f32]) {
        let Self {
            reduction,
            delay,
            lookahead,
            release,
            envelope,
            hold,
            gain,
            cursor,
        } = self;
        let mut quietest = 1.0f32;
        for [left, right] in frames.as_chunks_mut::<2>().0 {
            let peak = left.abs().max(right.abs());
            if peak > CEILING {
                *envelope = envelope.max(peak);
                *hold = *lookahead;
            } else if *hold > 0 {
                *hold -= 1;
            } else {
                *envelope *= *release;
            }
            let target = if *envelope > CEILING {
                CEILING / *envelope
            } else {
                1.0
            };
            *gain = if target < *gain {
                target
            } else {
                *release * *gain + (1.0 - *release) * target
            };
            quietest = quietest.min(*gain);
            let at = *cursor * 2;
            let (held_left, held_right) = (delay[at], delay[at + 1]);
            delay[at] = *left;
            delay[at + 1] = *right;
            *cursor = if *cursor + 1 == *lookahead {
                0
            } else {
                *cursor + 1
            };
            *left = held_left * *gain;
            *right = held_right * *gain;
        }
        if quietest < 1.0 {
            reduction.fetch_max(u64::from((1.0 - quietest).to_bits()), Ordering::Relaxed);
        }
    }
}

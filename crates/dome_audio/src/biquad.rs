use crate::bus::FilterKind;
use crate::denormal;
use std::f32::consts::TAU;

#[derive(Clone, Copy)]
pub(crate) struct Coefficients {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Coefficients {
    pub(crate) fn of(kind: FilterKind, frequency: f32, q: f32, gain_db: f32, rate: u32) -> Self {
        let rate = rate as f32;
        let frequency = frequency.min(rate * 0.45).max(20.0);
        let q = if q.is_finite() { q.max(0.1) } else { 0.707 };
        let gain_db = if gain_db.is_finite() { gain_db } else { 0.0 };
        let omega = TAU * frequency / rate;
        let cos = omega.cos();
        let sin = omega.sin();
        let alpha = sin / (2.0 * q);
        let a = 10.0f32.powf(gain_db / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            FilterKind::LowPass => (
                (1.0 - cos) / 2.0,
                1.0 - cos,
                (1.0 - cos) / 2.0,
                1.0 + alpha,
                -2.0 * cos,
                1.0 - alpha,
            ),
            FilterKind::HighPass => (
                (1.0 + cos) / 2.0,
                -(1.0 + cos),
                (1.0 + cos) / 2.0,
                1.0 + alpha,
                -2.0 * cos,
                1.0 - alpha,
            ),
            FilterKind::BandPass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            FilterKind::Peaking => (
                1.0 + alpha * a,
                -2.0 * cos,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos,
                1.0 - alpha / a,
            ),
            FilterKind::LowShelf => {
                let root = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + root),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - root),
                    (a + 1.0) + (a - 1.0) * cos + root,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - root,
                )
            }
            FilterKind::HighShelf => {
                let root = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + root),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - root),
                    (a + 1.0) - (a - 1.0) * cos + root,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - root,
                )
            }
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}

pub(crate) struct Biquad {
    states: [[f32; 2]; 2],
}

impl Biquad {
    pub(crate) fn new() -> Self {
        Self {
            states: [[0.0; 2]; 2],
        }
    }

    pub(crate) fn reset(&mut self) {
        self.states = [[0.0; 2]; 2];
    }

    pub(crate) fn flush(&mut self) {
        for state in self.states.iter_mut().flatten() {
            denormal::flush(state);
        }
    }

    pub(crate) fn sample(
        &mut self,
        channel: usize,
        input: f32,
        coefficients: &Coefficients,
    ) -> f32 {
        let state = &mut self.states[channel];
        let output = coefficients.b0 * input + state[0];
        state[0] = coefficients.b1 * input - coefficients.a1 * output + state[1];
        state[1] = coefficients.b2 * input - coefficients.a2 * output;
        output
    }
}

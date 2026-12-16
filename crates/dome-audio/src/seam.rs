use std::f32::consts::FRAC_PI_2;

const SEAM_MILLIS: u64 = 10;
const SEAM_FLOOR_MILLIS: u64 = 5;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fade {
    pub(crate) tail: f32,
    pub(crate) head: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Seam {
    pub(crate) period: u64,
    pub(crate) span: u64,
    pub(crate) wrap: u64,
}

impl Seam {
    pub(crate) fn of(rate: u32, period: u64) -> Option<Self> {
        if period < 2 {
            return None;
        }
        let wanted = u64::from(rate) * SEAM_MILLIS / 1_000;
        let floor = u64::from(rate) * SEAM_FLOOR_MILLIS / 1_000;
        let quarter = period / 4;
        let span = if quarter >= floor.max(1) {
            wanted.min(quarter).max(1)
        } else {
            (period / 2).max(1)
        };
        Some(Self {
            period,
            span,
            wrap: period - span,
        })
    }

    pub(crate) fn fade(&self, at: f64) -> Fade {
        let angle = (at / self.span as f64) as f32 * FRAC_PI_2;
        Fade {
            tail: angle.cos(),
            head: angle.sin(),
        }
    }

    pub(crate) fn within(&self, position: f64) -> Option<f64> {
        let within = position.rem_euclid(self.period as f64);
        (within >= self.wrap as f64).then_some(within - self.wrap as f64)
    }

    pub(crate) fn rewrap(&self, cursor: f64) -> f64 {
        let turned = (cursor - self.period as f64).rem_euclid(self.wrap as f64);
        self.span as f64 + turned
    }
}

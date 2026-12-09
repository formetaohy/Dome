use dome_gpu::PassTime;
use std::fmt::{self, Display, Formatter};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Workload {
    pub draws: u32,
    pub instances: u32,
    pub triangles: u64,
}

impl Workload {
    pub fn joined(self, other: Self) -> Self {
        Self {
            draws: self.draws.saturating_add(other.draws),
            instances: self.instances.saturating_add(other.instances),
            triangles: self.triangles.saturating_add(other.triangles),
        }
    }
}

impl Display for Workload {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} draws {} instances {} triangles",
            self.draws, self.instances, self.triangles,
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct FrameStats {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub passes: Vec<PassTime>,
    pub batches: u32,
    pub main: Workload,
    pub depth: Workload,
    pub shadow: Workload,
    pub capture: Workload,
}

impl FrameStats {
    pub fn gpu_seconds(&self) -> f64 {
        self.passes.iter().map(|pass| pass.seconds).sum()
    }
}

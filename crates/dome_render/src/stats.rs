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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightWorkload {
    pub clusters: u32,
    pub lights: u32,
    pub overflow: u32,
    pub dropped: u32,
}

impl LightWorkload {
    pub fn joined(self, other: Self) -> Self {
        Self {
            clusters: self.clusters.saturating_add(other.clusters),
            lights: self.lights.saturating_add(other.lights),
            overflow: self.overflow.saturating_add(other.overflow),
            dropped: self.dropped.saturating_add(other.dropped),
        }
    }
}

impl Display for LightWorkload {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} clusters {} lights {} overflow {} dropped",
            self.clusters, self.lights, self.overflow, self.dropped,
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
    pub lights: LightWorkload,
    pub transparency: u32,
}

impl FrameStats {
    pub fn gpu_seconds(&self) -> f64 {
        self.passes.iter().map(|pass| pass.seconds).sum()
    }
}

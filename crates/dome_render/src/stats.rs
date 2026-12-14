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
    pub dropped: u32,
}

impl LightWorkload {
    pub fn joined(self, other: Self) -> Self {
        Self {
            clusters: self.clusters.saturating_add(other.clusters),
            lights: self.lights.saturating_add(other.lights),
            dropped: self.dropped.saturating_add(other.dropped),
        }
    }
}

impl Display for LightWorkload {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} clusters {} lights {} dropped",
            self.clusters, self.lights, self.dropped,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Footprint {
    pub resident: u64,
    pub used: u64,
}

impl Footprint {
    pub const fn of(resident: u64, used: u64) -> Self {
        Self { resident, used }
    }

    pub fn joined(self, other: Self) -> Self {
        Self {
            resident: self.resident.saturating_add(other.resident),
            used: self.used.saturating_add(other.used),
        }
    }
}

impl Display for Footprint {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:.1}/{:.1}MB",
            self.resident as f64 / 1e6,
            self.used as f64 / 1e6,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub geometry: Footprint,
    pub materials: Footprint,
    pub batches: Footprint,
    peak: u64,
}

impl Memory {
    pub fn resident(self) -> Footprint {
        self.geometry.joined(self.materials).joined(self.batches)
    }

    pub fn peak(self) -> u64 {
        self.peak
    }

    pub(crate) fn hold(&mut self, geometry: Footprint, materials: Footprint, batches: Footprint) {
        self.geometry = geometry;
        self.materials = materials;
        self.batches = batches;
        self.peak = self.peak.max(self.resident().resident);
    }
}

impl Display for Memory {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "geometry {} materials {} batches {} peak {:.1}MB",
            self.geometry,
            self.materials,
            self.batches,
            self.peak as f64 / 1e6,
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
    pub capture_overflow: u32,
    pub spot_cone_gap: Option<f32>,
    pub spot_cone_tolerance: f32,
    pub reflection_generations: u32,
    pub reflection_gain: Option<f32>,
    pub cascade_grace: u32,
    pub point_grace: u32,
    pub ssao_step: f32,
    pub temporal_samples: u32,
    pub irradiance_texels: u64,
    pub irradiance_windows: u32,
    pub prefilter_levels: u32,
    pub bake_jobs: u32,
    pub lod_counts: [u32; 4],
    pub memory: Memory,
}

impl FrameStats {
    pub fn gpu_seconds(&self) -> f64 {
        self.passes.iter().map(|pass| pass.seconds).sum()
    }
}

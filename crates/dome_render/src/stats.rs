use dome_gpu::PassTime;

#[derive(Clone, Debug, Default)]
pub struct FrameStats {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub passes: Vec<PassTime>,
    pub draws: u32,
    pub batches: u32,
    pub instances: u32,
    pub triangles: u64,
}

impl FrameStats {
    pub fn gpu_seconds(&self) -> f64 {
        self.passes.iter().map(|pass| pass.seconds).sum()
    }
}

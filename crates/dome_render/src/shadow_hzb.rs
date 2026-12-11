use crate::abi::{Fvec4, SHADOW_CASCADES};
use crate::hzb::{CullTarget, DepthArea, HzbPipelines, Pyramid};
use crate::shadow::Cascade;
use dome_gpu::{
    BindGroup, BufferBinding, ComputePipeline, Device, Queue, Sampler, Submission, Texture,
    Timestamps,
};

pub(crate) struct CascadeHzb {
    pyramids: Vec<Pyramid>,
}

impl CascadeHzb {
    pub(crate) fn new(
        device: &Device,
        queue: &Queue,
        pipelines: HzbPipelines<'_>,
        sampler: &Sampler,
        cascades: &[Cascade; SHADOW_CASCADES as usize],
        vertical: f32,
    ) -> Self {
        Self {
            pyramids: cascades
                .iter()
                .map(|cascade| {
                    Pyramid::new(device, queue, pipelines, sampler, area(cascade, vertical))
                })
                .collect(),
        }
    }

    pub(crate) fn holds(
        &self,
        cascades: &[Cascade; SHADOW_CASCADES as usize],
        vertical: f32,
    ) -> bool {
        self.pyramids
            .iter()
            .zip(cascades)
            .all(|(held, cascade)| held.area() == area(cascade, vertical))
    }

    pub(crate) fn levels(&self, cascade: u32) -> u32 {
        self.pyramids[cascade as usize].levels()
    }

    pub(crate) fn cull(
        &mut self,
        cascade: u32,
        pipeline: &ComputePipeline,
        sampler: &Sampler,
        instances: BufferBinding<'_>,
        bases: BufferBinding<'_>,
        target: CullTarget<'_>,
    ) -> BindGroup {
        self.pyramids[cascade as usize].cull(pipeline, sampler, instances, bases, target)
    }

    pub(crate) fn build(
        &mut self,
        submission: &mut Submission,
        cascade: u32,
        pipelines: HzbPipelines<'_>,
        depth: &Texture,
        sampler: &Sampler,
        timings: Option<&Timestamps>,
    ) {
        self.pyramids[cascade as usize].build(
            submission,
            pipelines,
            depth,
            sampler,
            timings.map(|held| held.open("shadow hzb")),
        );
    }
}

fn area(cascade: &Cascade, vertical: f32) -> DepthArea {
    DepthArea {
        width: cascade.side,
        height: cascade.side,
        rect: Fvec4 {
            x: cascade.atlas_origin.x,
            y: cascade.atlas_origin.y,
            z: cascade.atlas_scale,
            w: cascade.atlas_scale,
        },
        vertical,
    }
}

const _: () = assert!(
    SHADOW_CASCADES > 0,
    "a cascade depth atlas holds a pyramid per cascade",
);

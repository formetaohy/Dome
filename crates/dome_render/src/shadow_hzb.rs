use crate::abi::{Fvec4, SHADOW_CASCADES};
use crate::hzb::{CullTarget, DepthArea, HzbPipelines, Pyramid};
use crate::shadow::cascade_atlas;
use dome_gpu::{
    BindGroup, BufferBinding, ComputePipeline, Device, Queue, Sampler, Submission, Texture,
    Timestamps,
};

pub(crate) struct CascadeHzb {
    side: u32,
    pyramids: Vec<Pyramid>,
}

impl CascadeHzb {
    pub(crate) fn new(
        device: &Device,
        queue: &Queue,
        pipelines: HzbPipelines<'_>,
        sampler: &Sampler,
        side: u32,
        vertical: f32,
    ) -> Self {
        Self {
            side,
            pyramids: (0..SHADOW_CASCADES)
                .map(|cascade| {
                    let atlas = cascade_atlas(cascade);
                    Pyramid::new(
                        device,
                        queue,
                        pipelines,
                        sampler,
                        DepthArea {
                            width: side,
                            height: side,
                            rect: Fvec4 {
                                x: atlas.origin.x,
                                y: atlas.origin.y,
                                z: atlas.scale,
                                w: atlas.scale,
                            },
                            vertical,
                        },
                    )
                })
                .collect(),
        }
    }

    pub(crate) fn holds(&self, side: u32) -> bool {
        self.side == side
    }

    pub(crate) fn levels(&self) -> u32 {
        self.pyramids.first().map_or(0, crate::hzb::Pyramid::levels)
    }

    pub(crate) fn cull(
        &self,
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
        &self,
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

const _: () = assert!(
    SHADOW_CASCADES > 0,
    "a cascade depth atlas holds a pyramid per cascade",
);

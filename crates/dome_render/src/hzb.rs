use crate::abi::{Fvec4, HzbSourceRecord};
use crate::program;
use dome_gpu::{
    BindGroup, Binding, BufferBinding, BufferUsages, ComputePipeline, Device, Draw, GpuBuffer,
    GraphicsPipeline, Pass, Queue, Sampler, Submission, Texture, TextureFormat, TextureUsages,
    Timestamps, Timing,
};
use std::mem::size_of;

const FULLSCREEN_VERTICES: u32 = 3;
const CLEAR: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const SOURCE_BYTES: u64 = size_of::<HzbSourceRecord>() as u64;
const PYRAMIDS: usize = 2;

#[derive(Clone, Copy)]
pub(crate) struct HzbPipelines<'a> {
    pub(crate) base: &'a GraphicsPipeline,
    pub(crate) reduce: &'a GraphicsPipeline,
}

#[derive(Clone, Copy)]
pub(crate) struct DepthArea {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rect: Fvec4,
    pub(crate) vertical: f32,
}

impl DepthArea {
    pub(crate) const WHOLE: Fvec4 = Fvec4 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
        w: 1.0,
    };
}

#[derive(Clone, Copy)]
pub(crate) struct CullTarget<'a> {
    pub(crate) view: BufferBinding<'a>,
    pub(crate) visible: BufferBinding<'a>,
    pub(crate) arguments: BufferBinding<'a>,
    pub(crate) statistics: BufferBinding<'a>,
}

pub(crate) struct Pyramid {
    texture: Texture,
    levels: Vec<Texture>,
    reductions: Vec<BindGroup>,
    source: GpuBuffer,
}

impl Pyramid {
    pub(crate) fn new(
        device: &Device,
        queue: &Queue,
        pipelines: HzbPipelines<'_>,
        sampler: &Sampler,
        area: DepthArea,
    ) -> Self {
        assert!(
            area.width > 0 && area.height > 0,
            "a depth pyramid of {} by {} covers no view",
            area.width,
            area.height,
        );
        let base = (
            area.width.div_ceil(crate::abi::HZB_SCALE),
            area.height.div_ceil(crate::abi::HZB_SCALE),
        );
        let count = Texture::full_mip_levels(base.0, base.1);
        let texture = Texture::new(
            device,
            "dome depth pyramid",
            base.0,
            base.1,
            count,
            TextureFormat::R32Float,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        );
        let levels = (0..count)
            .map(|level| texture.level(level))
            .collect::<Vec<_>>();
        let reductions = (1..levels.len())
            .map(|level| {
                pipelines.reduce.bind_group(
                    1,
                    &[
                        Binding::texture(program::HZB_SOURCE_BINDING, &levels[level - 1]),
                        Binding::sampler(program::HZB_SAMPLER_BINDING, sampler),
                    ],
                )
            })
            .collect::<Vec<_>>();
        let source = GpuBuffer::new(
            device,
            "dome depth pyramid source",
            SOURCE_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        source.write(
            queue,
            bytemuck::bytes_of(&HzbSourceRecord {
                rect: area.rect,
                vertical: area.vertical,
                pad0: 0,
                pad1: 0,
                pad2: 0,
            }),
        );
        Self {
            texture,
            levels,
            reductions,
            source,
        }
    }

    pub(crate) fn levels(&self) -> u32 {
        self.levels.len() as u32
    }

    fn source_binding(&self) -> Binding<'_> {
        Binding::buffer(
            program::HZB_ORIENTATION_BINDING,
            self.source.binding(0, SOURCE_BYTES),
        )
    }

    pub(crate) fn cull(
        &self,
        pipeline: &ComputePipeline,
        sampler: &Sampler,
        instances: BufferBinding<'_>,
        bases: BufferBinding<'_>,
        target: CullTarget<'_>,
    ) -> BindGroup {
        pipeline.bind_group(
            0,
            &[
                Binding::buffer(program::CULL_VIEW, target.view),
                Binding::buffer(program::CULL_INSTANCES, instances),
                Binding::buffer(program::CULL_VISIBLE, target.visible),
                Binding::buffer(program::CULL_ARGUMENTS, target.arguments),
                Binding::texture(program::CULL_HZB, &self.texture),
                Binding::sampler(program::CULL_FILTER, sampler),
                Binding::buffer(program::CULL_BASES, bases),
                Binding::buffer(program::CULL_STATS, target.statistics),
            ],
        )
    }

    pub(crate) fn build(
        &self,
        submission: &mut Submission,
        pipelines: HzbPipelines<'_>,
        depth: &Texture,
        sampler: &Sampler,
        timing: Option<Timing<'_>>,
    ) {
        let group = [
            pipelines.base.bind_group(0, &[self.source_binding()]),
            pipelines.base.bind_group(
                1,
                &[
                    Binding::texture(program::HZB_SOURCE_BINDING, depth),
                    Binding::sampler(program::HZB_SAMPLER_BINDING, sampler),
                ],
            ),
        ];
        let held = timing.as_ref().map(|span| {
            if self.reductions.is_empty() {
                span.whole()
            } else {
                span.begin()
            }
        });
        submission.render(
            Pass::new("hzb base", &self.texture, CLEAR).timed(held),
            |render| {
                render.draw(Draw::new(pipelines.base, &group, FULLSCREEN_VERTICES));
            },
        );
        let shared = pipelines.reduce.bind_group(0, &[self.source_binding()]);
        for (level, group) in self.reductions.iter().enumerate() {
            let end = match (&timing, level + 1 == self.reductions.len()) {
                (Some(span), true) => Some(span.end()),
                _ => None,
            };
            submission.render(
                Pass::new("hzb reduce", &self.texture, CLEAR)
                    .level(level as u32 + 1)
                    .timed(end),
                |render| {
                    render.draw(Draw::new(
                        pipelines.reduce,
                        &[shared.clone(), group.clone()],
                        FULLSCREEN_VERTICES,
                    ));
                },
            );
        }
    }
}

pub(crate) struct Hzb {
    width: u32,
    height: u32,
    pyramids: [Pyramid; PYRAMIDS],
    built: u64,
}

impl Hzb {
    pub(crate) fn new(
        device: &Device,
        queue: &Queue,
        pipelines: HzbPipelines<'_>,
        sampler: &Sampler,
        width: u32,
        height: u32,
        vertical: f32,
    ) -> Self {
        let area = DepthArea {
            width,
            height,
            rect: DepthArea::WHOLE,
            vertical,
        };
        Self {
            width,
            height,
            pyramids: std::array::from_fn(|_| {
                Pyramid::new(device, queue, pipelines, sampler, area)
            }),
            built: 0,
        }
    }

    pub(crate) fn holds(&self, width: u32, height: u32) -> bool {
        self.width == width && self.height == height
    }

    pub(crate) fn levels(&self) -> u32 {
        self.pyramids[0].levels()
    }

    fn current(&self) -> &Pyramid {
        let at = ((self.built + PYRAMIDS as u64 - 1) % PYRAMIDS as u64) as usize;
        &self.pyramids[at]
    }

    pub(crate) fn history(&self) -> Option<&Pyramid> {
        if self.built < PYRAMIDS as u64 {
            return None;
        }
        let at = ((self.built + PYRAMIDS as u64 - 2) % PYRAMIDS as u64) as usize;
        Some(&self.pyramids[at])
    }

    pub(crate) fn current_cull(
        &self,
        pipeline: &ComputePipeline,
        sampler: &Sampler,
        instances: BufferBinding<'_>,
        bases: BufferBinding<'_>,
        target: CullTarget<'_>,
    ) -> BindGroup {
        self.current()
            .cull(pipeline, sampler, instances, bases, target)
    }

    pub(crate) fn history_cull(
        &self,
        pipeline: &ComputePipeline,
        sampler: &Sampler,
        instances: BufferBinding<'_>,
        bases: BufferBinding<'_>,
        target: CullTarget<'_>,
    ) -> BindGroup {
        self.history()
            .unwrap_or_else(|| self.current())
            .cull(pipeline, sampler, instances, bases, target)
    }

    pub(crate) fn build(
        &mut self,
        submission: &mut Submission,
        pipelines: HzbPipelines<'_>,
        depth: &Texture,
        sampler: &Sampler,
        timings: Option<&Timestamps>,
    ) {
        let at = (self.built % PYRAMIDS as u64) as usize;
        self.built += 1;
        self.pyramids[at].build(
            submission,
            pipelines,
            depth,
            sampler,
            timings.map(|held| held.open("hzb")),
        );
    }
}

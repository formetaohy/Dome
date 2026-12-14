use crate::abi::{Fvec4, HzbSourceRecord};
use crate::program;
use dome_gpu::{
    BindGroup, Binding, BufferBinding, BufferUsages, ComputePipeline, Device, Draw, GpuBuffer,
    GraphicsPipeline, Pass, Queue, Resident, Sampler, Submission, Texture, TextureFormat,
    TextureUsages, Timestamps, Timing,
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

#[derive(Clone, Copy, PartialEq)]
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
    pub(crate) palette: BufferBinding<'a>,
    pub(crate) lod: BufferBinding<'a>,
    pub(crate) lod_counts: BufferBinding<'a>,
}

pub(crate) struct Pyramid {
    texture: Texture,
    levels: Vec<Texture>,
    reductions: Vec<BindGroup>,
    source: GpuBuffer,
    base_source: Resident,
    base_image: Resident,
    reduce_source: Resident,
    cull_group: Resident,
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
            base_source: Resident::default(),
            base_image: Resident::default(),
            reduce_source: Resident::default(),
            cull_group: Resident::default(),
        }
    }

    pub(crate) fn levels(&self) -> u32 {
        self.levels.len() as u32
    }

    pub(crate) fn cull(
        &mut self,
        pipeline: &ComputePipeline,
        sampler: &Sampler,
        instances: BufferBinding<'_>,
        bases: BufferBinding<'_>,
        target: CullTarget<'_>,
    ) -> BindGroup {
        let entries = [
            Binding::buffer(program::CULL_VIEW, target.view),
            Binding::buffer(program::CULL_INSTANCES, instances),
            Binding::buffer(program::CULL_VISIBLE, target.visible),
            Binding::buffer(program::CULL_ARGUMENTS, target.arguments),
            Binding::buffer(program::CULL_BASES, bases),
            Binding::buffer(program::CULL_STATS, target.statistics),
            Binding::texture(program::CULL_HZB, &self.texture),
            Binding::sampler(program::CULL_FILTER, sampler),
            Binding::buffer(program::CULL_LOD, target.lod),
            Binding::buffer(program::CULL_PALETTE, target.palette),
            Binding::buffer(program::CULL_LOD_COUNTS, target.lod_counts),
        ];
        let layout = pipeline.group_layout(0);
        self.cull_group
            .resolve(layout, &entries, || pipeline.bind_group(0, &entries))
    }

    pub(crate) fn build(
        &mut self,
        submission: &mut Submission,
        pipelines: HzbPipelines<'_>,
        depth: &Texture,
        sampler: &Sampler,
        timing: Option<Timing<'_>>,
    ) {
        let source = [Binding::buffer(
            program::HZB_ORIENTATION_BINDING,
            self.source.binding(0, SOURCE_BYTES),
        )];
        let layout = pipelines.base.group_layout(0);
        let base_source = self
            .base_source
            .resolve(layout, &source, || pipelines.base.bind_group(0, &source));
        let image = [
            Binding::texture(program::HZB_SOURCE_BINDING, depth),
            Binding::sampler(program::HZB_SAMPLER_BINDING, sampler),
        ];
        let layout = pipelines.base.group_layout(1);
        let base_image = self
            .base_image
            .resolve(layout, &image, || pipelines.base.bind_group(1, &image));
        let group = [base_source, base_image];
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
        let layout = pipelines.reduce.group_layout(0);
        let shared = self
            .reduce_source
            .resolve(layout, &source, || pipelines.reduce.bind_group(0, &source));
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

    fn current(&mut self) -> &mut Pyramid {
        let at = ((self.built + PYRAMIDS as u64 - 1) % PYRAMIDS as u64) as usize;
        &mut self.pyramids[at]
    }

    pub(crate) fn ready(&self) -> bool {
        self.built > 0
    }

    pub(crate) fn current_cull(
        &mut self,
        pipeline: &ComputePipeline,
        sampler: &Sampler,
        instances: BufferBinding<'_>,
        bases: BufferBinding<'_>,
        target: CullTarget<'_>,
    ) -> BindGroup {
        self.current()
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

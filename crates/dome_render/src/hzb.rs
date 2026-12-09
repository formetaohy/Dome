use crate::program;
use dome_gpu::{
    BindGroup, Binding, BufferBinding, BufferUsages, ComputePipeline, Device, Draw, GpuBuffer,
    GraphicsPipeline, Pass, Queue, Sampler, Submission, Texture, TextureFormat, TextureUsages,
    Timestamps,
};
use std::mem::size_of;

const FULLSCREEN_VERTICES: u32 = 3;
const CLEAR: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const ORIENTATION_BYTES: u64 = size_of::<f32>() as u64;

#[derive(Clone, Copy)]
pub(crate) struct CullTarget<'a> {
    pub(crate) view: BufferBinding<'a>,
    pub(crate) visible: BufferBinding<'a>,
    pub(crate) arguments: BufferBinding<'a>,
}

pub(crate) struct Hzb {
    width: u32,
    height: u32,
    texture: Texture,
    levels: Vec<Texture>,
    orientation: GpuBuffer,
    reductions: Vec<BindGroup>,
}

impl Hzb {
    pub(crate) fn new(
        device: &Device,
        queue: &Queue,
        reduce_pipeline: &GraphicsPipeline,
        sampler: &Sampler,
        width: u32,
        height: u32,
        vertical: f32,
    ) -> Self {
        let base = (
            width.div_ceil(crate::abi::HZB_SCALE),
            height.div_ceil(crate::abi::HZB_SCALE),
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
        let orientation = GpuBuffer::new(
            device,
            "dome depth orientation",
            ORIENTATION_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        orientation.write(queue, bytemuck::bytes_of(&vertical));
        let reductions = (1..levels.len())
            .map(|level| {
                reduce_pipeline.bind_group(
                    1,
                    &[
                        Binding::texture(program::HZB_SOURCE_BINDING, &levels[level - 1]),
                        Binding::sampler(program::HZB_SAMPLER_BINDING, sampler),
                    ],
                )
            })
            .collect::<Vec<_>>();
        Self {
            width,
            height,
            texture,
            levels,
            orientation,
            reductions,
        }
    }

    pub(crate) fn holds(&self, width: u32, height: u32) -> bool {
        self.width == width && self.height == height
    }

    pub(crate) fn levels(&self) -> u32 {
        self.levels.len() as u32
    }

    pub(crate) fn build(
        &self,
        submission: &mut Submission,
        base_pipeline: &GraphicsPipeline,
        reduce_pipeline: &GraphicsPipeline,
        depth: &Texture,
        sampler: &Sampler,
        timings: Option<&Timestamps>,
    ) {
        let orientation = self.orientation.binding(0, ORIENTATION_BYTES);
        let base = [
            base_pipeline.bind_group(
                0,
                &[Binding::buffer(
                    program::HZB_ORIENTATION_BINDING,
                    orientation,
                )],
            ),
            base_pipeline.bind_group(
                1,
                &[
                    Binding::texture(program::HZB_SOURCE_BINDING, depth),
                    Binding::sampler(program::HZB_SAMPLER_BINDING, sampler),
                ],
            ),
        ];
        let span = timings.map(|held| held.open("hzb"));
        let timing = span.as_ref().map(|held| {
            if self.reductions.is_empty() {
                held.whole()
            } else {
                held.begin()
            }
        });
        submission.render(
            Pass::new("hzb base", &self.texture, CLEAR).timed(timing),
            |render| {
                render.draw(Draw::new(base_pipeline, &base, FULLSCREEN_VERTICES));
            },
        );
        let shared = reduce_pipeline.bind_group(
            0,
            &[Binding::buffer(
                program::HZB_ORIENTATION_BINDING,
                orientation,
            )],
        );
        for (level, group) in self.reductions.iter().enumerate() {
            let last = level + 1 == self.reductions.len();
            let end = match (&span, last) {
                (Some(held), true) => Some(held.end()),
                _ => None,
            };
            submission.render(
                Pass::new("hzb reduce", &self.texture, CLEAR)
                    .level(level as u32 + 1)
                    .timed(end),
                |render| {
                    render.draw(Draw::new(
                        reduce_pipeline,
                        &[shared.clone(), group.clone()],
                        FULLSCREEN_VERTICES,
                    ));
                },
            );
        }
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
            ],
        )
    }
}

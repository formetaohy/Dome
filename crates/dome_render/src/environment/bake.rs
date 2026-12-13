use crate::abi::{
    BakeLevelRecord, IRRADIANCE_PARTIALS, IRRADIANCE_TOTAL_BYTES, IrradianceRecord,
    IrradianceSetupRecord,
};
use crate::environment::{SPECULAR_LEVELS, SPECULAR_WIDTH};
use crate::frame::vertical;
use crate::program;
use dome_gpu::{
    Binding, BufferUsages, ColorTarget, ComputePipeline, Device, Draw, Gpu, GpuBuffer,
    GraphicsPipeline, Pass, PipelineState, Queue, Readback, Sampler, Submission, Texture,
    TextureFormat, TextureUsages,
};
use dome_math::Vec3;
use std::mem::size_of;

const LEVEL_BYTES: u64 = size_of::<BakeLevelRecord>() as u64;
const SETUP_BYTES: u64 = size_of::<IrradianceSetupRecord>() as u64;
const PARTIAL_BYTES: u64 = size_of::<IrradianceRecord>() as u64;
const PARTIALS_BYTES: u64 = PARTIAL_BYTES * IRRADIANCE_PARTIALS as u64;
const FULLSCREEN_VERTICES: u32 = 3;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

pub struct Baked {
    pub radiance: Texture,
    pub levels: u32,
    pub irradiance: [Vec3; 9],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Prefilter(u32),
    Irradiance,
    Reduce,
    Submitted,
}

pub(crate) struct BakeJob {
    radiance: Texture,
    readback: Readback,
    panorama: Texture,
    sampler: Sampler,
    levels: GpuBuffer,
    level_span: u64,
    setup: GpuBuffer,
    partials: GpuBuffer,
    total: GpuBuffer,
    accumulation: Texture,
    stage: Stage,
}

pub(crate) struct Baker {
    device: Device,
    queue: Queue,
    prefilter: GraphicsPipeline,
    integration: GraphicsPipeline,
    reduction: ComputePipeline,
}

impl Baker {
    pub(crate) fn new(context: &Gpu) -> Self {
        let device = context.device().clone();
        Self {
            prefilter: GraphicsPipeline::new(
                &device,
                program::prefiltering(),
                &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
                PipelineState::SCREEN,
            ),
            integration: GraphicsPipeline::new(
                &device,
                program::integrating(),
                &[ColorTarget::opaque(TextureFormat::R32Float)],
                PipelineState::SCREEN,
            ),
            reduction: ComputePipeline::new(&device, program::irradiance_reduction_program()),
            queue: Queue::of(&device),
            device,
        }
    }

    pub(crate) fn submit(&self, panorama: &Texture, sampler: &Sampler) -> BakeJob {
        assert_eq!(
            panorama.format(),
            TextureFormat::Rgba16Float,
            "a baked environment samples half float panorama texels",
        );
        assert!(
            panorama.usages().contains(TextureUsages::TEXTURE_BINDING),
            "a baked environment samples its panorama",
        );
        let width = panorama.width();
        let height = panorama.height();
        let texels = u64::from(width) * u64::from(height);
        assert!(
            texels <= u64::from(u32::MAX),
            "a {width} by {height} panorama outruns the texel count a bake walks",
        );
        let vertical = vertical();
        let radiance = Texture::new(
            &self.device,
            "dome radiance",
            SPECULAR_WIDTH,
            SPECULAR_WIDTH / 2,
            SPECULAR_LEVELS,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
        );
        let storage = BufferUsages::STORAGE;
        let level_span = crate::span::padded(self.device.binding_alignment(), LEVEL_BYTES);
        let levels_buffer = GpuBuffer::new(
            &self.device,
            "dome bake levels",
            u64::from(SPECULAR_LEVELS) * level_span,
            storage | BufferUsages::COPY_DST,
        );
        let levels = (0..SPECULAR_LEVELS)
            .map(|level| BakeLevelRecord {
                roughness: level as f32 / (SPECULAR_LEVELS - 1) as f32,
                vertical,
                pad0: 0,
                pad1: 0,
            })
            .collect::<Vec<_>>();
        let mut level_bytes = vec![0u8; (u64::from(SPECULAR_LEVELS) * level_span) as usize];
        for (index, level) in levels.iter().enumerate() {
            let start = index * level_span as usize;
            level_bytes[start..start + LEVEL_BYTES as usize]
                .copy_from_slice(bytemuck::bytes_of(level));
        }
        levels_buffer.write(&self.queue, &level_bytes);
        let setup = GpuBuffer::new(
            &self.device,
            "dome bake setup",
            SETUP_BYTES,
            storage | BufferUsages::COPY_DST,
        );
        setup.write(
            &self.queue,
            bytemuck::bytes_of(&IrradianceSetupRecord {
                width,
                height,
                texels: texels as u32,
                partials: IRRADIANCE_PARTIALS,
            }),
        );
        BakeJob {
            radiance,
            readback: Readback::new(&self.device, "dome bake readback", IRRADIANCE_TOTAL_BYTES),
            panorama: panorama.clone(),
            sampler: sampler.clone(),
            levels: levels_buffer,
            level_span,
            setup,
            partials: GpuBuffer::new(&self.device, "dome bake partials", PARTIALS_BYTES, storage),
            total: GpuBuffer::new(
                &self.device,
                "dome bake irradiance",
                IRRADIANCE_TOTAL_BYTES,
                storage | BufferUsages::COPY_SRC,
            ),
            accumulation: Texture::new(
                &self.device,
                "dome irradiance",
                IRRADIANCE_PARTIALS,
                1,
                1,
                TextureFormat::R32Float,
                TextureUsages::RENDER_ATTACHMENT,
            ),
            stage: Stage::Prefilter(0),
        }
    }

    pub(crate) fn advance(&self, job: &mut BakeJob) -> bool {
        match job.stage {
            Stage::Prefilter(level) => {
                let source = [
                    Binding::texture(program::PREFILTER_PANORAMA, &job.panorama),
                    Binding::sampler(program::PREFILTER_SAMPLER, &job.sampler),
                ];
                let source = self.prefilter.bind_group(1, &source);
                let level_group = self.prefilter.bind_group(
                    0,
                    &[Binding::buffer(
                        program::PREFILTER_LEVEL,
                        job.levels
                            .binding(u64::from(level) * job.level_span, LEVEL_BYTES),
                    )],
                );
                let groups = [level_group, source];
                let mut submission = Submission::new(&self.device, "dome environment");
                submission.render(
                    Pass::new("environment radiance", &job.radiance, CLEAR).level(level),
                    |render| {
                        render.draw(Draw::new(&self.prefilter, &groups, FULLSCREEN_VERTICES));
                    },
                );
                submission
                    .submit(&self.queue)
                    .unwrap_or_else(|failure| panic!("{failure}"));
                job.stage = if level + 1 < SPECULAR_LEVELS {
                    Stage::Prefilter(level + 1)
                } else {
                    Stage::Irradiance
                };
                false
            }
            Stage::Irradiance => {
                let source = [
                    Binding::texture(program::INTEGRATION_PANORAMA, &job.panorama),
                    Binding::sampler(program::INTEGRATION_SAMPLER, &job.sampler),
                ];
                let groups = [
                    self.integration.bind_group(
                        0,
                        &[
                            Binding::buffer(
                                program::INTEGRATION_SETUP,
                                job.setup.binding(0, SETUP_BYTES),
                            ),
                            Binding::buffer(
                                program::INTEGRATION_PARTIALS,
                                job.partials.binding(0, PARTIALS_BYTES),
                            ),
                        ],
                    ),
                    self.integration.bind_group(1, &source),
                ];
                let mut submission = Submission::new(&self.device, "dome environment");
                submission.render(
                    Pass::new("environment accumulation", &job.accumulation, CLEAR),
                    |render| {
                        render.draw(Draw::new(&self.integration, &groups, FULLSCREEN_VERTICES));
                    },
                );
                submission
                    .submit(&self.queue)
                    .unwrap_or_else(|failure| panic!("{failure}"));
                job.stage = Stage::Reduce;
                false
            }
            Stage::Reduce => {
                let reduction = self.reduction.bind_group(
                    0,
                    &[
                        Binding::buffer(
                            program::REDUCTION_PARTIALS,
                            job.partials.binding(0, PARTIALS_BYTES),
                        ),
                        Binding::buffer(
                            program::REDUCTION_TOTAL,
                            job.total.binding(0, IRRADIANCE_TOTAL_BYTES),
                        ),
                    ],
                );
                let mut submission = Submission::new(&self.device, "dome environment");
                submission.dispatch(&self.reduction, &reduction, [1, 1, 1]);
                job.readback
                    .copy(&mut submission, &job.total, IRRADIANCE_TOTAL_BYTES);
                let committed = submission
                    .submit(&self.queue)
                    .unwrap_or_else(|failure| panic!("{failure}"));
                job.readback.commit(&committed);
                job.stage = Stage::Submitted;
                true
            }
            Stage::Submitted => true,
        }
    }

    pub(crate) fn take(&self, job: &mut BakeJob) -> Option<Baked> {
        if job.stage != Stage::Submitted {
            return None;
        }
        match job.readback.take() {
            Ok(Some(bytes)) => Some(finish(job, bytes)),
            Ok(None) => None,
            Err(failure) => panic!("{failure}"),
        }
    }

    pub(crate) fn wait(&self, job: &mut BakeJob) -> Baked {
        while !self.advance(job) {}
        let submission = job
            .readback
            .submission()
            .cloned()
            .expect("a waited bake holds the submission its copy belongs to");
        self.queue
            .wait(submission, dome_gpu::READBACK_TIMEOUT)
            .unwrap_or_else(|failure| panic!("{failure}"));
        match job.readback.take() {
            Ok(Some(bytes)) => finish(job, bytes),
            Ok(None) => panic!("a bake whose submission completed stays unmapped"),
            Err(failure) => panic!("{failure}"),
        }
    }
}

fn finish(job: &BakeJob, bytes: Vec<u8>) -> Baked {
    let mut irradiance = [Vec3::ZERO; 9];
    for (coefficient, held) in irradiance
        .iter_mut()
        .zip(bytes.as_chunks::<4>().0.as_chunks::<3>().0)
    {
        *coefficient = Vec3::new(
            f32::from_ne_bytes(held[0]),
            f32::from_ne_bytes(held[1]),
            f32::from_ne_bytes(held[2]),
        );
    }
    Baked {
        radiance: job.radiance.clone(),
        levels: SPECULAR_LEVELS,
        irradiance,
    }
}

const _: () = assert!(
    PARTIAL_BYTES == 144 && PARTIALS_BYTES == 147456,
    "a bake partial spans the nine padded coefficients its shader writes",
);
const _: () = assert!(
    SETUP_BYTES == 16 && LEVEL_BYTES == 16,
    "a bake setup and level record sit on a storage binding word",
);

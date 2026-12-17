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
use std::fmt::{self, Display, Formatter};
use std::mem::size_of;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BakeFailure(String);

impl BakeFailure {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl Display for BakeFailure {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        write!(out, "the environment bake fails: {}", self.0)
    }
}

impl std::error::Error for BakeFailure {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BakeStats {
    pub started: u64,
    pub completed: u64,
    pub failed: u64,
    pub resumed: u64,
}

const LEVEL_BYTES: u64 = size_of::<BakeLevelRecord>() as u64;
const SETUP_BYTES: u64 = size_of::<IrradianceSetupRecord>() as u64;
const PARTIAL_BYTES: u64 = size_of::<IrradianceRecord>() as u64;
const PARTIALS_BYTES: u64 = PARTIAL_BYTES * IRRADIANCE_PARTIALS as u64;
const FULLSCREEN_VERTICES: u32 = 3;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const BUDGET_TIERS: [(u64, u32); 4] = [
    (65_536, SPECULAR_LEVELS),
    (262_144, 4),
    (1_048_576, 2),
    (u64::MAX, 1),
];

pub(crate) const IRRADIANCE_FRAME_BUDGET: u32 = 262_144;
const IRRADIANCE_MIN_WINDOW: u32 = 65_536;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WindowTelemetry {
    pub(crate) texels: u64,
    pub(crate) windows: u32,
    pub(crate) levels: u32,
    pub(crate) jobs: u32,
}

impl WindowTelemetry {
    fn record(&mut self, span: u32) {
        self.texels = self.texels.saturating_add(u64::from(span));
        self.windows = self.windows.saturating_add(1);
    }

    fn record_levels(&mut self, rendered: u32) {
        self.levels = self.levels.saturating_add(rendered);
    }

    fn record_job(&mut self) {
        self.jobs = self.jobs.saturating_add(1);
    }
}

fn irradiance_window(texels: u64) -> u32 {
    texels.clamp(1, u64::from(IRRADIANCE_FRAME_BUDGET)) as u32
}

fn level_budget(texels: u64) -> u32 {
    BUDGET_TIERS
        .iter()
        .find(|(limit, _)| texels <= *limit)
        .map(|(_, budget)| *budget)
        .unwrap()
}

pub struct Baked {
    pub radiance: Texture,
    pub levels: u32,
    pub irradiance: [Vec3; 9],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Prefilter(u32),
    Irradiance(u32),
    Reduce,
    Submitted,
    Failed,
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
    pub(crate) failure: Option<BakeFailure>,
    budget: u32,
    texels: u32,
    window: u32,
}

pub(crate) struct Baker {
    device: Device,
    queue: Queue,
    prefilter: GraphicsPipeline,
    integration: GraphicsPipeline,
    reduction: ComputePipeline,
    telemetry: std::cell::Cell<WindowTelemetry>,
    stats: std::cell::Cell<BakeStats>,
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
            telemetry: std::cell::Cell::new(WindowTelemetry::default()),
            stats: std::cell::Cell::new(BakeStats::default()),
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
        let window = irradiance_window(texels);
        setup.write(
            &self.queue,
            bytemuck::bytes_of(&IrradianceSetupRecord {
                width,
                height,
                texels: texels as u32,
                partials: IRRADIANCE_PARTIALS,
                window_begin: 0,
                window_end: window.min(texels as u32),
            }),
        );
        let partials = GpuBuffer::new(
            &self.device,
            "dome bake partials",
            PARTIALS_BYTES,
            storage | BufferUsages::COPY_DST,
        );
        partials.write(&self.queue, &vec![0u8; PARTIALS_BYTES as usize]);
        let mut held = self.telemetry.get();
        held.record_job();
        self.telemetry.set(held);
        let mut stats = self.stats.get();
        stats.started = stats.started.saturating_add(1);
        self.stats.set(stats);
        BakeJob {
            radiance,
            readback: Readback::new(&self.device, "dome bake readback", IRRADIANCE_TOTAL_BYTES),
            panorama: panorama.clone(),
            sampler: sampler.clone(),
            levels: levels_buffer,
            level_span,
            setup,
            partials,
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
            failure: None,
            budget: level_budget(texels),
            texels: texels as u32,
            window,
        }
    }

    pub(crate) fn telemetry(&self) -> WindowTelemetry {
        self.telemetry.get()
    }

    pub(crate) fn stats(&self) -> BakeStats {
        self.stats.get()
    }

    pub(crate) fn record_resume(&self) {
        let mut stats = self.stats.get();
        stats.resumed = stats.resumed.saturating_add(1);
        self.stats.set(stats);
    }

    fn fail(&self, job: &mut BakeJob, message: impl Into<String>) -> BakeFailure {
        let failure = BakeFailure::new(message);
        job.failure = Some(failure.clone());
        job.stage = Stage::Failed;
        let mut stats = self.stats.get();
        stats.failed = stats.failed.saturating_add(1);
        self.stats.set(stats);
        failure
    }

    fn complete(&self) {
        let mut stats = self.stats.get();
        stats.completed = stats.completed.saturating_add(1);
        self.stats.set(stats);
    }

    pub(crate) fn advance(&self, job: &mut BakeJob) -> bool {
        self.advance_capped(job, u32::MAX).0
    }

    pub(crate) fn advance_capped(&self, job: &mut BakeJob, cap: u32) -> (bool, u32) {
        match job.stage {
            Stage::Failed => (true, 0),
            Stage::Prefilter(level) => {
                let source = [
                    Binding::texture(program::PREFILTER_PANORAMA, &job.panorama),
                    Binding::sampler(program::PREFILTER_SAMPLER, &job.sampler),
                ];
                let source = self.prefilter.bind_group(1, &source);
                let mut submission = Submission::new(&self.device, "dome environment");
                let mut next = level;
                for _ in 0..job.budget {
                    let level_group = self.prefilter.bind_group(
                        0,
                        &[Binding::buffer(
                            program::PREFILTER_LEVEL,
                            job.levels
                                .binding(u64::from(next) * job.level_span, LEVEL_BYTES),
                        )],
                    );
                    let groups = [level_group, source.clone()];
                    submission.render(
                        Pass::new("environment radiance", &job.radiance, CLEAR).level(next),
                        |render| {
                            render.draw(Draw::new(&self.prefilter, &groups, FULLSCREEN_VERTICES));
                        },
                    );
                    next += 1;
                    if next >= SPECULAR_LEVELS {
                        break;
                    }
                }
                if let Err(failure) = submission.submit(&self.queue) {
                    let message = failure.to_string();
                    self.fail(job, message);
                    return (true, 0);
                }
                let mut held = self.telemetry.get();
                held.record_levels(next - level);
                self.telemetry.set(held);
                job.stage = if next < SPECULAR_LEVELS {
                    Stage::Prefilter(next)
                } else {
                    Stage::Irradiance(0)
                };
                (false, 0)
            }
            Stage::Irradiance(begin) => {
                let span = job
                    .window
                    .min(cap.max(IRRADIANCE_MIN_WINDOW))
                    .min(job.texels - begin);
                let end = begin + span;
                job.setup.write(
                    &self.queue,
                    bytemuck::bytes_of(&IrradianceSetupRecord {
                        width: job.panorama.width(),
                        height: job.panorama.height(),
                        texels: job.texels,
                        partials: IRRADIANCE_PARTIALS,
                        window_begin: begin,
                        window_end: end,
                    }),
                );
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
                if let Err(failure) = submission.submit(&self.queue) {
                    let message = failure.to_string();
                    self.fail(job, message);
                    return (true, 0);
                }
                let mut held = self.telemetry.get();
                held.record(span);
                self.telemetry.set(held);
                job.stage = if end < job.texels {
                    Stage::Irradiance(end)
                } else {
                    Stage::Reduce
                };
                (false, span)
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
                let committed = match submission.submit(&self.queue) {
                    Ok(committed) => committed,
                    Err(failure) => {
                        let message = failure.to_string();
                        self.fail(job, message);
                        return (true, 0);
                    }
                };
                job.readback.commit(&committed);
                job.stage = Stage::Submitted;
                (true, 0)
            }
            Stage::Submitted => (true, 0),
        }
    }

    pub(crate) fn take(&self, job: &mut BakeJob) -> Result<Option<Baked>, BakeFailure> {
        if let Some(failure) = &job.failure {
            return Err(failure.clone());
        }
        if job.stage != Stage::Submitted {
            return Ok(None);
        }
        match job.readback.take() {
            Ok(Some(bytes)) => {
                self.complete();
                Ok(Some(finish(job, bytes)))
            }
            Ok(None) => Ok(None),
            Err(failure) => {
                let message = failure.to_string();
                Err(self.fail(job, message))
            }
        }
    }

    pub(crate) fn wait(&self, job: &mut BakeJob) -> Result<Baked, BakeFailure> {
        while !self.advance(job) {}
        if let Some(failure) = &job.failure {
            return Err(failure.clone());
        }
        let submission = job
            .readback
            .submission()
            .cloned()
            .expect("a waited bake holds the submission its copy belongs to");
        if let Err(failure) = self.queue.wait(submission, dome_gpu::READBACK_TIMEOUT) {
            let message = failure.to_string();
            return Err(self.fail(job, message));
        }
        match job.readback.take() {
            Ok(Some(bytes)) => {
                self.complete();
                Ok(finish(job, bytes))
            }
            Ok(None) => {
                let message = String::from("a bake whose submission completed stays unmapped");
                Err(self.fail(job, message))
            }
            Err(failure) => {
                let message = failure.to_string();
                Err(self.fail(job, message))
            }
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
    SETUP_BYTES == 24 && LEVEL_BYTES == 16,
    "a bake setup and level record sit on storage binding words",
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_budget_tiers_by_panorama_texels() {
        assert_eq!(level_budget(0), SPECULAR_LEVELS);
        assert_eq!(level_budget(65_536), SPECULAR_LEVELS);
        assert_eq!(level_budget(65_537), 4);
        assert_eq!(level_budget(262_144), 4);
        assert_eq!(level_budget(262_145), 2);
        assert_eq!(level_budget(1_048_576), 2);
        assert_eq!(level_budget(1_048_577), 1);
        assert_eq!(level_budget(u64::MAX), 1);
    }

    #[test]
    fn irradiance_window_sizes_by_texel_budget() {
        assert_eq!(irradiance_window(0), 1);
        assert_eq!(irradiance_window(1), 1);
        assert_eq!(irradiance_window(131_072), 131_072);
        assert_eq!(irradiance_window(262_144), IRRADIANCE_FRAME_BUDGET);
        assert_eq!(irradiance_window(524_288), IRRADIANCE_FRAME_BUDGET);
        assert_eq!(irradiance_window(u64::MAX), IRRADIANCE_FRAME_BUDGET);
    }

    #[test]
    fn irradiance_windows_partition_every_texel_once() {
        for texels in [1u64, 100, 262_144, 524_288, 1_048_577, 33_554_432] {
            let window = u64::from(irradiance_window(texels));
            let mut covered = 0u64;
            let mut begin = 0u64;
            while begin < texels {
                let end = (begin + window).min(texels);
                covered += end - begin;
                begin = end;
            }
            assert_eq!(covered, texels, "texels {texels}");
        }
    }

    #[test]
    fn capped_windows_still_partition_every_texel() {
        let texels = 524_288u64;
        let window = u64::from(irradiance_window(texels));
        let cap = 100_000u64;
        let mut covered = 0u64;
        let mut begin = 0u64;
        while begin < texels {
            let step = window.min(cap.max(u64::from(IRRADIANCE_MIN_WINDOW)));
            let end = (begin + step).min(texels);
            covered += end - begin;
            begin = end;
        }
        assert_eq!(covered, texels);
    }

    #[test]
    fn window_telemetry_accumulates_spans_and_windows() {
        let mut held = WindowTelemetry::default();
        assert_eq!(held.texels, 0);
        assert_eq!(held.windows, 0);
        held.record(262_144);
        held.record(100_000);
        assert_eq!(held.texels, 362_144);
        assert_eq!(held.windows, 2);
        assert_eq!(held.levels, 0);
        held.record_levels(8);
        held.record_levels(3);
        assert_eq!(held.levels, 11);
        assert_eq!(held.jobs, 0);
        held.record_job();
        held.record_job();
        assert_eq!(held.jobs, 2);
        let mut held = WindowTelemetry::default();
        for job in 0..5u32 {
            held.record_job();
            assert_ne!(held.levels, held.jobs * SPECULAR_LEVELS);
            let first = [SPECULAR_LEVELS, 4, 1, 2, SPECULAR_LEVELS][job as usize];
            held.record_levels(first);
            held.record_levels(SPECULAR_LEVELS - first);
            assert_eq!(held.levels, held.jobs * SPECULAR_LEVELS);
        }
        assert_eq!(held.jobs, 5);
        assert_eq!(held.levels, 5 * SPECULAR_LEVELS);
    }

    #[test]
    fn texel_identity_holds_per_completed_job() {
        let mut held = WindowTelemetry::default();
        let mut expected = 0u64;
        for texels in [786_432u64, 32_768, 786_432, 16_384] {
            held.record_job();
            let window = u64::from(irradiance_window(texels));
            let mut begin = 0u64;
            while begin < texels {
                let end = (begin + window).min(texels);
                held.record((end - begin) as u32);
                begin = end;
            }
            expected += texels;
            assert_eq!(held.texels, expected, "sync job of {texels} texels");
        }
        for texels in [786_432u64, 524_288] {
            held.record_job();
            let window = u64::from(irradiance_window(texels));
            let cap = 100_000u64;
            let mut begin = 0u64;
            while begin < texels {
                let step = window.min(cap.max(u64::from(IRRADIANCE_MIN_WINDOW)));
                let end = (begin + step).min(texels);
                held.record((end - begin) as u32);
                begin = end;
            }
            expected += texels;
            assert_eq!(held.texels, expected, "capped job of {texels} texels");
        }
        assert_eq!(held.jobs, 6);
    }

    #[test]
    fn texel_partial_sums_track_in_flight_jobs() {
        let mut held = WindowTelemetry::default();
        held.record_job();
        held.record(262_144);
        assert_eq!(held.texels, 262_144);
        assert_eq!(held.windows, 1);
        held.record(262_144);
        assert_eq!(held.texels, 524_288);
        assert_eq!(held.windows, 2);
        assert_ne!(held.texels, 786_432);
        held.record(786_432 - 524_288);
        assert_eq!(held.texels, 786_432);
        assert_eq!(held.windows, 3);
        assert_eq!(held.jobs, 1);
    }

    #[test]
    fn interleaved_jobs_accumulate_texels_in_order() {
        let totals = [786_432u64, 524_288, 262_144, 100_000];
        let cap = 100_000u64;
        let mut held = WindowTelemetry::default();
        for _ in &totals {
            held.record_job();
        }
        let windows = totals
            .iter()
            .map(|texels| u64::from(irradiance_window(*texels)))
            .collect::<Vec<_>>();
        let mut begin = vec![0u64; totals.len()];
        let mut expected_windows = 0u32;
        let mut processed = 0u64;
        loop {
            let mut advanced = false;
            for (index, total) in totals.iter().enumerate() {
                if begin[index] == *total {
                    continue;
                }
                let remaining = total - begin[index];
                let span = windows[index]
                    .min(cap.max(u64::from(IRRADIANCE_MIN_WINDOW)))
                    .min(remaining);
                assert!(span > 0, "job {index} advances a positive window");
                held.record(span as u32);
                begin[index] += span;
                processed += span;
                expected_windows += 1;
                assert_eq!(held.texels, processed, "job {index} records in order");
                assert_eq!(held.windows, expected_windows);
                assert!(begin[index] <= *total);
                assert_eq!(
                    span,
                    windows[index]
                        .min(cap.max(u64::from(IRRADIANCE_MIN_WINDOW)))
                        .min(total - (begin[index] - span)),
                );
                advanced = true;
            }
            if !advanced {
                break;
            }
        }
        assert_eq!(begin, totals.to_vec());
        assert_eq!(held.jobs, totals.len() as u32);
        assert_eq!(held.texels, totals.iter().sum::<u64>());
    }

    #[test]
    fn level_budget_never_exceeds_the_level_count() {
        for texels in [0, 1, 65_536, 1_000_000, u64::MAX] {
            assert!(level_budget(texels) <= SPECULAR_LEVELS);
            assert!(level_budget(texels) >= 1);
        }
    }
}

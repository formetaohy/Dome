use crate::abi::{Fvec4, Uvec4};
use crate::abi::{
    MotionRecord, TEMPORAL_HISTORY_MAX, TEMPORAL_HISTORY_MIN, TEMPORAL_MOTION_PIXELS,
    TEMPORAL_SEARCH_TEXELS, TEMPORAL_VARIANCE, TemporalRecord,
};
use crate::failure::{RenderFailure, SubmitPoint, submission_failure};
use crate::program;
use dome_gpu::{
    AddressMode, Binding, BufferBinding, BufferUsages, ColorTarget, Device, Draw, FilterMode,
    GpuBuffer, GraphicsPipeline, MipFilter, Pass, PipelineState, Queue, Resident, Sampler,
    SamplerDesc, Submission, Texture, TextureFormat, TextureUsages, Timestamps,
};
use dome_math::{Mat4, Vec2, Vec3};
use std::mem::size_of;

const FULLSCREEN_VERTICES: u32 = 3;
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const MOTION_BYTES: u64 = size_of::<MotionRecord>() as u64;
const TEMPORAL_BYTES: u64 = size_of::<TemporalRecord>() as u64;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
pub(crate) const SAMPLE_COUNT: u32 = 8;
const DEPTH_TOLERANCE: f32 = 0.02;

#[derive(Clone, Copy)]
pub(crate) struct Pose {
    pub(crate) clip: Mat4,
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    pub(crate) frame: u32,
}

pub(crate) struct Frame<'a> {
    pub(crate) source: &'a Texture,
    pub(crate) pose: Pose,
    pub(crate) near: f32,
    pub(crate) far: f32,
    pub(crate) vertical: f32,
}

struct Screen {
    history: [Texture; 2],
    motion: [Texture; 2],
    history_at: usize,
    motion_at: usize,
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SsaoRecord {
    pub inverse0: Fvec4,
    pub inverse1: Fvec4,
    pub inverse2: Fvec4,
    pub inverse3: Fvec4,
    pub clip0: Fvec4,
    pub clip1: Fvec4,
    pub clip2: Fvec4,
    pub clip3: Fvec4,
    pub eye: Fvec4,
    pub params: Fvec4,
    pub frame: Uvec4,
}

pub(crate) const SSAO_BYTES: u64 = size_of::<SsaoRecord>() as u64;

const _: () = assert!(
    SSAO_BYTES == 176,
    "the ssao record keeps the layout its shaders read",
);

impl SsaoRecord {
    pub(crate) fn new(pose: Pose, near: f32, far: f32, width: u32, height: u32) -> Self {
        let inverse = pose.clip.inverse();
        Self {
            inverse0: column(inverse, 0),
            inverse1: column(inverse, 1),
            inverse2: column(inverse, 2),
            inverse3: column(inverse, 3),
            clip0: column(pose.clip, 0),
            clip1: column(pose.clip, 1),
            clip2: column(pose.clip, 2),
            clip3: column(pose.clip, 3),
            eye: direction(pose.eye),
            params: Fvec4 {
                x: near,
                y: far,
                z: width as f32,
                w: height as f32,
            },
            frame: Uvec4 {
                x: pose.frame,
                y: 0,
                z: 0,
                w: 0,
            },
        }
    }
}

pub(crate) struct Temporality {
    temporal_pipeline: GraphicsPipeline,
    filter: Sampler,
    nearest: Sampler,
    motion_record: GpuBuffer,
    temporal_record: GpuBuffer,
    screen: Option<Screen>,
    ao: Option<Texture>,
    ao_raw: Option<Texture>,
    previous: Option<Pose>,
    record_group: Resident,
    image_group: Resident,
    gaze_group: Resident,
}

impl Temporality {
    pub(crate) fn new(device: &Device) -> Self {
        Self {
            temporal_pipeline: GraphicsPipeline::new(
                device,
                program::temporal_resolve(),
                &[ColorTarget::opaque(FORMAT)],
                PipelineState::SCREEN,
            ),
            filter: Sampler::new(
                device,
                SamplerDesc {
                    min_filter: FilterMode::Linear,
                    mag_filter: FilterMode::Linear,
                    mip_filter: MipFilter::Nearest,
                    address_mode_u: AddressMode::ClampToEdge,
                    address_mode_v: AddressMode::ClampToEdge,
                    compare: None,
                },
            ),
            nearest: Sampler::new(
                device,
                SamplerDesc {
                    min_filter: FilterMode::Nearest,
                    mag_filter: FilterMode::Nearest,
                    mip_filter: MipFilter::Nearest,
                    address_mode_u: AddressMode::ClampToEdge,
                    address_mode_v: AddressMode::ClampToEdge,
                    compare: None,
                },
            ),
            motion_record: GpuBuffer::new(
                device,
                "dome motion",
                MOTION_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            temporal_record: GpuBuffer::new(
                device,
                "dome temporal",
                TEMPORAL_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            screen: None,
            ao: None,
            ao_raw: None,
            previous: None,
            record_group: Resident::default(),
            image_group: Resident::default(),
            gaze_group: Resident::default(),
        }
    }

    pub(crate) fn jitter(&self, frame: u32) -> Vec2 {
        let index = frame % SAMPLE_COUNT + 1;
        Vec2::new(halton(index, 2) - 0.5, halton(index, 3) - 0.5)
    }

    pub(crate) fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        width: u32,
        height: u32,
    ) -> Result<(), RenderFailure> {
        if self
            .screen
            .as_ref()
            .is_some_and(|screen| screen.width == width && screen.height == height)
        {
            return Ok(());
        }
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        let history = [
            Texture::new(device, "dome history", width, height, 1, FORMAT, usage),
            Texture::new(device, "dome history", width, height, 1, FORMAT, usage),
        ];
        let motion = [
            Texture::new(device, "dome motion", width, height, 1, FORMAT, usage),
            Texture::new(device, "dome motion", width, height, 1, FORMAT, usage),
        ];
        let ao_usage = TextureUsages::TEXTURE_BINDING
            | TextureUsages::STORAGE_BINDING
            | TextureUsages::RENDER_ATTACHMENT;
        let ao = Texture::new(
            device,
            "dome ambient occlusion",
            (width / 2).max(1),
            (height / 2).max(1),
            1,
            TextureFormat::R16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
        );
        let ao_raw = Texture::new(
            device,
            "dome ambient occlusion raw",
            (width / 2).max(1),
            (height / 2).max(1),
            1,
            FORMAT,
            ao_usage,
        );
        let mut submission = Submission::new(device, "dome history clear");
        for texture in history.iter().chain(motion.iter()) {
            submission.render(Pass::new("history clear", texture, CLEAR), |_| {});
        }
        for texture in [&ao, &ao_raw] {
            submission.render(
                Pass::new("ambient occlusion clear", texture, [1.0, 1.0, 1.0, 1.0]),
                |_| {},
            );
        }
        self.ao = Some(ao);
        self.ao_raw = Some(ao_raw);
        submission
            .submit(queue)
            .map_err(|failure| submission_failure(device, SubmitPoint::Frame, failure))?;
        self.screen = Some(Screen {
            history,
            motion,
            history_at: 0,
            motion_at: 0,
            width,
            height,
        });
        self.previous = None;
        Ok(())
    }

    pub(crate) fn record(&self) -> BufferBinding<'_> {
        self.motion_record.binding(0, MOTION_BYTES)
    }

    pub(crate) fn ao(&self) -> &Texture {
        self.ao
            .as_ref()
            .expect("a prepared frame holds its ambient occlusion target")
    }

    pub(crate) fn ao_raw(&self) -> &Texture {
        self.ao_raw
            .as_ref()
            .expect("a prepared frame holds its raw ambient occlusion target")
    }

    pub(crate) fn target(&self) -> &Texture {
        let screen = self
            .screen
            .as_ref()
            .expect("a temporal frame holds its motion target");
        &screen.motion[screen.motion_at]
    }

    pub(crate) fn begin(&self, queue: &Queue, pose: Pose, vertical: f32, base: u32, previous: u32) {
        let held = self.previous.unwrap_or(pose);
        self.motion_record.write(
            queue,
            bytemuck::bytes_of(&MotionRecord {
                previous0: column(held.clip, 0),
                previous1: column(held.clip, 1),
                previous2: column(held.clip, 2),
                previous3: column(held.clip, 3),
                clip0: column(pose.clip, 0),
                clip1: column(pose.clip, 1),
                clip2: column(pose.clip, 2),
                clip3: column(pose.clip, 3),
                eye: direction(pose.eye),
                forward: direction(pose.forward),
                vertical,
                base,
                previous,
                pad0: 0,
            }),
        );
    }

    pub(crate) fn resolve(
        &mut self,
        queue: &Queue,
        submission: &mut Submission,
        frame: Frame<'_>,
        timings: Option<&Timestamps>,
    ) {
        let screen = self
            .screen
            .as_ref()
            .expect("a temporal frame holds its history");
        let pose = frame.pose;
        let previous = self.previous.unwrap_or(pose);
        let inverse = pose.clip.inverse();
        self.temporal_record.write(
            queue,
            bytemuck::bytes_of(&TemporalRecord {
                inverse0: column(inverse, 0),
                inverse1: column(inverse, 1),
                inverse2: column(inverse, 2),
                inverse3: column(inverse, 3),
                previous0: column(previous.clip, 0),
                previous1: column(previous.clip, 1),
                previous2: column(previous.clip, 2),
                previous3: column(previous.clip, 3),
                eye: direction(pose.eye),
                forward: direction(pose.forward),
                previous_eye: direction(previous.eye),
                previous_forward: direction(previous.forward),
                near: frame.near,
                far: frame.far,
                vertical: frame.vertical,
                width: screen.width as f32,
                height: screen.height as f32,
                tolerance: DEPTH_TOLERANCE,
                minimum: TEMPORAL_HISTORY_MIN,
                maximum: TEMPORAL_HISTORY_MAX,
                motion: TEMPORAL_MOTION_PIXELS,
                variance: TEMPORAL_VARIANCE,
                search: TEMPORAL_SEARCH_TEXELS,
                pad0: 0,
                pad1: 0,
                pad2: 0,
                pad3: 0,
                pad4: 0,
            }),
        );
        let pipeline = &self.temporal_pipeline;
        let record_entries = [Binding::buffer(
            program::TEMPORAL_FRAME,
            self.temporal_record.binding(0, TEMPORAL_BYTES),
        )];
        let layout = pipeline.group_layout(0);
        let record = self.record_group.resolve(layout, &record_entries, || {
            pipeline.bind_group(0, &record_entries)
        });
        let image_entries = [
            Binding::texture(program::TEMPORAL_SOURCE, frame.source),
            Binding::texture(
                program::TEMPORAL_HISTORY,
                &screen.history[screen.history_at],
            ),
            Binding::sampler(program::TEMPORAL_FILTER, &self.filter),
        ];
        let layout = pipeline.group_layout(1);
        let image = self.image_group.resolve(layout, &image_entries, || {
            pipeline.bind_group(1, &image_entries)
        });
        let gaze_entries = [
            Binding::texture(program::TEMPORAL_MOTION, &screen.motion[screen.motion_at]),
            Binding::texture(
                program::TEMPORAL_PREVIOUS,
                &screen.motion[1 - screen.motion_at],
            ),
            Binding::sampler(program::TEMPORAL_NEAREST, &self.nearest),
        ];
        let layout = pipeline.group_layout(2);
        let gaze = self.gaze_group.resolve(layout, &gaze_entries, || {
            pipeline.bind_group(2, &gaze_entries)
        });
        submission.render(
            Pass::keep("temporal", &screen.history[1 - screen.history_at])
                .timed(timings.map(|held| held.pass("temporal"))),
            |render| {
                render.draw(Draw::new(
                    &self.temporal_pipeline,
                    &[record, image, gaze],
                    FULLSCREEN_VERTICES,
                ));
            },
        );
    }

    pub(crate) fn resolved(&self) -> &Texture {
        let screen = self
            .screen
            .as_ref()
            .expect("a temporal frame holds its history");
        &screen.history[1 - screen.history_at]
    }

    pub(crate) fn reset(&mut self, device: &Device, queue: &Queue) -> Result<(), RenderFailure> {
        if let Some(screen) = &self.screen {
            let mut submission = Submission::new(device, "dome history reset");
            for texture in screen.history.iter().chain(screen.motion.iter()) {
                submission.render(Pass::new("history clear", texture, CLEAR), |_| {});
            }
            if let (Some(ao), Some(ao_raw)) = (&self.ao, &self.ao_raw) {
                submission.render(
                    Pass::new("ambient occlusion clear", ao, [1.0, 1.0, 1.0, 1.0]),
                    |_| {},
                );
                submission.render(
                    Pass::new("ambient occlusion clear", ao_raw, [1.0, 1.0, 1.0, 1.0]),
                    |_| {},
                );
            }
            submission
                .submit(queue)
                .map_err(|failure| submission_failure(device, SubmitPoint::Frame, failure))?;
        }
        self.previous = None;
        Ok(())
    }

    pub(crate) fn finish(&mut self, pose: Pose) {
        let screen = self
            .screen
            .as_mut()
            .expect("a temporal frame holds its history");
        screen.history_at = 1 - screen.history_at;
        screen.motion_at = 1 - screen.motion_at;
        self.previous = Some(pose);
    }
}

fn halton(index: u32, base: u32) -> f32 {
    let mut index = index;
    let mut fraction = 1.0;
    let mut result = 0.0;
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}

fn column(matrix: Mat4, index: usize) -> Fvec4 {
    let held = matrix.col(index);
    Fvec4 {
        x: held.x,
        y: held.y,
        z: held.z,
        w: held.w,
    }
}

fn direction(value: Vec3) -> Fvec4 {
    Fvec4 {
        x: value.x,
        y: value.y,
        z: value.z,
        w: 0.0,
    }
}

const _: () = assert!(
    MOTION_BYTES == size_of::<MotionRecord>() as u64,
    "the motion record keeps the layout its shader reads",
);
const _: () = assert!(
    TEMPORAL_BYTES == size_of::<TemporalRecord>() as u64,
    "the temporal record keeps the layout its shader reads",
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssao_step_spans_one_golden_turn_per_history_cycle() {
        let span = crate::abi::SSAO_ROTATION_STEP * SAMPLE_COUNT as f32;
        assert!(
            (span - 0.618_034).abs() < 0.000_001,
            "one cycle of {SAMPLE_COUNT} frames rotates {span} turns",
        );
    }
}

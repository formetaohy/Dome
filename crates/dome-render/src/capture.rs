pub(crate) use crate::abi::CUBE_FACES;
pub use crate::abi::PROBE_RESOLUTION;
use crate::abi::{
    ARGUMENT_WORDS, AtlasRecord, BatchRecord, CLUSTER_ARENA_WORDS, CLUSTER_RANGE_WORDS,
    CascadeRecord, LIGHT_SLICES, LIGHT_TILE, MotionRecord, NO_HIGHLIGHT, PointLightRecord,
    SHADOW_CASCADES, SkyRecord, TransparentSetupRecord, ViewRecord,
};
use crate::camera::Camera;
use crate::environment::{BakeRequest, Baked, Environment};
use crate::frame::{
    Screen, direction_record, record_of_cascade, record_of_main_view, record_of_view, vector,
};
use crate::growing::Growing;
use crate::program;
use crate::shadow::Cascade;
use crate::upload::Upload;
use crate::view::View;
use dome_ecs::{Entity, World, WorldTransform};
use dome_ecs::{State, StateHasher};
use dome_gpu::{
    AddressMode, BufferBinding, BufferUsages, ColorTarget, ColorWrites, Committed, Device,
    FilterMode, Gpu, GpuBuffer, GraphicsPipeline, MipFilter, PipelineState, Queue, Sampler,
    SamplerDesc, Scissor, Submission, Texture, TextureFormat, TextureUsages, Viewport,
};
use dome_math::{Mat4, Quat, Vec3};
use std::collections::HashMap;
use std::mem::size_of;

const VIEWS: u32 = CUBE_FACES + 1;
pub(crate) const SHADOW_VIEW: u32 = CUBE_FACES;
const PROBE_WIDTH: u32 = PROBE_RESOLUTION * CUBE_FACES;
pub(crate) const PANORAMA_WIDTH: u32 = PROBE_RESOLUTION * 4;
pub(crate) const PANORAMA_HEIGHT: u32 = PROBE_RESOLUTION * 2;
const SLOTS: usize = 3;
const VIEW_BYTES: u64 = size_of::<ViewRecord>() as u64;
const SKY_BYTES: u64 = size_of::<SkyRecord>() as u64;
const INDEX_BYTES: u64 = size_of::<u32>() as u64;
const CASCADE_BYTES: u64 = size_of::<CascadeRecord>() as u64;
const SETUP_BYTES: u64 = size_of::<AtlasRecord>() as u64;
const POINT_LIGHT_BYTES: u64 = size_of::<PointLightRecord>() as u64;
const ARGUMENT_BYTES: u64 = (ARGUMENT_WORDS * 4) as u64;
const BATCH_BYTES: u64 = size_of::<BatchRecord>() as u64;
const SETTINGS_BYTES: u64 = size_of::<TransparentSetupRecord>() as u64;
const MOTION_BYTES: u64 = size_of::<MotionRecord>() as u64;
const WORD_BYTES: u64 = 4;
const CLUSTER_BYTES: u64 = CLUSTER_RANGE_WORDS as u64 * WORD_BYTES;
const CLUSTER_ARENA_BYTES: u64 = CLUSTER_ARENA_WORDS as u64 * WORD_BYTES;
const RESERVED_BYTES: u64 = WORD_BYTES;
const CLUSTER_COLUMNS: u32 = PROBE_RESOLUTION.div_ceil(LIGHT_TILE);
const CLUSTER_ROWS: u32 = CLUSTER_COLUMNS;
const FACE_CLUSTERS: u32 = CLUSTER_COLUMNS * CLUSTER_ROWS * LIGHT_SLICES;
const FACE_CLUSTER_BYTES: u64 = FACE_CLUSTERS as u64 * CLUSTER_BYTES;
const NEAR: f32 = 0.05;
const FAR: f32 = 1_000.0;
const WIDE: f32 = std::f32::consts::FRAC_PI_2;
const PIXELS: u32 = PROBE_WIDTH * PROBE_RESOLUTION;

pub(crate) fn view_count() -> u32 {
    VIEWS
}

const FACES_OF: [(Vec3, Vec3); CUBE_FACES as usize] = [
    (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
    (Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, -1.0)),
    (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, -1.0, 0.0)),
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaptureProbe {
    captured: Option<Mat4>,
}

impl CaptureProbe {
    pub fn stale(&self, transform: Mat4) -> bool {
        self.captured != Some(transform)
    }

    pub fn captured(&mut self, transform: Mat4) {
        self.captured = Some(transform);
    }

    pub fn forget(&mut self) {
        self.captured = None;
    }
}

pub struct Capture {
    pub entity: Entity,
    pub probe: CaptureProbe,
    pub environment: Environment,
}

pub fn install_captures(world: &mut World, captures: impl IntoIterator<Item = Capture>) {
    for capture in captures {
        if !world.is_alive(capture.entity) {
            continue;
        }
        world.insert(capture.entity, capture.probe);
        world.insert(capture.entity, capture.environment);
    }
}

pub(crate) struct Probe {
    pub(crate) entity: Entity,
    pub(crate) transform: Mat4,
    pub(crate) probe: CaptureProbe,
    pub(crate) environment: Environment,
}

pub(crate) struct CaptureFrame<'a> {
    pub(crate) device: Device,
    pub(crate) queue: Queue,
    pub(crate) eye: Vec3,
    pub(crate) basis: Quat,
    pub(crate) rotation: Mat4,
    pub(crate) intensity: f32,
    pub(crate) shadow: Cascade,
    pub(crate) palette_base: u32,
    pub(crate) records: &'a [BatchRecord],
    pub(crate) slots: u32,
    pub(crate) instances: u32,
    pub(crate) points: &'a [PointLightRecord],
    pub(crate) frame: u32,
}

pub(crate) struct Pending {
    pub(crate) entity: Entity,
    pub(crate) probe: Probe,
    pub(crate) panorama: Texture,
    pub(crate) reach: Texture,
    pub(crate) face: u32,
    pub(crate) shadow_at: u32,
    pub(crate) damage: u64,
    pub(crate) request: Option<BakeRequest>,
}

impl Pending {
    pub(crate) fn drawn(&self) -> bool {
        self.face < CUBE_FACES
    }

    pub(crate) fn next_face(&self) -> u32 {
        self.face
    }

    pub(crate) fn shadowed(&self) -> bool {
        self.face == 0
    }
}

struct Slot {
    panorama: Texture,
    reach: Texture,
    pending: Option<Pending>,
}

pub(crate) struct Captures {
    pub(crate) device: Device,
    pub(crate) atlas: Texture,
    pub(crate) resolved: Texture,
    pub(crate) depth: Texture,
    pub(crate) views: GpuBuffer,
    pub(crate) skies: GpuBuffer,
    pub(crate) cascades: GpuBuffer,
    pub(crate) setup: GpuBuffer,
    pub(crate) visible: Growing,
    pub(crate) arguments: Growing,
    pub(crate) bases: Growing,
    pub(crate) pool: crate::pool::Pool,
    pub(crate) heads: GpuBuffer,
    pub(crate) settings: GpuBuffer,
    pub(crate) motion: GpuBuffer,
    pub(crate) age: HashMap<Entity, u64>,
    pub(crate) clock: u64,
    pub(crate) point_light: Growing,
    pub(crate) cluster_ranges: Growing,
    pub(crate) cluster_ids: GpuBuffer,
    pub(crate) cluster_reserved: GpuBuffer,
    pub(crate) convert: GraphicsPipeline,
    pub(crate) resolve: GraphicsPipeline,
    pub(crate) sampler: Sampler,
    slots: Vec<Slot>,
    ids: u32,
    slots_span: u32,
    point_bytes: u64,
    sky_span: u64,
    cluster_span: u64,
    view_records: Vec<ViewRecord>,
    sky_records: Vec<SkyRecord>,
    sky_bytes: Vec<u8>,
    sky_written: Vec<u8>,
    uploaded_views: Upload<ViewRecord>,
    uploaded_cascades: Upload<CascadeRecord>,
    uploaded_motion: Upload<MotionRecord>,
    visible_span: u64,
    argument_span: u64,
    results: Vec<Capture>,
    claims: HashMap<Entity, Mat4>,
}

impl Captures {
    pub(crate) fn new(context: &Gpu) -> Self {
        let device = context.device();
        let queue = Queue::of(device);
        let attachment = TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
        let depth_attachment = TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let sky_span = crate::span::padded(device.binding_alignment().max(WORD_BYTES), SKY_BYTES);
        assert!(
            CLUSTER_ARENA_BYTES <= device.limits().max_storage_buffer_binding_size,
            "the {CLUSTER_ARENA_BYTES} byte capture cluster arena outruns the device storage binding",
        );
        let setup = GpuBuffer::new(device, "dome capture atlas", SETUP_BYTES, storage);
        setup.write(
            &queue,
            bytemuck::bytes_of(&AtlasRecord {
                face: 1.0 / CUBE_FACES as f32,
                vertical: crate::frame::vertical(),
                texel: 0.5 / PROBE_RESOLUTION as f32,
                focal: 1.0 / (WIDE * 0.5).tan(),
                near: NEAR,
                far: FAR,
                pad0: 0.0,
                pad1: 0.0,
            }),
        );
        let settings = GpuBuffer::new(device, "dome capture settings", SETTINGS_BYTES, storage);
        settings.write(
            &queue,
            bytemuck::bytes_of(&TransparentSetupRecord {
                width: PROBE_WIDTH,
                height: PROBE_RESOLUTION,
                ratio: FAR / (NEAR - FAR),
                near: NEAR,
            }),
        );
        let pool = crate::pool::Pool::new(device);
        let slots = (0..SLOTS)
            .map(|_| Slot {
                panorama: panorama(device),
                reach: reach(device),
                pending: None,
            })
            .collect::<Vec<_>>();
        Self {
            device: device.clone(),
            atlas: Texture::new(
                device,
                "dome capture faces",
                PROBE_WIDTH,
                PROBE_RESOLUTION,
                1,
                TextureFormat::Rgba16Float,
                attachment,
            ),
            resolved: Texture::new(
                device,
                "dome capture resolved",
                PROBE_WIDTH,
                PROBE_RESOLUTION,
                1,
                TextureFormat::Rgba16Float,
                attachment,
            ),
            depth: Texture::new(
                device,
                "dome capture depth",
                PROBE_WIDTH,
                PROBE_RESOLUTION,
                1,
                TextureFormat::Depth32Float,
                depth_attachment,
            ),
            views: GpuBuffer::new(
                device,
                "dome capture views",
                u64::from(VIEWS) * VIEW_BYTES,
                storage,
            ),
            skies: GpuBuffer::new(
                device,
                "dome capture skies",
                u64::from(CUBE_FACES) * sky_span,
                storage,
            ),
            cascades: GpuBuffer::new(
                device,
                "dome capture cascades",
                u64::from(SHADOW_CASCADES) * CASCADE_BYTES,
                storage,
            ),
            setup,
            visible: Growing::new(device, "dome capture visible", storage),
            arguments: Growing::new(
                device,
                "dome capture arguments",
                storage | BufferUsages::INDIRECT,
            ),
            bases: Growing::new(device, "dome capture bases", storage),
            pool,
            heads: GpuBuffer::new(
                device,
                "dome capture heads",
                u64::from(PIXELS) * WORD_BYTES,
                storage,
            ),
            settings,
            motion: GpuBuffer::new(device, "dome capture motion", MOTION_BYTES, storage),
            age: HashMap::new(),
            clock: 0,
            point_light: Growing::new(device, "dome capture point lights", storage),
            cluster_ranges: Growing::new(device, "dome capture cluster ranges", storage),
            cluster_ids: GpuBuffer::new(
                device,
                "dome capture cluster ids",
                CLUSTER_ARENA_BYTES,
                storage,
            ),
            cluster_reserved: GpuBuffer::new(
                device,
                "dome capture cluster reservation",
                RESERVED_BYTES,
                storage,
            ),
            convert: GraphicsPipeline::new(
                device,
                program::capture_conversion(),
                &[
                    ColorTarget::opaque(TextureFormat::Rgba16Float),
                    ColorTarget::new(TextureFormat::R16Float, ColorWrites::RED),
                ],
                PipelineState::SCREEN,
            ),
            resolve: GraphicsPipeline::new(
                device,
                program::capture_resolve(),
                &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
                PipelineState::SCREEN,
            ),
            slots,
            ids: 0,
            slots_span: 0,
            point_bytes: 0,
            sky_span,
            cluster_span: FACE_CLUSTER_BYTES,
            view_records: Vec::new(),
            sky_records: Vec::new(),
            sky_bytes: Vec::new(),
            sky_written: Vec::new(),
            uploaded_views: Upload::default(),
            uploaded_cascades: Upload::default(),
            uploaded_motion: Upload::default(),
            visible_span: INDEX_BYTES,
            argument_span: ARGUMENT_BYTES,
            sampler: Sampler::new(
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
            results: Vec::new(),
            claims: HashMap::new(),
        }
    }

    pub(crate) fn take(&mut self) -> Vec<Capture> {
        std::mem::take(&mut self.results)
    }

    pub(crate) fn in_flight(&self, entity: Entity) -> bool {
        self.claims.contains_key(&entity)
    }

    pub(crate) fn release_claims(&mut self, world: &World) {
        self.claims.retain(|entity, transform| {
            world
                .get::<CaptureProbe>(*entity)
                .is_some_and(|probe| probe.stale(*transform))
        });
        for slot in &mut self.slots {
            if slot
                .pending
                .as_ref()
                .is_some_and(|pending| world.get::<CaptureProbe>(pending.entity).is_none())
            {
                slot.pending = None;
            }
        }
    }

    pub(crate) fn free(&self) -> Option<usize> {
        self.slots.iter().position(|slot| slot.pending.is_none())
    }

    pub(crate) fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn occupied(&self) -> bool {
        self.slots.iter().any(|slot| slot.pending.is_some())
    }

    pub(crate) fn panorama(&self, slot: usize) -> Texture {
        self.slots[slot].panorama.clone()
    }

    pub(crate) fn reach(&self, slot: usize) -> Texture {
        self.slots[slot].reach.clone()
    }

    pub(crate) fn pending(&mut self, slot: usize) -> Option<&mut Pending> {
        self.slots[slot].pending.as_mut()
    }

    pub(crate) fn begin(&mut self, mut probe: Probe, damage: u64) -> Option<usize> {
        let slot = self.free()?;
        probe.probe.captured(probe.transform);
        assert!(
            self.claims.insert(probe.entity, probe.transform).is_none(),
            "a capture renders the probe it claims once",
        );
        self.slots[slot].pending = Some(Pending {
            entity: probe.entity,
            probe,
            panorama: self.slots[slot].panorama.clone(),
            reach: self.slots[slot].reach.clone(),
            face: 0,
            shadow_at: 0,
            damage,
            request: None,
        });
        Some(slot)
    }

    pub(crate) fn damage_stamp(&self, slot: usize) -> u64 {
        self.slots[slot]
            .pending
            .as_ref()
            .expect("a baked capture holds the damage its faces saw")
            .damage
    }

    pub(crate) fn next_face(&self) -> Option<usize> {
        let mut best: Option<(u32, usize)> = None;
        for (slot, held) in self.slots.iter().enumerate() {
            let Some(pending) = &held.pending else {
                continue;
            };
            if !pending.drawn() {
                continue;
            }
            if best.is_none_or(|(face, _)| pending.face < face) {
                best = Some((pending.face, slot));
            }
        }
        best.map(|(_, slot)| slot)
    }

    pub(crate) fn face(&self, slot: usize) -> u32 {
        self.slots[slot]
            .pending
            .as_ref()
            .map_or(CUBE_FACES, Pending::next_face)
    }

    pub(crate) fn probe(&self, slot: usize) -> &Probe {
        &self.slots[slot]
            .pending
            .as_ref()
            .expect("a rendered capture holds the probe it renders")
            .probe
    }

    pub(crate) fn shadowed(&self, slot: usize) -> bool {
        self.slots[slot]
            .pending
            .as_ref()
            .is_some_and(Pending::shadowed)
    }

    pub(crate) fn shadow_at(&self, slot: usize) -> u32 {
        self.slots[slot]
            .pending
            .as_ref()
            .expect("a shadowed capture holds its pending probe")
            .shadow_at
    }

    pub(crate) fn advance_shadow(&mut self, slot: usize, at: u32) {
        self.slots[slot]
            .pending
            .as_mut()
            .expect("a shadowed capture holds its pending probe")
            .shadow_at = at;
    }

    pub(crate) fn drawn_face(&mut self, slot: usize) {
        let pending = self.slots[slot]
            .pending
            .as_mut()
            .expect("a drawn face belongs to a pending capture");
        pending.face += 1;
    }

    pub(crate) fn baked(&mut self, slot: usize, request: BakeRequest) {
        let pending = self.slots[slot]
            .pending
            .as_mut()
            .expect("a baked capture holds its pending panorama");
        assert!(
            pending.request.is_none(),
            "a capture bakes the panorama it converted once",
        );
        pending.request = Some(request);
    }

    pub(crate) fn matches(&self, slot: usize, world: &World) -> bool {
        let Some(pending) = self.slots[slot].pending.as_ref() else {
            return false;
        };
        let held = &pending.probe.environment;
        world
            .get::<WorldTransform>(pending.entity)
            .is_some_and(|transform| transform.0 == pending.probe.transform)
            && world.get::<CaptureProbe>(pending.entity).is_some()
            && world
                .get::<Environment>(pending.entity)
                .is_some_and(|environment| {
                    environment.identity() == held.identity()
                        && environment.intensity == held.intensity
                        && environment.background == held.background
                        && environment.local == held.local
                        && environment.blend == held.blend
                })
    }

    pub(crate) fn discard(&mut self, slot: usize) {
        let pending = self.slots[slot]
            .pending
            .take()
            .expect("a discarded capture answers the bake it submitted");
        if self.claims.get(&pending.entity) == Some(&pending.probe.transform) {
            self.claims.remove(&pending.entity);
        }
        self.slots[slot].panorama = panorama(&self.device);
        self.slots[slot].reach = reach(&self.device);
    }

    pub(crate) fn settle(&mut self, slot: usize, baked: Baked, sampler: &Sampler) {
        let pending = self.slots[slot]
            .pending
            .take()
            .expect("a settled capture answers the bake it submitted");
        let held = &pending.probe.environment;
        let mut environment = Environment::new(
            baked.radiance,
            pending.panorama,
            sampler.clone(),
            baked.levels,
            baked.irradiance,
        );
        environment.intensity = held.intensity;
        environment.background = held.background;
        environment.local = held.local;
        environment.blend = held.blend;
        environment.reach = Some(pending.reach);
        self.slots[slot].panorama = panorama(&self.device);
        self.slots[slot].reach = reach(&self.device);
        self.results.push(Capture {
            entity: pending.entity,
            probe: pending.probe.probe,
            environment,
        });
    }

    pub(crate) fn setup(&self) -> BufferBinding<'_> {
        self.setup.binding(0, SETUP_BYTES)
    }

    pub(crate) fn view(&self, view: u32) -> BufferBinding<'_> {
        self.views.binding(u64::from(view) * VIEW_BYTES, VIEW_BYTES)
    }

    pub(crate) fn sky(&self, face: u32) -> BufferBinding<'_> {
        self.skies
            .binding(u64::from(face) * self.sky_span, SKY_BYTES)
    }

    pub(crate) fn cascades(&self) -> BufferBinding<'_> {
        self.cascades
            .binding(0, u64::from(SHADOW_CASCADES) * CASCADE_BYTES)
    }

    pub(crate) fn shadow_arguments(&self, position: u32, draws: u32) -> BufferBinding<'_> {
        self.arguments(SHADOW_VIEW, position, draws)
    }

    pub(crate) fn visible_view(&self, view: u32) -> BufferBinding<'_> {
        let offset = u64::from(view) * self.visible_span;
        self.visible
            .buffer()
            .binding(offset, u64::from(self.slots_span).max(1) * INDEX_BYTES)
    }

    pub(crate) fn argument_view(&self, view: u32) -> BufferBinding<'_> {
        let offset = u64::from(view) * self.argument_span;
        self.arguments
            .buffer()
            .binding(offset, u64::from(self.ids).max(1) * ARGUMENT_BYTES)
    }

    pub(crate) fn arguments(&self, view: u32, position: u32, draws: u32) -> BufferBinding<'_> {
        let base = u64::from(view) * self.argument_span + u64::from(position) * ARGUMENT_BYTES;
        self.arguments
            .buffer()
            .binding(base, u64::from(draws) * ARGUMENT_BYTES)
    }

    pub(crate) fn bases(&self) -> BufferBinding<'_> {
        self.bases
            .buffer()
            .binding(0, u64::from(self.ids).max(1) * BATCH_BYTES)
    }

    pub(crate) fn heads_view(&self) -> BufferBinding<'_> {
        self.heads.binding(0, self.heads.size())
    }

    pub(crate) fn nodes(&self) -> BufferBinding<'_> {
        self.pool.nodes()
    }

    pub(crate) fn control(&self) -> BufferBinding<'_> {
        self.pool.control()
    }

    pub(crate) fn settings_view(&self) -> BufferBinding<'_> {
        self.settings.binding(0, SETTINGS_BYTES)
    }

    pub(crate) fn motion_view(&self) -> BufferBinding<'_> {
        self.motion.binding(0, MOTION_BYTES)
    }

    pub(crate) fn arguments_buffer(&self) -> &GpuBuffer {
        self.arguments.buffer()
    }

    pub(crate) fn argument_span_of(&self) -> u64 {
        self.argument_span
    }

    pub(crate) fn stamp(&mut self, entity: Entity) {
        self.clock = self.clock.wrapping_add(1);
        self.age.insert(entity, self.clock);
    }

    pub(crate) fn age_of(&self, entity: Entity) -> Option<u64> {
        self.age.get(&entity).copied()
    }

    pub(crate) fn release_ages(&mut self, world: &World) {
        self.age.retain(|entity, _| world.is_alive(*entity));
    }

    pub(crate) fn point_lights(&self) -> BufferBinding<'_> {
        self.point_light
            .buffer()
            .binding(0, self.point_bytes.max(POINT_LIGHT_BYTES))
    }

    pub(crate) fn face_ranges(&self, face: u32) -> BufferBinding<'_> {
        self.cluster_ranges
            .buffer()
            .binding(u64::from(face) * self.cluster_span, FACE_CLUSTER_BYTES)
    }

    pub(crate) fn face_clear(&self, face: u32) -> (u64, u64) {
        (u64::from(face) * self.cluster_span, FACE_CLUSTER_BYTES)
    }

    pub(crate) fn ranges(&self) -> BufferBinding<'_> {
        self.cluster_ranges
            .buffer()
            .binding(0, u64::from(CUBE_FACES) * self.cluster_span)
    }

    pub(crate) fn light_ids(&self) -> BufferBinding<'_> {
        self.cluster_ids.binding(0, CLUSTER_ARENA_BYTES)
    }

    pub(crate) fn reservation(&self) -> BufferBinding<'_> {
        self.cluster_reserved.binding(0, RESERVED_BYTES)
    }

    pub(crate) fn cluster_columns(&self) -> u32 {
        CLUSTER_COLUMNS
    }

    pub(crate) fn cluster_rows(&self) -> u32 {
        CLUSTER_ROWS
    }

    pub(crate) fn prepare(
        &mut self,
        frame: &CaptureFrame<'_>,
    ) -> Result<(), crate::failure::RenderFailure> {
        let alignment = frame.device.binding_alignment().max(WORD_BYTES);
        self.pool.ensure(&frame.device, &frame.queue, PIXELS);
        self.sky_span = crate::span::padded(alignment, SKY_BYTES);
        self.cluster_span = crate::span::padded(alignment, FACE_CLUSTER_BYTES);
        self.point_bytes = (frame.points.len() as u64 * POINT_LIGHT_BYTES).max(POINT_LIGHT_BYTES);
        self.slots_span = frame.slots.max(1);
        self.ids = frame.records.len() as u32;
        self.visible_span =
            crate::span::padded(alignment, u64::from(self.slots_span) * INDEX_BYTES);
        self.argument_span =
            crate::span::padded(alignment, u64::from(self.ids.max(1)) * ARGUMENT_BYTES);
        self.point_light
            .fit(&frame.device, &frame.queue, self.point_bytes)
            .map_err(|failure| {
                crate::failure::submission_failure(
                    &frame.device,
                    crate::failure::SubmitPoint::Capture,
                    failure,
                )
            })?;
        self.bases
            .fit(
                &frame.device,
                &frame.queue,
                u64::from(self.ids) * BATCH_BYTES,
            )
            .map_err(|failure| {
                crate::failure::submission_failure(
                    &frame.device,
                    crate::failure::SubmitPoint::Capture,
                    failure,
                )
            })?;
        if self.ids > 0 {
            self.bases
                .buffer()
                .write(&frame.queue, bytemuck::cast_slice(frame.records));
        }
        self.cluster_ranges
            .fit(
                &frame.device,
                &frame.queue,
                u64::from(CUBE_FACES) * self.cluster_span,
            )
            .map_err(|failure| {
                crate::failure::submission_failure(
                    &frame.device,
                    crate::failure::SubmitPoint::Capture,
                    failure,
                )
            })?;
        if !frame.points.is_empty() {
            self.point_light
                .buffer()
                .write(&frame.queue, bytemuck::cast_slice(frame.points));
        }
        let camera = Camera::new(WIDE, NEAR, FAR);
        let instances = frame.instances;
        let axes = FACES_OF.map(|(forward, up)| {
            (
                frame.basis.rotate_vec3(forward),
                frame.basis.rotate_vec3(up),
            )
        });
        let views = axes.map(|(forward, up)| face_view(frame, forward, up));
        self.view_records.clear();
        for (face, view) in views.iter().enumerate() {
            let screen = Screen {
                width: PROBE_RESOLUTION,
                height: PROBE_RESOLUTION,
                vertical: crate::frame::vertical(),
                hzb_levels: 0,
                cluster_x: CLUSTER_COLUMNS,
                cluster_y: CLUSTER_ROWS,
                point_lights: frame.points.len() as u32,
                cluster_offset: face as u32 * (self.cluster_span / WORD_BYTES) as u32,
                highlight: NO_HIGHLIGHT,
                frame: frame.frame,
            };
            self.view_records.push(record_of_main_view(
                view,
                instances,
                frame.eye,
                axes[face].0,
                frame.palette_base,
                camera,
                screen,
            ));
        }
        let shadow_view = View::of(frame.shadow.clip);
        self.view_records.push(record_of_view(
            &shadow_view,
            instances,
            Vec3::ZERO,
            Vec3::Z,
            frame.palette_base,
            frame.frame,
        ));
        self.uploaded_motion.write(
            &frame.queue,
            &self.motion,
            &[MotionRecord {
                previous0: self.view_records[0].clip0,
                previous1: self.view_records[0].clip1,
                previous2: self.view_records[0].clip2,
                previous3: self.view_records[0].clip3,
                clip0: self.view_records[0].clip0,
                clip1: self.view_records[0].clip1,
                clip2: self.view_records[0].clip2,
                clip3: self.view_records[0].clip3,
                eye: self.view_records[0].eye,
                forward: self.view_records[0].forward,
                vertical: crate::frame::vertical(),
                base: frame.palette_base,
                previous: frame.palette_base,
                pad0: 0,
            }],
        );
        self.uploaded_views
            .write(&frame.queue, &self.views, &self.view_records);
        self.sky_records.clear();
        self.sky_records
            .extend(views.iter().map(|view| sky_record(view, frame)));
        self.sky_bytes.clear();
        self.sky_bytes
            .resize((u64::from(CUBE_FACES) * self.sky_span) as usize, 0);
        for (face, record) in self.sky_records.iter().enumerate() {
            let start = face * self.sky_span as usize;
            self.sky_bytes[start..start + SKY_BYTES as usize]
                .copy_from_slice(bytemuck::bytes_of(record));
        }
        if self.sky_bytes != self.sky_written {
            self.skies.write(&frame.queue, &self.sky_bytes);
            std::mem::swap(&mut self.sky_bytes, &mut self.sky_written);
        }
        self.uploaded_cascades.write(
            &frame.queue,
            &self.cascades,
            &[record_of_cascade(&frame.shadow); SHADOW_CASCADES as usize],
        );
        self.arguments
            .fit(
                &frame.device,
                &frame.queue,
                u64::from(VIEWS) * self.argument_span,
            )
            .map_err(|failure| {
                crate::failure::submission_failure(
                    &frame.device,
                    crate::failure::SubmitPoint::Capture,
                    failure,
                )
            })?;
        self.visible
            .fit(
                &frame.device,
                &frame.queue,
                u64::from(VIEWS) * self.visible_span,
            )
            .map_err(|failure| {
                crate::failure::submission_failure(
                    &frame.device,
                    crate::failure::SubmitPoint::Capture,
                    failure,
                )
            })?;
        Ok(())
    }

    pub(crate) fn feedback(&mut self, submission: &mut Submission) {
        self.pool.feedback(submission);
    }

    pub(crate) fn overflow(&self) -> (&GpuBuffer, u64) {
        self.pool.overflow()
    }

    pub(crate) fn committed(&mut self, committed: &Committed) {
        self.pool.committed(committed);
    }

    pub(crate) fn adapt(
        &mut self,
        device: &Device,
        queue: &Queue,
    ) -> Result<(), dome_gpu::GpuFailure> {
        self.pool.adapt(device, queue)
    }
}

fn panorama(device: &Device) -> Texture {
    Texture::new(
        device,
        "dome capture panorama",
        PANORAMA_WIDTH,
        PANORAMA_HEIGHT,
        1,
        TextureFormat::Rgba16Float,
        TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
    )
}

fn reach(device: &Device) -> Texture {
    Texture::new(
        device,
        "dome capture reach",
        PANORAMA_WIDTH,
        PANORAMA_HEIGHT,
        1,
        TextureFormat::R16Float,
        TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
    )
}

pub(crate) fn face_viewport(face: u32) -> Viewport {
    Viewport::new(
        (face * PROBE_RESOLUTION) as f32,
        0.0,
        PROBE_RESOLUTION as f32,
        PROBE_RESOLUTION as f32,
    )
}

pub(crate) fn face_scissor(face: u32) -> Scissor {
    Scissor::new(
        face * PROBE_RESOLUTION,
        0,
        PROBE_RESOLUTION,
        PROBE_RESOLUTION,
    )
}

fn face_view(frame: &CaptureFrame<'_>, forward: Vec3, up: Vec3) -> View {
    let projection = Mat4::perspective(WIDE, 1.0, NEAR, FAR);

    View::of(projection * Mat4::look_at(frame.eye, frame.eye + forward.normalize(), up.normalize()))
}

fn sky_record(view: &View, frame: &CaptureFrame<'_>) -> SkyRecord {
    let inverse = view.clip.inverse();
    SkyRecord {
        inverse0: vector(inverse.col(0)),
        inverse1: vector(inverse.col(1)),
        inverse2: vector(inverse.col(2)),
        inverse3: vector(inverse.col(3)),
        eye: direction_record(frame.eye),
        environment0: vector(frame.rotation.col(0)),
        environment1: vector(frame.rotation.col(1)),
        environment2: vector(frame.rotation.col(2)),
        intensity: frame.intensity,
        pad0: 0,
        pad1: 0,
        pad2: 0,
    }
}

const _: () = assert!(
    CASCADE_BYTES == size_of::<CascadeRecord>() as u64,
    "the capture cascade record keeps the layout its shader reads",
);

impl State for CaptureProbe {
    fn feed_state(&self, state: &mut StateHasher) {
        match self.captured {
            Some(transform) => {
                state.feed_bool(true);
                state.feed_mat4(&transform);
            }
            None => state.feed_bool(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(probe: &CaptureProbe) -> u64 {
        let mut state = StateHasher::new();
        probe.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn every_capture_probe_field_reaches_the_digest() {
        let empty = CaptureProbe::default();
        let mut captured = CaptureProbe::default();
        captured.captured(Mat4::IDENTITY);
        assert_ne!(digest(&empty), digest(&captured));
        let mut moved = CaptureProbe::default();
        moved.captured(Mat4::from_translation(Vec3::X));
        assert_ne!(digest(&captured), digest(&moved));
        captured.forget();
        assert_eq!(digest(&empty), digest(&captured));
    }
}

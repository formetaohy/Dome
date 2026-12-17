mod assets;
mod bounds;
mod capture;
mod channel;
mod graph;
mod groups;
mod pass;
mod present;
mod query;
mod scene;
mod scratch;
mod setup;
mod view_plan;
mod view_state;
mod vsm;

mod record;

use channel::ChannelFrame;
use graph::Graph;
use groups::Groups;
use present::{InFlight, MAX_IN_FLIGHT_FRAMES, Queued, spot_cone_gap};
use record::{FrameRecord, FrameShared};
use scene::Collection;
use scratch::Scratch;
use view_plan::{PlanRequest, plan_views};
use view_state::ViewState;
use vsm::{
    BLUR_BOUND_STRIDE, BlurBounds, POINT_SHADOW_NONE, ProbePrepare, ShadowPrepare, VirtualShadows,
    point_base, point_generation, probe_base, probe_generation, smooth_grace_display,
};

use crate::abi::Fvec4;
use crate::abi::{
    ARGUMENT_WORDS, BatchRecord, CLUSTER_ADDS_LIGHTS, CLUSTER_ARENA_WORDS, CLUSTER_DROPPED_LIGHTS,
    CLUSTER_RANGE_WORDS, CLUSTER_TILES, CascadeRecord, DebugLineRecord, InstanceRecord,
    JointRecord, LIGHT_SLICES, LIGHT_TILE, LightRecord, MaterialRecord, NO_HIGHLIGHT,
    POINT_LIGHT_WORDS, PointLightRecord, SHADOW_CASCADES, SkyRecord, ViewRecord, WORKGROUP,
};
use crate::capture::{Capture, CaptureFrame, CaptureProbe, Captures, Probe};
use crate::damage::Damage;
use crate::environment::{
    Atmosphere, AtmosphereBaker, AtmospherePanorama, BakeRequest, Baked, Baker, Environment,
};
use crate::failure::{
    FailureStats, RenderFailure, RenderState, SubmitPoint, gpu_failure, message_failure,
};
use crate::frame::{
    Batch, Placement, Run, Screen, direction_record, record_of, record_of_cascade,
    record_of_depth_view, record_of_main_view, vector,
};
use crate::growing::Growing;
use crate::hzb::{CullTarget, Hzb, HzbPipelines};
use crate::instance::{MaterialBinding, MeshInstance};
use crate::instances::Instances;
use crate::light::{PointLight, SpotLight};
use crate::line::Lines;
use crate::material::{AlphaMode, Material, MaterialDesc, MaterialLibrary};
use crate::mesh::{GeometryError, Mesh, MeshLibrary};
use crate::mip::MipGenerator;
use crate::palette::Palettes;
use crate::pick::{Pick, PickFrame, PickHit, PickResources, Picker};
use crate::point_slot::PointSlot;
use crate::post::Post;
use crate::probe::Probes;
use crate::program;
use crate::shading::{ShadeTables, Shading};
use crate::shadow::{self, Cascade, Travel};
use crate::skin::{Skin, SkinAnchor};
use crate::span;
use crate::statistics::Statistics;
use crate::stats::{Footprint, FrameStats, LightWorkload, Memory, Workload};
use crate::temporality::{Frame, Pose, Temporality};
use crate::transparency::Transparency;
use crate::upload::Upload;
use crate::view::View;
use dome_ecs::{
    ColorOverride, EffectiveHidden, Entity, IntensityOverride, MorphWeights, PreviousTransform,
    RangeOverride, SpotInnerOverride, SpotOuterOverride, World, WorldTransform,
};
use dome_gpu::{
    AddressMode, BindGroup, BufferUsages, ColorTarget, CompareFunction, ComputePipeline, Culling,
    DepthOps, Device, Draw, FilterMode, Gpu, GpuBuffer, GpuUnavailable, GraphicsPipeline,
    MipFilter, Pass, PipelineState, Queue, Readback, Sampler, SamplerDesc, Submission,
    SubmissionIndex, SurfaceFrame, Texture, TextureFormat, TextureUsages, Timestamps, Viewport,
};
use dome_math::{Mat4, Vec2, Vec3};
use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::size_of;

const VIEW_BYTES: u64 = size_of::<ViewRecord>() as u64;
const LIGHT_BYTES: u64 = size_of::<LightRecord>() as u64;
const CASCADE_BYTES: u64 = size_of::<CascadeRecord>() as u64;
const INSTANCE_BYTES: u64 = size_of::<InstanceRecord>() as u64;
const INDEX_BYTES: u64 = size_of::<u32>() as u64;
const MATERIAL_BYTES: u64 = size_of::<MaterialRecord>() as u64;
const POINT_LIGHT_BYTES: u64 = size_of::<PointLightRecord>() as u64;
const CLUSTER_BYTES: u64 = CLUSTER_RANGE_WORDS as u64 * WORD_BYTES;
const CLUSTER_ARENA_BYTES: u64 = CLUSTER_ARENA_WORDS as u64 * WORD_BYTES;
const RESERVED_BYTES: u64 = WORD_BYTES;
const ARGUMENT_BYTES: u64 = (ARGUMENT_WORDS * 4) as u64;
const BATCH_BYTES: u64 = size_of::<BatchRecord>() as u64;
const WORD_BYTES: u64 = 4;
const MESH_UPLOAD_BYTES: u64 = 8 << 20;
const JOINT_BYTES: u64 = size_of::<JointRecord>() as u64;
const DEBUG_LINE_BYTES: u64 = size_of::<DebugLineRecord>() as u64;
const SKY_BYTES: u64 = size_of::<SkyRecord>() as u64;
const SKY_VERTICES: u32 = 3;
const CLEAR_VERTICES: u32 = 3;
const CASCADE_COUNT: u32 = SHADOW_CASCADES;
const STATISTICS_DRAW: u32 = 0;
const STATISTICS_DEPTH: u32 = 1;
const STATISTICS_CASCADE: u32 = 2;
const STATISTICS_CELL: u32 = STATISTICS_CASCADE + CASCADE_COUNT;
const STATISTICS_OVERFLOW_WORD: usize = 0;

#[derive(Clone, Copy)]

struct CaptureInputs<'a> {
    batches: &'a [Batch],
    records: &'a [BatchRecord],
    points: &'a [PointLightRecord],
    instances: u32,
    slots: u32,
    opaque: u32,
    frame: u32,
}
pub enum Target<'a> {
    Texture(&'a Texture),
    Surface(Box<SurfaceFrame>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl ViewRect {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        assert!(
            width > 0 && height > 0,
            "a view rect at ({x}, {y}) spans {width} by {height}",
        );
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn full(width: u32, height: u32) -> Self {
        Self::new(0, 0, width, height)
    }

    fn assert_within(self, width: u32, height: u32) {
        assert!(
            self.x
                .checked_add(self.width)
                .is_some_and(|right| right <= width)
                && self
                    .y
                    .checked_add(self.height)
                    .is_some_and(|bottom| bottom <= height),
            "a view rect of {} by {} at ({}, {}) outruns a {width} by {height} target",
            self.width,
            self.height,
            self.x,
            self.y,
        );
    }
}

pub struct RenderView<'a> {
    pub target: Target<'a>,
    pub rect: Option<ViewRect>,
    pub camera: Option<Entity>,
    pub light: Option<Entity>,
    pub environment: Option<Entity>,
    pub offset: Vec3,
}

impl<'a> RenderView<'a> {
    pub fn new(target: Target<'a>) -> Self {
        Self {
            target,
            rect: None,
            camera: None,
            light: None,
            environment: None,
            offset: Vec3::ZERO,
        }
    }

    pub fn offset(mut self, offset: Vec3) -> Self {
        self.offset = offset;
        self
    }

    pub fn rect(mut self, rect: ViewRect) -> Self {
        self.rect = Some(rect);
        self
    }

    pub fn camera(mut self, camera: Entity) -> Self {
        self.camera = Some(camera);
        self
    }

    pub fn light(mut self, light: Entity) -> Self {
        self.light = Some(light);
        self
    }

    pub fn environment(mut self, environment: Entity) -> Self {
        self.environment = Some(environment);
        self
    }
}

enum Retired {
    Mesh(Mesh),
    Material(Material),
}

#[derive(Clone, Copy)]
struct ViewPose {
    eye: Vec3,
}

pub struct Renderer {
    device: Device,
    queue: Queue,
    format: TextureFormat,
    cull: ComputePipeline,
    depth_cull: ComputePipeline,
    capture_cull: ComputePipeline,
    shadow_occluder: ComputePipeline,
    cluster_append: ComputePipeline,
    draw: GraphicsPipeline,
    draw_two_sided: GraphicsPipeline,
    capture_draw: GraphicsPipeline,
    capture_draw_two_sided: GraphicsPipeline,
    capture_blended: GraphicsPipeline,
    capture_blended_two_sided: GraphicsPipeline,
    transparent_draw: GraphicsPipeline,
    transparent_draw_two_sided: GraphicsPipeline,
    scene_depth: Option<Texture>,
    sky: GraphicsPipeline,
    sky_behind: GraphicsPipeline,
    sky_live: GraphicsPipeline,
    live_bindings_group: BindGroup,
    capture_sky: GraphicsPipeline,
    capture_clear: GraphicsPipeline,
    sky_record: GpuBuffer,
    sky_shade: BindGroup,
    line_pipeline: GraphicsPipeline,
    post: Post,
    shadow: GraphicsPipeline,
    shadow_two_sided: GraphicsPipeline,
    shadow_clear: GraphicsPipeline,
    shadow_stale: bool,
    depth: GraphicsPipeline,
    depth_two_sided: GraphicsPipeline,
    hzb_base: GraphicsPipeline,
    hzb_reduce: GraphicsPipeline,
    hzb_sampler: Sampler,
    hzb: Option<Hzb>,
    history: Option<ViewRecord>,
    meshes: MeshLibrary,
    materials: MaterialLibrary,
    material_records: Growing,
    vsm: VirtualShadows,
    blur_horizontal: ComputePipeline,
    blur_vertical: ComputePipeline,
    blur_bounds: GpuBuffer,
    ssao: ComputePipeline,
    ssao_blur: GraphicsPipeline,
    ssao_record: GpuBuffer,
    views: GpuBuffer,
    light: GpuBuffer,
    shadow_sampler: Sampler,
    shading: Shading,
    shade_tables: ShadeTables,
    baker: Baker,
    atmospheres: AtmosphereBaker,
    captures: Captures,
    ambient: Option<crate::shading::ShadingIdentity>,
    demand: crate::demand::MaterialDemand,
    view_poses: Vec<Option<ViewPose>>,
    cascades: GpuBuffer,
    instance_buffer: Growing,
    lod_state: Growing,
    instances: Instances,
    depth_visible: Growing,
    depth_arguments: Growing,
    main_visible: Growing,
    main_arguments: Growing,
    batch_bases: Growing,
    main_ids: Vec<u32>,
    batches: crate::batches::Batches,
    shadow_visible: Growing,
    shadow_arguments: Growing,
    shadow_span: u64,
    shadow_visible_span: u64,
    point_light: Growing,
    cluster_ranges: Growing,
    cluster_ids: GpuBuffer,
    cluster_reserved: GpuBuffer,
    cluster_tally: GpuBuffer,
    cluster_range_capacity: u64,
    cluster_view: Option<ViewRecord>,
    cluster_lights: Vec<PointLightRecord>,
    views_up: Upload<ViewRecord>,
    cascades_up: Upload<CascadeRecord>,
    light_up: Upload<LightRecord>,
    sky_up: Upload<SkyRecord>,
    points_up: Upload<PointLightRecord>,
    page_tables: Vec<Option<BindGroup>>,
    opaque_runs: Vec<Run>,
    all_runs: Vec<Run>,
    palettes: Palettes,
    mip: MipGenerator,
    line_records: Growing,
    line_staging: Vec<DebugLineRecord>,
    line_group: Option<BindGroup>,
    line_vertices: u32,
    picker: Picker,
    pick_frames: Vec<PickFrame>,
    pick_requests: VecDeque<query::PickRequest>,
    pick_active: Option<query::PickActive>,
    pick_cache: HashMap<query::PickCacheKey, Pick>,
    pick_epoch: u64,
    point_slot: PointSlot,
    light_cache: scene::LightCache,
    transparency: Transparency,
    temporality: Temporality,
    scratch: Scratch,
    groups: Groups,
    spheres: Vec<(Entity, (Vec3, f32))>,
    damage: Damage,
    material_shadow: Vec<u32>,
    material_dirty: Vec<u32>,
    material_runs: Vec<std::ops::Range<u32>>,
    probes: Probes,
    interpolation: f32,
    graph: Graph,
    frames: InFlight<SubmissionIndex>,
    retired: Vec<(u64, Retired)>,
    timestamps: Option<Timestamps>,
    profiling: bool,
    queued: VecDeque<Queued>,
    statistics: Statistics,
    cluster_statistics: u32,
    capture_cluster_statistics: u32,
    capture_statistics: u32,
    transparency_statistics: u32,
    capture_overflow_statistics: u32,
    lod_statistics: u32,
    frame: u64,
    reflection_generations: u32,
    reflection_relax_streak: u32,
    reflection_gain_display: Option<f32>,
    cascade_grace_display: Option<f32>,
    point_grace_display: Option<f32>,
    reflection_gain: Readback,
    reflection_pixels: u32,
    memory: Memory,
    journal_reader: Option<usize>,
    mesh_generation: u64,
    skin_generation: u64,
    skin_joints: std::collections::HashMap<Entity, Vec<Entity>>,
    view_states: Vec<Option<ViewState>>,
    view_pool: HashMap<(u32, u32), Vec<ViewState>>,
    post_pool: HashMap<(u32, u32), Post>,
    failure_stats: FailureStats,
    failure_state: RenderState,
}

impl Renderer {
    pub fn failure_state(&self) -> &RenderState {
        &self.failure_state
    }

    pub fn failure_stats(&self) -> &FailureStats {
        &self.failure_stats
    }

    pub(crate) fn record_failure(&mut self, failure: RenderFailure) -> RenderFailure {
        self.failure_stats
            .record(failure.point(), failure.message());
        if matches!(self.failure_state, RenderState::Healthy) {
            self.failure_state = RenderState::Failed(failure.clone());
        }
        failure
    }

    pub(crate) fn finish<T>(
        &mut self,
        result: Result<T, RenderFailure>,
    ) -> Result<T, RenderFailure> {
        match result {
            Ok(value) => Ok(value),
            Err(failure) => Err(self.record_failure(failure)),
        }
    }

    pub(crate) fn healthy(&self) -> Result<(), RenderFailure> {
        match &self.failure_state {
            RenderState::Healthy => Ok(()),
            RenderState::Failed(failure) => Err(failure.clone()),
        }
    }

    pub fn render(
        &mut self,
        world: &mut World,
        target: Target<'_>,
        clear: [f32; 4],
        highlight: Option<Entity>,
    ) -> Result<(), RenderFailure> {
        self.render_views(world, vec![RenderView::new(target)], clear, highlight)
    }

    pub fn render_views(
        &mut self,
        world: &mut World,
        views: Vec<RenderView<'_>>,
        clear: [f32; 4],
        highlight: Option<Entity>,
    ) -> Result<(), RenderFailure> {
        self.healthy()?;
        let result = self.render_views_inner(world, views, clear, highlight);
        self.finish(result)
    }

    fn render_views_inner(
        &mut self,
        world: &mut World,
        views: Vec<RenderView<'_>>,
        clear: [f32; 4],
        highlight: Option<Entity>,
    ) -> Result<(), RenderFailure> {
        self.release_retired()?;
        self.progress_mesh_uploads_inner(MESH_UPLOAD_BYTES)?;
        self.settle_memory()?;
        let materials_changed = self.flush_materials()?;
        self.settle_captures_inner(world)?;
        let drawn = self.frame.wrapping_add(1);
        let clock = self.timestamps.take();
        let timings = if self.profiling { clock.as_ref() } else { None };
        if let Some(held) = timings {
            held.begin();
        }
        let phase = self.interpolation;
        let jitter = self.temporality.jitter(drawn as u32);
        let mut surface = None;
        let plans = plan_views(
            &mut self.vsm,
            PlanRequest {
                limit: self.device.limits().max_texture_dimension_2d,
                jitter,
                drawn: drawn as u32,
                world,
                phase,
                views,
            },
            &mut surface,
        );
        if self.view_states.is_empty() {
            self.view_states.push(None);
        }
        if self.view_states.len() < plans.len() {
            self.view_states.resize_with(plans.len(), || None);
        }
        for at in plans.len()..self.view_states.len() {
            if let Some(held) = self.view_states[at].take() {
                self.release_view_state(held);
            }
        }
        self.view_states.truncate(plans.len().max(1));
        for (at, _) in plans.iter().enumerate().skip(1) {
            if self.view_states[at].is_none() {
                let held = self.acquire_view_state((plans[at].width, plans[at].height))?;
                self.view_states[at] = Some(held);
            }
        }
        let post_keys = plans
            .iter()
            .map(|plan| (plan.width, plan.height))
            .collect::<HashSet<_>>();
        let primary = &plans[0];
        let mut scratch = std::mem::take(&mut self.scratch);
        let collection = self.collect(
            world,
            highlight,
            phase,
            primary.eye,
            materials_changed,
            &mut scratch,
        )?;
        self.absorb_damage(world, &collection);
        let motions = plans
            .iter()
            .enumerate()
            .map(|(at, plan)| {
                self.view_poses
                    .get(at)
                    .and_then(|held| *held)
                    .map_or(Vec3::ZERO, |previous| {
                        (plan.eye - previous.eye) * crate::abi::DEMAND_MOTION_LEAD
                    })
            })
            .collect::<Vec<_>>();
        self.view_poses.clear();
        self.view_poses
            .extend(plans.iter().map(|plan| Some(ViewPose { eye: plan.eye })));
        let views_for_demand: Vec<(&View, f32, Vec3)> = plans
            .iter()
            .enumerate()
            .map(|(at, plan)| {
                (
                    &plan.view,
                    (plan.camera.far - plan.camera.near) * 0.05,
                    motions[at],
                )
            })
            .collect();
        let instances = self
            .instances
            .slots()
            .iter()
            .filter_map(|slot| {
                let record = slot.record?;
                let material = self.materials.handle(record.material)?;
                let (center, radius) = slot.bounds?;
                Some((material, center, radius))
            })
            .collect::<Vec<_>>();
        self.demand = crate::demand::classify(&views_for_demand, &instances);
        let template = plans[0].environment.clone();
        let probes_changed = self
            .probes
            .prepare(&self.queue, world, primary.eye, template)?;
        if probes_changed {
            self.ambient = None;
            for state in self.view_states.iter_mut().flatten() {
                state.ambient = None;
            }
        }
        let (capture_rotation, capture_intensity) = match plans[0].environment.as_ref() {
            Some(held) => (
                Mat4::from_quat(plans[0].environment_transform.rotation().inverse()),
                held.intensity,
            ),
            None => (Mat4::IDENTITY, 0.0),
        };
        let mut probe = if self.captures_ready() {
            self.stale_probe(world)
        } else {
            None
        };
        let reallocated = self.upload(
            &collection.uploads,
            collection.batch_records,
            collection.batch_runs,
            collection.slots,
        )?;
        let lost = reallocated || self.shadow_stale;
        self.shadow_stale = false;
        let cascades: Vec<[Cascade; CASCADE_COUNT as usize]> =
            plans.iter().map(|plan| plan.cascades).collect();
        self.vsm.prepare(
            &self.queue,
            ShadowPrepare {
                cascades: &cascades,
                points: collection.casting,
                instances: &self.instances,
                swept: collection.swept,
                palette_base: self.palettes.base(),
                total: collection.total,
                lost,
                frame: drawn as u32,
            },
        );
        let blended = collection.depth_batches < collection.batches.len() as u32;
        let empty = collection.total == 0;
        if collection.total == 0 {
            self.picker.stage(&[], &[], 0, 0);
        } else {
            self.picker.stage(
                collection.batches,
                collection.entities,
                collection.slots,
                collection.batch_records.len() as u32,
            );
        }
        self.pick_frames.clear();
        self.pick_epoch = self.pick_epoch.wrapping_add(1);
        let pick_version = query::pick_version(world);
        self.pick_frames
            .extend(plans.iter().enumerate().map(|(view, plan)| PickFrame {
                view,
                clip: plan.cluster.clip,
                rect: plan.rect,
                eye: plan.eye,
                forward: plan.forward,
                camera: plan.camera,
                vertical: plan.vertical,
                palette_base: self.palettes.base(),
                frame: drawn as u32,
                version: pick_version,
            }));
        let snapshots = self
            .pick_frames
            .iter()
            .map(PickFrame::snapshot)
            .collect::<Vec<_>>();
        self.pick_cache
            .retain(|key, _| snapshots.contains(&key.snapshot));
        self.graph.build(empty, blended);
        self.graph.compile();
        let mut submission = Submission::new(&self.device, "dome frame");
        let mut bake = None;
        self.atmospheres.begin_frame();
        for (at, plan) in plans.iter().enumerate() {
            let mut state = if at == 0 {
                None
            } else {
                self.view_states[at].take()
            };
            if let Some(held) = state.as_mut() {
                held.resolution = (plan.width, plan.height);
                self.swap_view_state(held);
            }
            let post_key = (plan.width, plan.height);
            let mut held_post = self
                .post_pool
                .remove(&post_key)
                .unwrap_or_else(|| Post::new(&self.device, self.format));
            std::mem::swap(&mut self.post, &mut held_post);
            self.refresh_ambient(plan.environment.as_ref())?;
            self.temporality
                .prepare(&self.device, &self.queue, plan.width, plan.height)?;
            self.temporality.begin(
                &self.queue,
                plan.pose,
                plan.vertical,
                self.palettes.base(),
                self.palettes.previous_base(),
            );
            let recorded = self.record(FrameRecord {
                clear,
                width: plan.width,
                height: plan.height,
                cascades: plan.cascades,
                view: &plan.view,
                cluster: &plan.cluster,
                eye: plan.eye,
                forward: plan.forward,
                camera: plan.camera,
                light: plan.light,
                light_transform: plan.light_transform,
                environment: plan.environment.as_ref(),
                environment_transform: plan.environment_transform,
                vertical: plan.vertical,
                point_lights: collection.lights,
                highlight: collection.highlight,
                total: collection.total,
                frame: drawn as u32,
                world,
            })?;
            let FrameShared {
                travel,
                sky,
                cluster_bytes,
                cluster_x,
                cluster_y,
                cluster_view,
            } = recorded;
            self.cluster_range_capacity = cluster_bytes;
            let depth = self.scene_depth(plan.width, plan.height);
            let probe = if at == 0 { probe.take() } else { None };
            let mut frame = ChannelFrame {
                clear,
                collection: &collection,
                cluster_bytes,
                cluster_x,
                cluster_y,
                cluster_view,
                sky,
                depth,
                pose: plan.pose,
                near: plan.camera.near,
                far: plan.camera.far,
                vertical: plan.vertical,
                texture: plan.target.clone(),
                width: plan.width,
                height: plan.height,
                primary_view: at == 0,
                single_view: plans.len() == 1,
                output_clear: plan.output_clear,
                output_viewport: plan.output_viewport,
                output_scissor: plan.output_scissor,
                blended,
                probe,
                travel,
                capture_rotation,
                capture_intensity,
                lighting: false,
                base_bytes: 0,
                argument_bytes: 0,
                workgroups: [0, 0, 0],
                resolved: None,
                bake: None,
                frame: drawn as u32,
                geometry: None,
                draw: None,
                depth_view: None,
                main_view: None,
                pool: None,
            };
            for step in 0..self.graph.len() {
                let kind = self.graph.kind(step);
                self.run(kind, &mut submission, &mut frame, timings)?;
            }
            if let Some(held) = frame.bake.take() {
                bake = Some(held);
            }
            self.temporality.finish(plan.pose);
            std::mem::swap(&mut self.post, &mut held_post);
            self.post_pool.insert(post_key, held_post);
            if let Some(mut held) = state {
                self.swap_view_state(&mut held);
                self.view_states[at] = Some(held);
            }
        }
        self.atmospheres.finish_frame();
        self.post_pool.retain(|key, _| post_keys.contains(key));
        let (cascade_grace, point_grace) = self.vsm.grace_ranges();
        self.cascade_grace_display = Some(smooth_grace_display(
            self.cascade_grace_display,
            cascade_grace,
        ));
        self.point_grace_display =
            Some(smooth_grace_display(self.point_grace_display, point_grace));
        let telemetry = self.baker.telemetry();
        let queued = Queued {
            frame: drawn,
            width: plans[0].width,
            height: plans[0].height,
            batches: if empty {
                0
            } else {
                collection.batches.len() as u32
            },
            spot_gap: spot_cone_gap(collection.spot_angles),
            spot_cone_tolerance: dome_animation::SPOT_CONE_TOLERANCE,
            reflection_generations: self.reflection_generations,
            reflection_gain: self.reflection_gain_display,
            cascade_grace: self.cascade_grace_display.unwrap().round() as u32,
            point_grace: self.point_grace_display.unwrap().round() as u32,
            ssao_step: crate::abi::SSAO_ROTATION_STEP,
            temporal_samples: crate::temporality::SAMPLE_COUNT,
            irradiance_texels: telemetry.texels,
            irradiance_windows: telemetry.windows,
            prefilter_levels: telemetry.levels,
            bake_jobs: telemetry.jobs,
        };
        self.commit(submission, timings, surface, queued, drawn)?;
        if let Some(bake) = bake {
            self.bake_capture(bake);
        }
        self.timestamps = clock;
        self.palettes.finish();
        self.scratch = scratch;
        Ok(())
    }

    pub fn material_demand(&self) -> &crate::demand::MaterialDemand {
        &self.demand
    }
}
const _: () = assert!(
    JOINT_BYTES == size_of::<JointRecord>() as u64,
    "the joint record keeps the layout its shader reads",
);
const _: () = assert!(
    LIGHT_BYTES == size_of::<LightRecord>() as u64,
    "the light record keeps the layout its shader reads",
);
const _: () = assert!(
    size_of::<LightRecord>() as u64 == LIGHT_BYTES,
    "the light layout spans its record",
);
const _: () = assert!(
    CASCADE_BYTES == size_of::<CascadeRecord>() as u64,
    "the cascade record keeps the layout its shader reads",
);
const _: () = assert!(
    size_of::<CascadeRecord>() as u64 == CASCADE_BYTES,
    "the cascade layout spans its record",
);
const _: () = assert!(
    MATERIAL_BYTES == size_of::<MaterialRecord>() as u64,
    "the material record keeps the layout its shader reads",
);
const _: () = assert!(
    size_of::<MaterialRecord>() as u64 == MATERIAL_BYTES,
    "the material layout spans its record",
);
const _: () = assert!(
    POINT_LIGHT_BYTES == size_of::<PointLightRecord>() as u64,
    "the point light record keeps the layout its shader reads",
);
const _: () = assert!(
    size_of::<PointLightRecord>() as u64 == POINT_LIGHT_BYTES,
    "the point light layout spans its record",
);
const _: () = assert!(
    POINT_LIGHT_BYTES == POINT_LIGHT_WORDS as u64 * WORD_BYTES,
    "a point light record spans the twelve words its shader indexes",
);
const _: () = assert!(
    CLUSTER_BYTES == CLUSTER_RANGE_WORDS as u64 * WORD_BYTES,
    "a light cluster keeps the first index of its lights and how many it holds",
);
const _: () = assert!(
    VIEW_BYTES == 256,
    "a frame keeps its main and culling views on a storage binding boundary",
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, DirectionalLight, PickFace, Vertex};
    use dome_ecs::WorldTransform;
    use dome_gpu::{
        Gpu, GpuFailure, GpuRequest, GpuUnavailable, Readbacks, Submission, TextureFormat,
        TextureUsages,
    };
    use std::time::{Duration, Instant};

    fn device() -> Option<Gpu> {
        match Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => Some(gpu),
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => None,
            Err(error) => panic!("{error}"),
        }
    }

    fn camera(world: &mut World, translation: Vec3) -> Entity {
        let entity = world.spawn();
        world.insert(entity, WorldTransform(Mat4::from_translation(translation)));
        world.insert(entity, Camera::new(1.0, 0.1, 100.0));
        entity
    }

    fn read_rgba(gpu: &Gpu, texture: &Texture) -> Vec<u8> {
        let device = gpu.device();
        let queue = gpu.queue();
        let mut reads = Readbacks::new(device);
        let mut readback = reads.acquire("dome view test", texture.readback_bytes());
        let mut submission = Submission::new(device, "dome view test readback");
        readback.copy_texture(&mut submission, texture);
        let committed = submission
            .submit(&queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
        reads.submit(readback);
        reads.committed(&committed);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            gpu.poll_events();
            if let Some(bytes) = reads.take().unwrap_or_else(|failure| panic!("{failure}")) {
                return texture.rgba(&bytes);
            }
            assert!(Instant::now() < deadline, "a view readback arrives");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn target(device: &Device, width: u32, height: u32) -> Texture {
        Texture::new(
            device,
            "dome view test target",
            width,
            height,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        )
    }

    fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        rgba[at..at + 4]
            .try_into()
            .expect("a pixel spans four bytes")
    }

    fn wait_pick(gpu: &Gpu, renderer: &mut Renderer, view: usize, point: Vec2) -> Pick {
        renderer
            .pick(view, point)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            gpu.poll_events();
            if let Some(result) = renderer
                .take_pick()
                .unwrap_or_else(|failure| panic!("{failure}"))
            {
                return result;
            }
            assert!(Instant::now() < deadline, "a pick answers");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn single_and_multi_view_frames_render_without_validation_faults() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        let first = camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let second = camera(&mut world, Vec3::new(0.3, 0.0, 1.5));
        let light = world.spawn();
        world.insert(light, WorldTransform(Mat4::IDENTITY));
        world.insert(
            light,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 100.0,
            },
        );
        let vertices = [
            Vertex {
                position: [-0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [1.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.0, 0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.5, 1.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        let cooked = crate::CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mesh = renderer
            .upload_mesh(&cooked)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .progress_mesh_uploads(u64::MAX)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let material =
            renderer.material(crate::MaterialDesc::new(Vec3::new(0.8, 0.2, 0.2)).unlit(true));
        let object = world.spawn();
        world.insert(object, WorldTransform(Mat4::IDENTITY));
        world.insert(
            object,
            MeshInstance {
                mesh,
                material,
                tint: Vec3::ONE,
            },
        );
        let output = target(device, 64, 32);
        renderer
            .render(
                &mut world,
                Target::Texture(&output),
                [0.25, 0.5, 0.75, 1.0],
                None,
            )
            .unwrap_or_else(|failure| panic!("{failure}"));
        let single = read_rgba(&gpu, &output);
        let center = pixel(&single, 64, 32, 16);
        let corner = pixel(&single, 64, 1, 1);
        assert!(center[0] > 0 && center[1] > 0 && center[2] > 0 && center[3] == 255);
        assert_ne!(center, corner, "the mesh covers the center of the frame");
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        let views = vec![
            RenderView::new(Target::Texture(&output))
                .camera(first)
                .rect(ViewRect::new(0, 0, 16, 32)),
            RenderView::new(Target::Texture(&output))
                .camera(second)
                .rect(ViewRect::new(16, 0, 16, 32)),
        ];
        renderer
            .render_views(&mut world, views, [0.25, 0.5, 0.75, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let split = read_rgba(&gpu, &output);
        assert_ne!(pixel(&split, 64, 8, 16), [0, 0, 0, 255]);
        assert_ne!(pixel(&split, 64, 24, 16), [0, 0, 0, 255]);
        assert_eq!(pixel(&split, 64, 48, 16), [0, 0, 0, 255]);
        assert_ne!(pixel(&split, 64, 8, 16), pixel(&split, 64, 1, 1));
        let radiance = renderer.texture(
            "dome view test radiance",
            1,
            1,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let panorama = renderer.texture(
            "dome view test panorama",
            1,
            1,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let zero = [0u8; 8];
        renderer.write_texture(&radiance, &[&zero]);
        renderer.write_texture(&panorama, &[&zero]);
        let sampler = renderer.sampler(crate::SamplerDesc {
            min_filter: crate::FilterMode::Nearest,
            mag_filter: crate::FilterMode::Nearest,
            mip_filter: crate::MipFilter::Nearest,
            address_mode_u: crate::AddressMode::ClampToEdge,
            address_mode_v: crate::AddressMode::ClampToEdge,
            compare: None,
        });
        let environment = |world: &mut World, intensity: f32| {
            let entity = world.spawn();
            world.insert(entity, WorldTransform(Mat4::IDENTITY));
            world.insert(
                entity,
                Environment::new(
                    radiance.clone(),
                    panorama.clone(),
                    sampler.clone(),
                    1,
                    [Vec3::ZERO; 9],
                )
                .lit(intensity, false),
            );
            entity
        };
        let first_environment = environment(&mut world, 1.0);
        let second_environment = environment(&mut world, 2.0);
        let views = vec![
            RenderView::new(Target::Texture(&output))
                .camera(first)
                .environment(first_environment)
                .rect(ViewRect::new(0, 0, 32, 32)),
            RenderView::new(Target::Texture(&output))
                .camera(second)
                .environment(second_environment)
                .rect(ViewRect::new(32, 0, 32, 32)),
        ];
        renderer
            .render_views(&mut world, views, [0.25, 0.5, 0.75, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let environments = read_rgba(&gpu, &output);
        assert_ne!(pixel(&environments, 64, 16, 16), [0, 0, 0, 255]);
        assert_ne!(pixel(&environments, 64, 48, 16), [0, 0, 0, 255]);
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
    }

    #[test]
    fn multi_view_frames_pick_within_each_view() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        let forward = camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let backward = world.spawn();
        world.insert(
            backward,
            WorldTransform(
                Mat4::from_translation(Vec3::new(0.0, 0.0, 1.5))
                    * Mat4::from_quat(dome_math::Quat::from_rotation_y(std::f32::consts::PI)),
            ),
        );
        world.insert(backward, Camera::new(1.0, 0.1, 100.0));
        let light = world.spawn();
        world.insert(light, WorldTransform(Mat4::IDENTITY));
        world.insert(
            light,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 100.0,
            },
        );
        let vertices = [
            Vertex {
                position: [-0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [1.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.0, 0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.5, 1.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        let cooked = crate::CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mesh = renderer
            .upload_mesh(&cooked)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .progress_mesh_uploads(u64::MAX)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let material =
            renderer.material(crate::MaterialDesc::new(Vec3::new(0.8, 0.2, 0.2)).unlit(true));
        let object = world.spawn();
        world.insert(object, WorldTransform(Mat4::IDENTITY));
        world.insert(
            object,
            MeshInstance {
                mesh,
                material,
                tint: Vec3::ONE,
            },
        );
        let output = target(device, 64, 32);
        let views = vec![
            RenderView::new(Target::Texture(&output))
                .camera(forward)
                .rect(ViewRect::new(0, 0, 32, 32)),
            RenderView::new(Target::Texture(&output))
                .camera(backward)
                .rect(ViewRect::new(32, 0, 32, 32)),
        ];
        renderer
            .render_views(&mut world, views, [0.25, 0.5, 0.75, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        let hit = match wait_pick(&gpu, &mut renderer, 0, Vec2::new(16.0, 16.0)) {
            Pick::Hit(held) => held,
            other => panic!("the front view picks the cube: {other:?}"),
        };
        assert_eq!(hit.view, 0);
        assert_eq!(hit.entity, object);
        assert_eq!(hit.material, material);
        assert_eq!(hit.face, PickFace::Front);
        assert!((hit.depth - 1.5).abs() < 0.05, "depth {}", hit.depth);
        assert!((hit.position.z).abs() < 0.05, "position {:?}", hit.position);
        assert!(
            (hit.position.x - 0.0256).abs() < 0.05,
            "position {:?}",
            hit.position
        );
        assert!(
            (hit.position.y + 0.0256).abs() < 0.05,
            "position {:?}",
            hit.position
        );
        assert!(hit.normal.z > 0.99, "normal {:?}", hit.normal);
        assert!((hit.uv.x - 0.52).abs() < 0.1, "uv {:?}", hit.uv);
        assert!((hit.uv.y - 0.48).abs() < 0.1, "uv {:?}", hit.uv);
        assert_eq!(
            wait_pick(&gpu, &mut renderer, 1, Vec2::new(48.0, 16.0)),
            Pick::Miss,
        );
        assert_eq!(
            wait_pick(&gpu, &mut renderer, 0, Vec2::new(1.0, 1.0)),
            Pick::Miss,
        );
        renderer
            .pick_tagged(7, 0, Vec2::new(16.0, 16.0))
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .pick_tagged(8, 1, Vec2::new(48.0, 16.0))
            .unwrap_or_else(|failure| panic!("{failure}"));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut answers = Vec::new();
        while answers.len() < 2 {
            gpu.poll_events();
            while let Some(answer) = renderer
                .take_tagged_pick()
                .unwrap_or_else(|failure| panic!("{failure}"))
            {
                answers.push(answer);
            }
            assert!(Instant::now() < deadline, "cached picks answer");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(answers[0].0, 7);
        assert_eq!(answers[0].1, Pick::Hit(hit));
        assert_eq!(answers[1], (8, Pick::Miss));
        gpu.device().destroy();
        gpu.poll_events();
        let failure = renderer
            .pick(0, Vec2::new(16.0, 16.0))
            .expect_err("a pick on a lost device reports failure instead of panicking");
        assert_eq!(failure.point(), SubmitPoint::Pick);
        assert!(failure.device_lost());
        assert_eq!(renderer.failure_stats().count(SubmitPoint::Pick), 1);
        assert_eq!(renderer.failure_stats().total(), 1);
        assert!(matches!(renderer.failure_state(), RenderState::Failed(_)));
    }

    #[test]
    fn pick_cache_reuses_static_frames_and_tracks_camera_scene_and_assets() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        let camera_entity = camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let light = world.spawn();
        world.insert(light, WorldTransform(Mat4::IDENTITY));
        world.insert(
            light,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 100.0,
            },
        );
        let vertices = [
            Vertex {
                position: [-0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.75, 0.5],
                uv1: [0.25, 0.5],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.75, 0.5],
                uv1: [0.25, 0.5],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.0, 0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.75, 0.5],
                uv1: [0.25, 0.5],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        let cooked = crate::CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mesh = renderer
            .upload_mesh(&cooked)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .progress_mesh_uploads(u64::MAX)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let sampler = renderer.sampler(crate::SamplerDesc {
            min_filter: crate::FilterMode::Nearest,
            mag_filter: crate::FilterMode::Nearest,
            mip_filter: crate::MipFilter::Nearest,
            address_mode_u: crate::AddressMode::Repeat,
            address_mode_v: crate::AddressMode::Repeat,
            compare: None,
        });
        let mask = renderer.texture(
            "dome pick cache mask",
            2,
            1,
            1,
            TextureFormat::Rgba8UnormSrgb,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        renderer.write_texture(&mask, &[&[255, 255, 255, 255, 255, 255, 255, 0]]);
        let normal = renderer.texture(
            "dome pick cache normal",
            1,
            1,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        renderer.write_texture(&normal, &[&[128, 128, 255, 255]]);
        let desc = crate::MaterialDesc::new(Vec3::new(0.8, 0.2, 0.2))
            .alpha_mode(crate::AlphaMode::Mask)
            .alpha_cutoff(0.5)
            .image(
                dome_material::TextureSlot::BaseColor,
                crate::MaterialImage::new(mask.clone(), sampler.clone())
                    .coordinate(crate::TextureCoordinate::Second),
            )
            .image(
                dome_material::TextureSlot::Normal,
                crate::MaterialImage::new(normal.clone(), sampler.clone()),
            );
        let material = renderer.material(desc.clone());
        let object = world.spawn();
        world.insert(object, WorldTransform(Mat4::IDENTITY));
        world.insert(
            object,
            MeshInstance {
                mesh,
                material,
                tint: Vec3::ONE,
            },
        );
        let output = target(device, 64, 32);
        let render = |renderer: &mut Renderer, world: &mut World| {
            renderer
                .render(
                    world,
                    Target::Texture(&output),
                    [0.25, 0.5, 0.75, 1.0],
                    None,
                )
                .unwrap_or_else(|failure| panic!("{failure}"));
            renderer
                .wait()
                .unwrap_or_else(|failure| panic!("{failure}"));
        };
        render(&mut renderer, &mut world);
        let hit = match wait_pick(&gpu, &mut renderer, 0, Vec2::new(32.0, 16.0)) {
            Pick::Hit(held) => held,
            other => panic!("the uv1 mask keeps the surface pickable: {other:?}"),
        };
        assert_eq!(hit.entity, object);
        assert_eq!(hit.material, material);
        assert!(hit.normal.z > 0.99, "normal {:?}", hit.normal);
        assert!((hit.uv.x - 0.75).abs() < 0.01, "uv {:?}", hit.uv);
        assert!(!renderer.pick_cache.is_empty());
        render(&mut renderer, &mut world);
        assert!(
            !renderer.pick_cache.is_empty(),
            "the static frame keeps its pick cache"
        );
        renderer
            .pick_tagged(21, 0, Vec2::new(32.0, 16.0))
            .unwrap_or_else(|failure| panic!("{failure}"));
        assert!(
            !renderer.picker.busy(),
            "a static frame answers hover and drag picks from the cache"
        );
        assert_eq!(
            renderer
                .take_tagged_pick()
                .unwrap_or_else(|failure| panic!("{failure}")),
            Some((21, Pick::Hit(hit)))
        );
        world.insert(
            object,
            WorldTransform(Mat4::from_translation(Vec3::new(0.0, 0.0, 0.2))),
        );
        assert_eq!(
            world
                .get::<WorldTransform>(object)
                .expect("the object keeps its transform")
                .0
                .translation()
                .z,
            0.2
        );
        render(&mut renderer, &mut world);
        assert!(
            renderer.pick_cache.is_empty(),
            "a moved scene invalidates cached picks"
        );
        let moved = match wait_pick(&gpu, &mut renderer, 0, Vec2::new(32.0, 16.0)) {
            Pick::Hit(held) => held,
            other => panic!("the moved surface picks at the new pose: {other:?}"),
        };
        assert!(
            (moved.position.z - 0.2).abs() < 0.05,
            "position {:?}",
            moved.position
        );
        world.insert(
            camera_entity,
            WorldTransform(Mat4::from_translation(Vec3::new(0.0, 0.0, 2.0))),
        );
        render(&mut renderer, &mut world);
        assert!(
            renderer.pick_cache.is_empty(),
            "a moved camera invalidates cached picks"
        );
        let _ = wait_pick(&gpu, &mut renderer, 0, Vec2::new(32.0, 16.0));
        renderer.update_material(material, desc);
        assert!(
            renderer.pick_cache.is_empty(),
            "a material update invalidates cached picks"
        );
    }

    #[test]
    fn overlapping_primitives_pick_the_nearest_hit_with_depth_face_and_material() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        let first = camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let second = camera(&mut world, Vec3::new(2.0, 0.0, 1.5));
        let light = world.spawn();
        world.insert(light, WorldTransform(Mat4::IDENTITY));
        world.insert(
            light,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 100.0,
            },
        );
        let vertices = [
            Vertex {
                position: [-0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [1.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.0, 0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.5, 1.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        let cooked = crate::CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mesh = renderer
            .upload_mesh(&cooked)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .progress_mesh_uploads(u64::MAX)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let far_material =
            renderer.material(crate::MaterialDesc::new(Vec3::new(0.2, 0.8, 0.2)).unlit(true));
        let near_material =
            renderer.material(crate::MaterialDesc::new(Vec3::new(0.8, 0.2, 0.2)).unlit(true));
        let far = world.spawn();
        world.insert(far, WorldTransform(Mat4::IDENTITY));
        world.insert(
            far,
            MeshInstance {
                mesh,
                material: far_material,
                tint: Vec3::ONE,
            },
        );
        let near = world.spawn();
        world.insert(
            near,
            WorldTransform(Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5))),
        );
        world.insert(
            near,
            MeshInstance {
                mesh,
                material: near_material,
                tint: Vec3::ONE,
            },
        );
        let back_facing = world.spawn();
        world.insert(
            back_facing,
            WorldTransform(
                Mat4::from_translation(Vec3::new(2.0, 0.0, 0.3))
                    * Mat4::from_quat(dome_math::Quat::from_rotation_y(std::f32::consts::PI)),
            ),
        );
        let back_material = renderer.material(
            crate::MaterialDesc::new(Vec3::new(0.2, 0.2, 0.8))
                .unlit(true)
                .double_sided(true),
        );
        world.insert(
            back_facing,
            MeshInstance {
                mesh,
                material: back_material,
                tint: Vec3::ONE,
            },
        );
        let output = target(device, 64, 32);
        let views = vec![
            RenderView::new(Target::Texture(&output))
                .camera(first)
                .rect(ViewRect::new(0, 0, 32, 32)),
            RenderView::new(Target::Texture(&output))
                .camera(second)
                .rect(ViewRect::new(32, 0, 32, 32)),
        ];
        renderer
            .render_views(&mut world, views, [0.25, 0.5, 0.75, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        let hit = match wait_pick(&gpu, &mut renderer, 0, Vec2::new(16.0, 16.0)) {
            Pick::Hit(held) => held,
            other => panic!("the overlapping view picks the nearest primitive: {other:?}"),
        };
        assert_eq!(hit.view, 0);
        assert_eq!(hit.entity, near);
        assert_eq!(hit.material, near_material);
        assert_eq!(hit.face, PickFace::Front);
        assert!((hit.depth - 1.0).abs() < 0.05, "depth {}", hit.depth);
        let back = match wait_pick(&gpu, &mut renderer, 1, Vec2::new(48.0, 16.0)) {
            Pick::Hit(held) => held,
            other => panic!("the double sided view picks the back face: {other:?}"),
        };
        assert_eq!(back.view, 1);
        assert_eq!(back.entity, back_facing);
        assert_eq!(back.material, back_material);
        assert_eq!(back.face, PickFace::Back);
        assert!((back.depth - 1.2).abs() < 0.05, "depth {}", back.depth);
        assert!(
            (back.position.x - 2.0256).abs() < 0.05,
            "position {:?}",
            back.position
        );
        assert!(
            (back.position.z - 0.3).abs() < 0.05,
            "position {:?}",
            back.position
        );
        assert!(back.normal.z > 0.99, "facing normal {:?}", back.normal);
        assert!((back.uv.x - 0.52).abs() < 0.1, "uv {:?}", back.uv);
        assert!((back.uv.y - 0.52).abs() < 0.1, "uv {:?}", back.uv);
    }

    #[test]
    fn multi_view_reuses_post_targets_and_shares_shadow_cascades() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        let camera = camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let light = world.spawn();
        world.insert(light, WorldTransform(Mat4::IDENTITY));
        world.insert(
            light,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 100.0,
            },
        );
        let vertices = [
            Vertex {
                position: [-0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [1.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.0, 0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.5, 1.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        let cooked = crate::CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mesh = renderer
            .upload_mesh(&cooked)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .progress_mesh_uploads(u64::MAX)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let material =
            renderer.material(crate::MaterialDesc::new(Vec3::new(0.8, 0.2, 0.2)).unlit(true));
        let object = world.spawn();
        world.insert(object, WorldTransform(Mat4::IDENTITY));
        world.insert(
            object,
            MeshInstance {
                mesh,
                material,
                tint: Vec3::ONE,
            },
        );
        let output = target(device, 64, 64);
        let rect = ViewRect::new(0, 0, 32, 64);
        renderer.shadow_stale = true;
        renderer
            .render_views(
                &mut world,
                vec![
                    RenderView::new(Target::Texture(&output))
                        .camera(camera)
                        .rect(rect),
                ],
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        let single_tasks = renderer.vsm.tasks().len();
        assert!(single_tasks > 0, "the scene casts shadowed pages");
        assert_eq!(renderer.post_pool.len(), 1);
        assert_eq!(renderer.view_states.len(), 1);
        assert!(renderer.view_states.iter().all(Option::is_none));
        assert_eq!(
            renderer.view_pool.values().map(Vec::len).sum::<usize>(),
            0,
            "a single view allocates no extra view state"
        );
        let split = || {
            vec![
                RenderView::new(Target::Texture(&output))
                    .camera(camera)
                    .rect(ViewRect::new(0, 0, 32, 64)),
                RenderView::new(Target::Texture(&output))
                    .camera(camera)
                    .rect(ViewRect::new(32, 0, 32, 64)),
            ]
        };
        renderer.shadow_stale = true;
        renderer
            .render_views(&mut world, split(), [0.0, 0.0, 0.0, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(
            renderer.vsm.tasks().len(),
            single_tasks,
            "identical view cascades share their shadow tasks"
        );
        assert_eq!(
            renderer.post_pool.len(),
            1,
            "both views reuse one post target chain for their resolution"
        );
        assert!(renderer.view_states[1].is_some());
        renderer.shadow_stale = true;
        renderer
            .render_views(
                &mut world,
                vec![
                    RenderView::new(Target::Texture(&output))
                        .camera(camera)
                        .rect(rect),
                ],
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        assert!(renderer.view_states.iter().all(Option::is_none));
        assert_eq!(
            renderer.view_pool.get(&(32, 64)).map_or(0, Vec::len),
            1,
            "the retired view state waits in the resolution pool"
        );
        renderer.shadow_stale = true;
        renderer
            .render_views(&mut world, split(), [0.0, 0.0, 0.0, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(
            renderer.view_pool.get(&(32, 64)).map_or(0, Vec::len),
            0,
            "the split view reuses the pooled view state"
        );
        assert_eq!(renderer.vsm.tasks().len(), single_tasks);
        assert_eq!(renderer.post_pool.len(), 1);
    }

    #[test]
    fn stereo_views_share_cascade_pages_and_view_independent_tables() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        let camera = camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let light = world.spawn();
        world.insert(light, WorldTransform(Mat4::IDENTITY));
        world.insert(
            light,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 100.0,
            },
        );
        let vertices = [
            Vertex {
                position: [-0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [1.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.0, 0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.5, 1.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        let cooked = crate::CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mesh = renderer
            .upload_mesh(&cooked)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .progress_mesh_uploads(u64::MAX)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let material =
            renderer.material(crate::MaterialDesc::new(Vec3::new(0.8, 0.2, 0.2)).unlit(true));
        let object = world.spawn();
        world.insert(object, WorldTransform(Mat4::IDENTITY));
        world.insert(
            object,
            MeshInstance {
                mesh,
                material,
                tint: Vec3::ONE,
            },
        );
        let radiance = renderer.texture(
            "dome stereo shade radiance",
            1,
            1,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let panorama = renderer.texture(
            "dome stereo shade panorama",
            1,
            1,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let zero = [0u8; 8];
        renderer.write_texture(&radiance, &[&zero]);
        renderer.write_texture(&panorama, &[&zero]);
        let sampler = renderer.sampler(crate::SamplerDesc {
            min_filter: crate::FilterMode::Nearest,
            mag_filter: crate::FilterMode::Nearest,
            mip_filter: crate::MipFilter::Nearest,
            address_mode_u: crate::AddressMode::ClampToEdge,
            address_mode_v: crate::AddressMode::ClampToEdge,
            compare: None,
        });
        let environment = world.spawn();
        world.insert(environment, WorldTransform(Mat4::IDENTITY));
        world.insert(
            environment,
            Environment::new(radiance, panorama, sampler, 1, [Vec3::ZERO; 9])
                .air(crate::environment::Atmosphere::default()),
        );
        let output = target(device, 64, 64);
        renderer.shadow_stale = true;
        renderer
            .render_views(
                &mut world,
                vec![
                    RenderView::new(Target::Texture(&output))
                        .camera(camera)
                        .environment(environment)
                        .rect(ViewRect::new(0, 0, 32, 64)),
                ],
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        let single_tasks = renderer.vsm.tasks().len();
        let single_slots = renderer.vsm.active_slots();
        assert!(single_tasks > 0, "the scene casts shadowed pages");
        let separation = 0.032;
        let stereo = || {
            vec![
                RenderView::new(Target::Texture(&output))
                    .camera(camera)
                    .environment(environment)
                    .offset(Vec3::new(-separation, 0.0, 0.0))
                    .rect(ViewRect::new(0, 0, 32, 64)),
                RenderView::new(Target::Texture(&output))
                    .camera(camera)
                    .environment(environment)
                    .offset(Vec3::new(separation, 0.0, 0.0))
                    .rect(ViewRect::new(32, 0, 32, 64)),
            ]
        };
        renderer.shadow_stale = true;
        renderer
            .render_views(&mut world, stereo(), [0.0, 0.0, 0.0, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(
            renderer.vsm.active_slots(),
            single_slots,
            "both stereo eyes share the cascade page slots of one view"
        );
        assert!(
            renderer.vsm.tasks().len() <= single_tasks,
            "binocular shadows stay inside the single-view page budget: {} against {single_tasks}",
            renderer.vsm.tasks().len(),
        );
        assert_eq!(renderer.post_pool.len(), 1);
        let first = &renderer.shading;
        let second = renderer
            .view_states
            .get(1)
            .and_then(Option::as_ref)
            .expect("the second view keeps its pooled state");
        assert_eq!(
            first.brdf().range().identity,
            second.shading.brdf().range().identity,
            "views share the view-independent BRDF table"
        );
        assert_eq!(
            first.luts.transmittance.range().identity,
            second.shading.luts.transmittance.range().identity,
            "views with one atmosphere share its transmittance table"
        );
        assert_eq!(
            first.luts.scattering.range().identity,
            second.shading.luts.scattering.range().identity,
            "views with one atmosphere share its scattering table"
        );
    }

    #[test]
    fn atmosphere_cache_evicts_entries_unreferenced_by_the_current_views() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        let camera = camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let light = world.spawn();
        world.insert(light, WorldTransform(Mat4::IDENTITY));
        world.insert(
            light,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 100.0,
            },
        );
        let vertices = [
            Vertex {
                position: [-0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.6, -0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [1.0, 0.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
            Vertex {
                position: [0.0, 0.6, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [0.5, 1.0],
                uv1: [0.0, 0.0],
                color: [1.0; 4],
                tangent: [1.0, 0.0, 0.0, 1.0],
            },
        ];
        let cooked = crate::CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mesh = renderer
            .upload_mesh(&cooked)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .progress_mesh_uploads(u64::MAX)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let material =
            renderer.material(crate::MaterialDesc::new(Vec3::new(0.8, 0.2, 0.2)).unlit(true));
        let object = world.spawn();
        world.insert(object, WorldTransform(Mat4::IDENTITY));
        world.insert(
            object,
            MeshInstance {
                mesh,
                material,
                tint: Vec3::ONE,
            },
        );
        let radiance = renderer.texture(
            "dome atmosphere cache radiance",
            1,
            1,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let panorama = renderer.texture(
            "dome atmosphere cache panorama",
            1,
            1,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let zero = [0u8; 8];
        renderer.write_texture(&radiance, &[&zero]);
        renderer.write_texture(&panorama, &[&zero]);
        let sampler = renderer.sampler(crate::SamplerDesc {
            min_filter: crate::FilterMode::Nearest,
            mag_filter: crate::FilterMode::Nearest,
            mip_filter: crate::MipFilter::Nearest,
            address_mode_u: crate::AddressMode::ClampToEdge,
            address_mode_v: crate::AddressMode::ClampToEdge,
            compare: None,
        });
        let environment = |world: &mut World, elevation: f32| {
            let entity = world.spawn();
            world.insert(entity, WorldTransform(Mat4::IDENTITY));
            world.insert(
                entity,
                Environment::new(
                    radiance.clone(),
                    panorama.clone(),
                    sampler.clone(),
                    1,
                    [Vec3::ZERO; 9],
                )
                .air(crate::environment::Atmosphere {
                    sun_elevation: elevation,
                    ..crate::environment::Atmosphere::default()
                }),
            );
            entity
        };
        let first = environment(&mut world, 10.0);
        let second = environment(&mut world, 40.0);
        let output = target(device, 64, 32);
        let two = || {
            vec![
                RenderView::new(Target::Texture(&output))
                    .camera(camera)
                    .environment(first)
                    .rect(ViewRect::new(0, 0, 32, 32)),
                RenderView::new(Target::Texture(&output))
                    .camera(camera)
                    .environment(second)
                    .rect(ViewRect::new(32, 0, 32, 32)),
            ]
        };
        renderer
            .render_views(&mut world, two(), [0.0, 0.0, 0.0, 1.0], None)
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        let one = (256u64 * 64 + 32 * 32) * 8;
        assert_eq!(renderer.atmosphere_cache_entries(), 2);
        assert_eq!(renderer.atmosphere_cache_bytes(), one * 2);
        let first_luts = renderer.shading.luts.transmittance.range().identity;
        let second_luts = renderer
            .view_states
            .get(1)
            .and_then(Option::as_ref)
            .expect("the second view keeps its state")
            .shading
            .luts
            .transmittance
            .range()
            .identity;
        assert_ne!(first_luts, second_luts);
        renderer
            .render_views(
                &mut world,
                vec![
                    RenderView::new(Target::Texture(&output))
                        .camera(camera)
                        .environment(second)
                        .rect(ViewRect::new(0, 0, 32, 32)),
                ],
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(renderer.atmosphere_cache_entries(), 1);
        assert_eq!(renderer.atmosphere_cache_bytes(), one);
        let kept = renderer.shading.luts.transmittance.range().identity;
        assert_eq!(kept, second_luts);
        let released = renderer
            .view_pool
            .get(&(32, 32))
            .and_then(|pool| pool.first())
            .expect("the retired second view waits in its resolution pool");
        assert_eq!(
            released.shading.luts.transmittance.range().identity,
            renderer
                .atmospheres
                .empty_luts()
                .transmittance
                .range()
                .identity,
            "a released view state drops the atmosphere tables it held",
        );
        renderer
            .render_views(
                &mut world,
                vec![
                    RenderView::new(Target::Texture(&output))
                        .camera(camera)
                        .environment(first)
                        .rect(ViewRect::new(0, 0, 32, 32)),
                ],
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .unwrap_or_else(|failure| panic!("{failure}"));
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(renderer.atmosphere_cache_entries(), 1);
        let rebuilt = renderer.shading.luts.transmittance.range().identity;
        assert_ne!(rebuilt, second_luts);
        assert_ne!(
            rebuilt,
            renderer
                .atmospheres
                .empty_luts()
                .transmittance
                .range()
                .identity
        );
        assert_eq!(renderer.atmosphere_cache_bytes(), one);
    }

    #[test]
    fn environment_bake_reports_device_loss_instead_of_panicking() {
        let Some(gpu) = device() else {
            return;
        };
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let panorama = renderer.texture(
            "dome bake loss test panorama",
            4,
            4,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        renderer.write_texture(&panorama, &[&[0u8; 4 * 4 * 8]]);
        let sampler = renderer.sampler(crate::SamplerDesc {
            min_filter: crate::FilterMode::Linear,
            mag_filter: crate::FilterMode::Linear,
            mip_filter: crate::MipFilter::Linear,
            address_mode_u: crate::AddressMode::ClampToEdge,
            address_mode_v: crate::AddressMode::ClampToEdge,
            compare: None,
        });
        let mut request = renderer.bake(&panorama, &sampler);
        gpu.device().destroy();
        gpu.poll_events();
        let mut failure = None;
        for _ in 0..16 {
            match renderer.take_baked(&mut request) {
                Ok(None) => {}
                Ok(Some(_)) => panic!("a destroyed device completes no environment bake"),
                Err(held) => {
                    failure = Some(held);
                    break;
                }
            }
        }
        let failure = failure.expect("the lost device fails the bake request");
        assert!(!failure.message().is_empty());
        assert!(request.failed().is_some());
        let stats = renderer.bake_stats();
        assert_eq!(stats.started, 1);
        assert_eq!(stats.failed, 1);
        assert_eq!(stats.completed, 0);
    }

    #[test]
    fn device_loss_reports_render_failure_instead_of_panicking() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let output = target(device, 16, 16);
        gpu.device().destroy();
        gpu.poll_events();
        let failure = renderer
            .render(
                &mut world,
                Target::Texture(&output),
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .expect_err("a frame on a lost device reports failure instead of panicking");
        assert_eq!(failure.point(), SubmitPoint::Frame);
        assert!(failure.device_lost());
        assert_eq!(renderer.failure_stats().count(SubmitPoint::Frame), 1);
        assert_eq!(renderer.failure_stats().total(), 1);
        assert!(matches!(renderer.failure_state(), RenderState::Failed(_)));
        let again = renderer
            .render(
                &mut world,
                Target::Texture(&output),
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .expect_err("a failed renderer keeps its explicit failure state");
        assert_eq!(again.point(), SubmitPoint::Frame);
        assert_eq!(renderer.failure_stats().total(), 1);
    }

    #[test]
    fn validation_failure_injection_returns_explicit_failures_and_counts_them() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let texture = renderer.texture(
            "dome injected mip texture",
            4,
            4,
            2,
            TextureFormat::Rgba8Unorm,
            TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_DST,
        );
        device.inject_validation_failure("injected mip validation");
        let failure = renderer
            .generate_mips(&texture)
            .expect_err("mip generation reports the injected validation failure");
        assert_eq!(failure.point(), SubmitPoint::Mip);
        assert!(!failure.device_lost());
        assert!(matches!(
            failure.failure(),
            GpuFailure::Fault(message) if message.contains("injected mip validation")
        ));
        assert_eq!(renderer.failure_stats().total(), 1);
        assert_eq!(renderer.failure_stats().count(SubmitPoint::Mip), 1);
        assert_eq!(
            renderer.failure_stats().last_point(),
            Some(SubmitPoint::Mip)
        );
        assert!(
            renderer
                .failure_stats()
                .last_message()
                .is_some_and(|message| message.contains("injected mip validation"))
        );
        assert!(matches!(renderer.failure_state(), RenderState::Failed(_)));
    }

    #[test]
    fn frame_validation_failure_injection_marks_the_renderer_failed() {
        let Some(gpu) = device() else {
            return;
        };
        let device = gpu.device();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let mut world = World::new();
        camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let output = target(device, 16, 16);
        device.inject_validation_failure("injected frame validation");
        let failure = renderer
            .render(
                &mut world,
                Target::Texture(&output),
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .expect_err("a frame reports the injected validation failure");
        assert_eq!(failure.point(), SubmitPoint::Frame);
        assert!(!failure.device_lost());
        assert!(matches!(
            failure.failure(),
            GpuFailure::Fault(message) if message.contains("injected frame validation")
        ));
        assert_eq!(renderer.failure_stats().total(), 1);
        assert_eq!(renderer.failure_stats().count(SubmitPoint::Frame), 1);
        assert!(matches!(renderer.failure_state(), RenderState::Failed(_)));
    }

    #[test]
    fn first_frame_creates_only_needed_pipelines_while_unused_ones_prewarm() {
        let root = std::env::temp_dir().join(format!(
            "dome-render-pipeline-prewarm-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let request = GpuRequest {
            pipeline_cache: Some(root.clone()),
            ..Default::default()
        };
        let gpu = match Gpu::open(&request) {
            Ok(gpu) => gpu,
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => {
                let _ = std::fs::remove_dir_all(&root);
                return;
            }
            Err(error) => panic!("{error}"),
        };
        let device = gpu.device();
        device.pause_pipeline_prewarm();
        let mut renderer = Renderer::new(&gpu, TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|failure| panic!("{failure}"));
        let idle = device.pipeline_cache_stats();
        assert!(idle.registered > 0, "{idle:?}");
        assert_eq!(idle.created, 0, "renderer setup compiles no pipeline");
        assert_eq!(idle.prewarmed, 0, "paused warmup stays idle");
        let mut world = World::new();
        camera(&mut world, Vec3::new(0.0, 0.0, 1.5));
        let output = target(device, 64, 32);
        renderer
            .render(
                &mut world,
                Target::Texture(&output),
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .unwrap_or_else(|failure| panic!("{failure}"));
        let first = device.pipeline_cache_stats();
        assert!(
            first.created > 0,
            "the first frame creates its pipelines on demand"
        );
        assert_eq!(first.prewarmed, 0, "paused warmup creates nothing");
        assert!(
            first.created < first.registered,
            "the first frame skips pipelines the scene does not use: {first:?}"
        );
        if device.pipeline_cache_enabled() {
            assert!(first.writes > 0, "on-demand pipelines persist to disk");
        }
        renderer
            .wait()
            .unwrap_or_else(|failure| panic!("{failure}"));
        device.resume_pipeline_prewarm();
        device.wait_pipeline_prewarm();
        let warmed = device.pipeline_cache_stats();
        assert_eq!(warmed.created, first.created);
        assert!(
            warmed.prewarmed > 0,
            "the background warms unused pipelines"
        );
        assert_eq!(
            warmed.created + warmed.prewarmed,
            warmed.registered,
            "every registered pipeline resolves exactly once: {warmed:?}"
        );
        if device.pipeline_cache_enabled() {
            let bytes = std::fs::read_dir(&root)
                .expect("the pipeline cache directory opens")
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|held| held == "pipeline")
                })
                .map(|entry| {
                    entry
                        .metadata()
                        .expect("a cache entry holds metadata")
                        .len()
                })
                .sum::<u64>();
            assert!(bytes > 0, "warmed pipelines persist to disk");
            assert!(bytes <= request.pipeline_cache_limit);
        }
        drop(renderer);
        drop(gpu);
        let _ = std::fs::remove_dir_all(&root);
    }
}

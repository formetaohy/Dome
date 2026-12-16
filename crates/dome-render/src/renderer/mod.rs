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
mod vsm;

mod record;

use channel::ChannelFrame;
use graph::Graph;
use groups::Groups;
use present::{InFlight, MAX_IN_FLIGHT_FRAMES, Queued, spot_cone_gap};
use record::{FrameRecord, FrameShared};
use scene::Collection;
use scratch::Scratch;
use vsm::{
    BLUR_BOUND_STRIDE, BlurBounds, POINT_SHADOW_NONE, ProbePrepare, ShadowPrepare, VirtualShadows,
    point_base, point_generation, probe_base, probe_generation, smooth_grace_display,
};

use crate::abi::Fvec4;
use crate::abi::{
    ARGUMENT_WORDS, BatchRecord, CLUSTER_ADDS_LIGHTS, CLUSTER_ARENA_WORDS, CLUSTER_DROPPED_LIGHTS,
    CLUSTER_RANGE_WORDS, CLUSTER_TILES, CascadeRecord, DebugLineRecord, InstanceRecord,
    JointRecord, LIGHT_SLICES, LIGHT_TILE, LightRecord, MaterialRecord, NO_HIGHLIGHT,
    POINT_LIGHT_WORDS, PointLightRecord, SHADOW_CASCADES, SkinVertexRecord, SkyRecord, ViewRecord,
    WORKGROUP,
};
use crate::camera::Sight;
use crate::capture::{Capture, CaptureFrame, CaptureProbe, Captures, Probe};
use crate::damage::Damage;
use crate::environment::{
    Atmosphere, AtmosphereBaker, AtmospherePanorama, BakeRequest, Baked, Baker, Environment,
};
use crate::frame::{
    Batch, Placement, Run, Screen, ambient_of, camera_of, direction_record, light_of, record_of,
    record_of_cascade, record_of_depth_view, record_of_main_view, vector,
};
use crate::growing::Growing;
use crate::hzb::{CullTarget, Hzb, HzbPipelines};
use crate::instance::{MaterialBinding, MeshInstance};
use crate::instances::Instances;
use crate::light::{PointLight, SpotLight};
use crate::line::Lines;
use crate::material::{AlphaMode, Material, MaterialDesc, MaterialLibrary};
use crate::mesh::{GeometryError, Mesh, MeshLibrary};
use crate::palette::Palettes;
use crate::pick::{Pick, PickFrame, PickResources, Picker};
use crate::point_slot::PointSlot;
use crate::post::Post;
use crate::probe::Probes;
use crate::program;
use crate::shading::Shading;
use crate::shadow::{self, Cascade, CascadeKey, Travel};
use crate::skin::{Skin, SkinAnchor};
use crate::span;
use crate::statistics::Statistics;
use crate::stats::{Footprint, FrameStats, LightWorkload, Memory, Workload};
use crate::temporality::{Frame, Pose, Temporality};
use crate::transparency::Transparency;
use crate::upload::Upload;
use crate::view::View;
use dome_ecs::{
    AttenuationColorOverride, AttenuationDistanceOverride, BaseColorOverride, ClearcoatOverride,
    ClearcoatRoughnessOverride, ColorOverride, DispersionOverride, EffectiveHidden,
    EmissiveOverride, EmissiveStrengthOverride, Entity, IntensityOverride, IorOverride,
    IridescenceIorOverride, IridescenceOverride, IridescenceThicknessMaximumOverride,
    IridescenceThicknessMinimumOverride, MetallicOverride, MorphWeights, PreviousTransform,
    RangeOverride, RoughnessOverride, SheenColorOverride, SheenRoughnessOverride,
    SpecularColorOverride, SpecularOverride, SpotInnerOverride, SpotOuterOverride,
    ThicknessOverride, TransmissionOverride, World, WorldTransform,
};
use dome_gpu::{
    AddressMode, BindGroup, BufferUsages, ColorTarget, CompareFunction, ComputePipeline, Culling,
    DepthOps, Device, Draw, FilterMode, Gpu, GpuBuffer, GpuUnavailable, GraphicsPipeline,
    MipFilter, Pass, PipelineState, Queue, Readback, Sampler, SamplerDesc, Submission,
    SubmissionIndex, SurfaceFrame, Texture, TextureFormat, TextureUsages, Timestamps, Viewport,
};
use dome_math::{Mat4, Vec2, Vec3};
use std::collections::VecDeque;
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

enum Retired {
    Mesh(Mesh),
    Material(Material),
}

pub struct Renderer {
    device: Device,
    queue: Queue,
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
    baker: Baker,
    atmospheres: AtmosphereBaker,
    captures: Captures,
    ambient: Option<crate::shading::ShadingIdentity>,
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
    line_records: Growing,
    line_staging: Vec<DebugLineRecord>,
    line_group: Option<BindGroup>,
    line_vertices: u32,
    picker: Picker,
    pick_frame: Option<PickFrame>,
    pick_result: Option<Pick>,
    pick_queued: Option<Vec2>,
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
}

impl Renderer {
    pub fn render(
        &mut self,
        world: &mut World,
        target: Target<'_>,
        clear: [f32; 4],
        highlight: Option<Entity>,
    ) {
        let (texture, surface) = match target {
            Target::Texture(texture) => (texture.clone(), None),
            Target::Surface(frame) => (frame.texture().clone(), Some(*frame)),
        };
        self.release_retired();
        self.progress_mesh_uploads(MESH_UPLOAD_BYTES);
        self.settle_memory();
        let materials_changed = self.flush_materials();
        self.settle_captures(world);
        let drawn = self.frame.wrapping_add(1);
        let clock = self.timestamps.take();
        let timings = if self.profiling { clock.as_ref() } else { None };
        if let Some(held) = timings {
            held.begin();
        }
        let phase = self.interpolation;
        let (camera, transform) = camera_of(world, phase);
        let (light, light_transform) = light_of(world, phase);
        let eye = transform.translation();
        let forward = transform.rotation().rotate_vec3(-Vec3::Z).normalize();
        let mut scratch = std::mem::take(&mut self.scratch);
        let collection = self.collect(
            world,
            highlight,
            phase,
            eye,
            materials_changed,
            &mut scratch,
        );
        self.absorb_damage(world, &collection);
        let template = ambient_of(world, phase)
            .global
            .map(|(held, _)| held.clone());
        if self.probes.prepare(&self.queue, world, eye, template) {
            self.ambient = None;
        }
        let ambient = ambient_of(world, phase);
        let (environment, environment_transform) = match ambient.global {
            Some((environment, transform)) => (Some(environment), transform),
            None => (None, Mat4::IDENTITY),
        };
        let (capture_rotation, capture_intensity) = match ambient.global {
            Some((held, transform)) => (
                Mat4::from_quat(transform.rotation().inverse()),
                held.intensity,
            ),
            None => (Mat4::IDENTITY, 0.0),
        };
        self.refresh_ambient(environment);
        let width = texture.width();
        let height = texture.height();
        let vertical = crate::frame::vertical();
        self.temporality
            .prepare(&self.device, &self.queue, width, height);
        let jitter = self.temporality.jitter(drawn as u32);
        let aspect = width as f32 / height as f32;
        let view = camera.view_jittered(transform, aspect, jitter, width, height);
        let cluster_view = camera.view(transform, aspect);
        let pose = Pose {
            clip: view.clip,
            eye,
            forward,
            frame: drawn as u32,
        };
        self.temporality.begin(
            &self.queue,
            pose,
            vertical,
            self.palettes.base(),
            self.palettes.previous_base(),
        );
        let probe = if self.captures_ready() {
            self.stale_probe(world)
        } else {
            None
        };
        let recorded = self.record(FrameRecord {
            texture: &texture,
            clear,
            view: &view,
            cluster: &cluster_view,
            eye,
            forward,
            camera,
            transform,
            light,
            light_transform,
            environment,
            environment_transform,
            vertical,
            aspect,
            point_lights: collection.lights,
            highlight: collection.highlight,
            total: collection.total,
            frame: drawn as u32,
            world,
        });
        let FrameShared {
            travel,
            sky,
            cluster_bytes,
            cluster_x,
            cluster_y,
            cluster_view,
            cascades,
        } = recorded;
        self.cluster_range_capacity = cluster_bytes;
        let depth = self.scene_depth(width, height);
        let mut submission = Submission::new(&self.device, "dome frame");
        if collection.total == 0 {
            self.picker.stage(&[], &[]);
        } else {
            self.picker.stage(collection.batches, collection.entities);
        }
        self.pick_frame = Some(PickFrame {
            clip: view.clip,
            palette_base: self.palettes.base(),
            width: texture.width(),
            height: texture.height(),
            frame: drawn as u32,
        });
        let blended = collection.depth_batches < collection.batches.len() as u32;
        let empty = collection.total == 0;
        let mut frame = ChannelFrame {
            clear,
            collection: &collection,
            cluster_bytes,
            cluster_x,
            cluster_y,
            cluster_view,
            sky,
            depth,
            cascades,
            pose,
            near: camera.near,
            far: camera.far,
            vertical,
            texture,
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
        self.graph.build(empty, blended);
        self.graph.compile();
        for at in 0..self.graph.len() {
            let kind = self.graph.kind(at);
            self.run(kind, &mut submission, &mut frame, timings);
        }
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
            width,
            height,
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
        self.commit(submission, timings, surface, queued, drawn);
        if let Some(bake) = frame.bake {
            self.bake_capture(bake);
        }
        self.timestamps = clock;
        self.palettes.finish();
        self.temporality.finish(pose);
        self.scratch = scratch;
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

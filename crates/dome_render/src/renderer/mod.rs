mod assets;
mod bounds;
mod capture;
mod channel;
mod groups;
mod pass;
mod present;
mod query;
mod scene;
mod scratch;
mod setup;

mod record;

use channel::ChannelFrame;
use groups::Groups;
use present::Queued;
use record::{FrameRecord, FrameShared};
use scene::Collection;
use scratch::Scratch;

use crate::abi::Fvec4;
use crate::abi::{
    ARGUMENT_WORDS, BatchRecord, CLUSTER_ADDS_LIGHTS, CLUSTER_ARENA_WORDS, CLUSTER_DROPPED_LIGHTS,
    CLUSTER_RANGE_WORDS, CLUSTER_TILES, CascadeRecord, DebugLineRecord, InstanceRecord,
    JointRecord, LIGHT_SLICES, LIGHT_TILE, LightRecord, MaterialRecord, NO_HIGHLIGHT,
    POINT_LIGHT_WORDS, PointLightRecord, RENDER_SCALE, SHADOW_CASCADES, SkinVertexRecord,
    SkyRecord, ViewRecord, WORKGROUP,
};
use crate::camera::Sight;
use crate::capture::{Capture, CaptureFrame, CaptureProbe, Captures, Probe};
use crate::damage::Damage;
use crate::environment::{
    Atmosphere, AtmosphereBaker, AtmospherePanorama, BakeRequest, Baked, Baker, Environment,
};
use crate::frame::{
    Batch, Placement, Screen, ambient_of, camera_of, direction_record, light_of, record_of,
    record_of_cascade, record_of_depth_view, record_of_main_view, record_of_view, vector,
};
use crate::growing::Growing;
use crate::hidden::Hidden;
use crate::hzb::{CullTarget, Hzb, HzbPipelines};
use crate::instance::MeshInstance;
use crate::instances::Instances;
use crate::light::PointLight;
use crate::line::Lines;
use crate::material::{AlphaMode, Material, MaterialDesc, MaterialLibrary};
use crate::mesh::{GeometryError, Mesh, MeshLibrary};
use crate::palette::Palettes;
use crate::pick::{Pick, PickFrame, PickResources, Picker};
use crate::point_shadow::{PointShadowFrame, PointShadows};
use crate::point_slot::PointSlot;
use crate::post::Post;
use crate::probe::Probes;
use crate::program;
use crate::shading::Shading;
use crate::shadow::{self, Cascade, CascadeKey, ShadowAtlas, Travel};
use crate::shadow_hzb::CascadeHzb;
use crate::shadow_view::{Due, PHASES, Phase, ShadowPlan, ShadowViews};
use crate::skin::Skin;
use crate::span;
use crate::statistics::Statistics;
use crate::stats::{Footprint, FrameStats, LightWorkload, Memory, Workload};
use crate::temporality::{Frame, Pose, Temporality};
use crate::transparency::Transparency;
use crate::view::View;
use dome_ecs::{Entity, World};
use dome_gpu::{
    AddressMode, BindGroup, Binding, BufferUsages, ColorTarget, CompareFunction, ComputePipeline,
    Culling, DepthOps, Device, Draw, FilterMode, Gpu, GpuBuffer, GraphicsPipeline, MipFilter, Pass,
    PipelineState, Queue, Sampler, SamplerDesc, Submission, SubmissionIndex, SurfaceFrame, Texture,
    TextureFormat, TextureUsages, Timestamps, Viewport,
};
use dome_math::{Mat4, Transform, Vec2, Vec3};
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
    probe_count: u32,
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
    cube_cull: ComputePipeline,
    shadow_occluder: ComputePipeline,
    shadow_remainder: ComputePipeline,
    cluster_count: ComputePipeline,
    cluster_scan: ComputePipeline,
    cluster_scatter: ComputePipeline,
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
    capture_sky: GraphicsPipeline,
    capture_clear: GraphicsPipeline,
    sky_record: GpuBuffer,
    sky_shade: BindGroup,
    line_pipeline: GraphicsPipeline,
    post: Post,
    shadow: GraphicsPipeline,
    shadow_two_sided: GraphicsPipeline,
    shadow_clear: GraphicsPipeline,
    cascade_shadows: ShadowViews<CascadeKey>,
    cascade_hzb: Option<CascadeHzb>,
    shadow_plan: ShadowPlan,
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
    shadow_map: Texture,
    shadow_atlas: ShadowAtlas,
    views: GpuBuffer,
    shadow_views: GpuBuffer,
    light: GpuBuffer,
    shadow_sampler: Sampler,
    shading: Shading,
    baker: Baker,
    atmospheres: AtmosphereBaker,
    captures: Captures,
    ambient: Option<crate::shading::ShadingIdentity>,
    cascades: GpuBuffer,
    instance_buffer: Growing,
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
    shadow_rest_visible: Growing,
    shadow_rest_arguments: Growing,
    shadow_span: u64,
    point_light: Growing,
    cluster_ranges: Growing,
    cluster_counts: Growing,
    cluster_ids: GpuBuffer,
    cluster_reserved: GpuBuffer,
    cluster_tally: GpuBuffer,
    cluster_range_capacity: u64,
    cluster: Option<(ViewRecord, Vec<PointLightRecord>)>,
    palettes: Palettes,
    line_records: Growing,
    line_staging: Vec<DebugLineRecord>,
    line_group: Option<BindGroup>,
    line_vertices: u32,
    picker: Picker,
    pick_frame: Option<PickFrame>,
    pick_result: Option<Pick>,
    pick_queued: Option<Vec2>,
    point_shadows: PointShadows,
    point_slot: PointSlot,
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
    frames: VecDeque<(u64, SubmissionIndex)>,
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
    frame: u64,
    memory: Memory,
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
        self.flush_materials();
        self.settle_captures();
        let drawn = self.frame.wrapping_add(1);
        let clock = self.timestamps.take();
        let timings = if self.profiling { clock.as_ref() } else { None };
        if let Some(held) = timings {
            held.begin();
        }
        let phase = self.interpolation;
        let (camera, transform) = camera_of(world, phase);
        let (light, light_transform) = light_of(world, phase);
        let eye = transform.translation;
        let forward = transform.rotation.rotate_vec3(-Vec3::Z).normalize();
        let mut scratch = std::mem::take(&mut self.scratch);
        let collection = self.collect(world, highlight, phase, eye, &mut scratch);
        self.absorb_damage(world, &collection);
        let ambient = ambient_of(world, phase);
        let (environment, environment_transform) = match ambient.global {
            Some((environment, transform)) => (Some(environment), transform),
            None => (None, Transform::IDENTITY),
        };
        let (capture_rotation, capture_intensity) = match ambient.global {
            Some((held, transform)) => (
                Mat4::from_quat(transform.rotation.normalize().inverse()),
                held.intensity,
            ),
            None => (Mat4::IDENTITY, 0.0),
        };
        let (probe_count, probe_textures) =
            self.probes
                .prepare(&self.device, &self.queue, &ambient.local);
        if probe_textures {
            self.ambient = None;
        }
        self.refresh_ambient(environment);
        let width = texture.width();
        let height = texture.height();
        let render_width = ((width as f32 * RENDER_SCALE).round() as u32).max(1);
        let render_height = ((height as f32 * RENDER_SCALE).round() as u32).max(1);
        let vertical = crate::frame::vertical();
        self.temporality
            .prepare(&self.device, &self.queue, render_width, render_height);
        let jitter = self.temporality.jitter();
        let aspect = render_width as f32 / render_height as f32;
        let tan_vertical = (camera.vertical_fov * 0.5).tan();
        let view = camera.view_jittered(transform, aspect, jitter, render_width, render_height);
        let cluster_view = camera.view(transform, aspect);
        let pose = Pose {
            clip: view.clip,
            eye,
            forward,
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
            render_width,
            render_height,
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
            probe_count,
            highlight: collection.highlight,
            total: collection.total,
            world,
        });
        let FrameShared {
            travel,
            sky,
            cluster_bytes,
            cluster_counts_bytes,
            cluster_x,
            cluster_y,
            cluster_view,
            cascades,
            shadow_atlas,
        } = recorded;
        self.cluster_range_capacity = cluster_bytes;
        if shadow_atlas != self.shadow_atlas {
            let side = shadow_atlas.side();
            self.shadow_map = Texture::new(
                &self.device,
                "dome shadow map",
                side,
                side,
                1,
                TextureFormat::Depth32Float,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            );
            self.shadow_atlas = shadow_atlas;
            self.shadow_stale = true;
        }
        let depth = self.scene_depth(render_width, render_height);
        let mut submission = Submission::new(&self.device, "dome frame");
        self.statistics.reset(&mut submission);
        self.captures.pool.reset(&mut submission);
        if collection.total == 0 {
            self.cluster = None;
            submission.clear(&self.cluster_reserved, 0, RESERVED_BYTES);
            submission.clear(&self.cluster_tally, 0, crate::statistics::REGION_BYTES);
            self.main_ids.clear();
            self.picker.stage(&[], &[]);
            self.pick_frame = Some(PickFrame {
                clip: view.clip,
                palette_base: self.palettes.base(),
                width: texture.width(),
                height: texture.height(),
            });
            let sky_groups = self.sky_groups();
            let line = self.line_group.clone();
            self.transparency.prepare(&mut submission);
            submission.render(
                Pass::new("sky", self.post.hdr(), [clear[0], clear[1], clear[2], 0.0])
                    .cleared(self.temporality.target(), [0.0, 0.0, 0.0, 0.0])
                    .depth(&depth, DepthOps::CLEAR)
                    .timed(timings.map(|held| held.pass("sky"))),
                |render| {
                    if sky {
                        render.draw(Draw::new(&self.sky, &sky_groups, SKY_VERTICES));
                    }
                    if let Some(line_group) = &line {
                        render.draw(Draw::new(
                            &self.line_pipeline,
                            std::slice::from_ref(line_group),
                            self.line_vertices,
                        ));
                    }
                },
            );
            self.temporality.resolve(
                &self.queue,
                &mut submission,
                Frame {
                    source: self.post.hdr(),
                    pose,
                    near: camera.near,
                    far: camera.far,
                    vertical,
                },
                timings,
            );
            let resolved = self.temporality.resolved().clone();
            self.post.resolve(&mut submission, &resolved, timings);
            self.post.upsample(
                &self.queue,
                &mut submission,
                crate::post::UpsampleFrame {
                    source: &resolved,
                    cover: self.post.hdr(),
                    depth: &depth,
                    near: camera.near,
                    far: camera.far,
                    tan_vertical,
                    aspect,
                },
                timings,
            );
            let upscaled = self.post.upscaled().clone();
            self.post
                .tonemap(&mut submission, &texture, &upscaled, &upscaled, timings);
            self.transparency.feedback(&mut submission);
            let queued = Queued {
                frame: drawn,
                width,
                height,
                batches: 0,
            };
            let bake = self.record_capture(
                &mut submission,
                probe,
                &CaptureInputs {
                    batches: &[],
                    records: &[],
                    points: collection.lights,
                    instances: 0,
                    slots: 0,
                    opaque: 0,
                    probe_count,
                },
                &travel,
                capture_rotation,
                capture_intensity,
            );
            self.sample_clusters(&mut submission);
            self.sample_transparency(&mut submission);
            self.sample_capture_overflow(&mut submission);
            self.commit(submission, timings, surface, queued, drawn);
            if let Some(bake) = bake {
                self.bake_capture(bake);
            }
            self.timestamps = clock;
            self.palettes.finish();
            self.temporality.finish(pose);
            self.scratch = scratch;
            return;
        }
        self.picker.stage(collection.batches, collection.entities);
        self.pick_frame = Some(PickFrame {
            clip: view.clip,
            palette_base: self.palettes.base(),
            width: texture.width(),
            height: texture.height(),
        });
        let blended = collection.depth_batches < collection.batches.len() as u32;
        self.channels(
            &mut submission,
            ChannelFrame {
                clear,
                frame: drawn,
                collection: &collection,
                cluster_bytes,
                cluster_counts_bytes,
                cluster_x,
                cluster_y,
                sky,
                probe_count,
                depth: depth.clone(),
                cluster_view,
                cascades,
                shadow_atlas: shadow_atlas.side(),
            },
            timings,
        );
        let lit = if blended {
            self.transparency.resolve(
                &mut submission,
                self.post.hdr(),
                self.post.lit(),
                self.temporality.target(),
                &depth,
                timings,
            );
            self.post.lit()
        } else {
            self.post.hdr()
        };
        self.temporality.resolve(
            &self.queue,
            &mut submission,
            Frame {
                source: lit,
                pose,
                near: camera.near,
                far: camera.far,
                vertical,
            },
            timings,
        );
        let resolved = self.temporality.resolved().clone();
        self.post.resolve(&mut submission, &resolved, timings);
        self.post.upsample(
            &self.queue,
            &mut submission,
            crate::post::UpsampleFrame {
                source: &resolved,
                cover: self.post.hdr(),
                depth: &depth,
                near: camera.near,
                far: camera.far,
                tan_vertical,
                aspect,
            },
            timings,
        );
        let upscaled = self.post.upscaled().clone();
        self.post
            .tonemap(&mut submission, &texture, &upscaled, &upscaled, timings);
        self.transparency.feedback(&mut submission);
        let queued = Queued {
            frame: drawn,
            width,
            height,
            batches: collection.batches.len() as u32,
        };
        self.sample_clusters(&mut submission);
        self.sample_transparency(&mut submission);
        let bake = self.record_capture(
            &mut submission,
            probe,
            &CaptureInputs {
                batches: collection.batches,
                records: collection.batch_records,
                points: collection.lights,
                instances: collection.total,
                slots: collection.slots,
                opaque: collection.depth_batches,
                probe_count,
            },
            &travel,
            capture_rotation,
            capture_intensity,
        );
        self.sample_capture_overflow(&mut submission);
        self.commit(submission, timings, surface, queued, drawn);
        if let Some(bake) = bake {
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

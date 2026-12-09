mod bounds;
mod capture;
mod channel;
mod groups;
mod pass;
mod scene;
mod scratch;

mod record;

use channel::ChannelFrame;
use groups::Groups;
use record::{FrameRecord, FrameShared};
use scene::Collection;
use scratch::Scratch;

use crate::abi::Fvec4;
use crate::abi::{
    ARGUMENT_WORDS, BatchRecord, CascadeRecord, DebugLineRecord, InstanceRecord, JointRecord,
    LIGHT_SLICES, LIGHT_STRIDE, LIGHT_TILE, LightRecord, MaterialRecord, NO_HIGHLIGHT,
    POINT_LIGHT_WORDS, PointLightRecord, SHADOW_ATLAS_COLUMNS, SHADOW_CASCADES, SkinVertexRecord,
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
use crate::hzb::{CullTarget, Hzb};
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
use crate::shadow::{self, Cascade, CascadeKey, Travel};
use crate::shadow_view::{ShadowPlan, ShadowViews};
use crate::skin::Skin;
use crate::span;
use crate::statistics::Statistics;
use crate::stats::FrameStats;
use crate::temporality::{Frame, Pose, Temporality};
use crate::transparency::Transparency;
use crate::view::View;
use dome_ecs::{Entity, World};
use dome_gpu::{
    AddressMode, BindGroup, Binding, BufferUsages, ColorTarget, CompareFunction, ComputePipeline,
    Culling, DepthOps, Device, Draw, FilterMode, Gpu, GpuBuffer, GraphicsPipeline, MipFilter, Pass,
    PipelineState, Queue, ResourceId, Sampler, SamplerDesc, Submission, SubmissionIndex,
    SurfaceFrame, Texture, TextureFormat, TextureUsages, Timestamps, Viewport,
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
const CLUSTER_BYTES: u64 = LIGHT_STRIDE as u64 * WORD_BYTES;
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

#[derive(Clone, Copy)]
struct Queued {
    frame: u64,
    width: u32,
    height: u32,
    batches: u32,
}

fn stats_of(
    passes: Vec<dome_gpu::PassTime>,
    queued: Queued,
    counts: crate::statistics::Counts,
) -> FrameStats {
    FrameStats {
        frame: queued.frame,
        width: queued.width,
        height: queued.height,
        passes,
        draws: counts.draws,
        batches: queued.batches,
        instances: counts.instances,
        triangles: u64::from(counts.triangles),
    }
}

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
    light_clusters: ComputePipeline,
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
    sky_record: GpuBuffer,
    sky_shade: BindGroup,
    line_pipeline: GraphicsPipeline,
    post: Post,
    shadow: GraphicsPipeline,
    shadow_two_sided: GraphicsPipeline,
    shadow_clear: GraphicsPipeline,
    cascade_shadows: ShadowViews<CascadeKey>,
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
    shadow_side: u32,
    views: GpuBuffer,
    shadow_views: GpuBuffer,
    light: GpuBuffer,
    shadow_sampler: Sampler,
    shading: Shading,
    baker: Baker,
    atmospheres: AtmosphereBaker,
    captures: Captures,
    ambient: Option<(ResourceId, ResourceId, ResourceId)>,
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
    shadow_span: u64,
    point_light: Growing,
    lighting: Growing,
    lighting_capacity: u64,
    cluster: Option<(ViewRecord, Vec<PointLightRecord>)>,
    palettes: Palettes,
    line_records: Growing,
    line_staging: Vec<DebugLineRecord>,
    line_group: Option<BindGroup>,
    line_vertices: u32,
    picker: Picker,
    pick_frame: Option<PickFrame>,
    pick_result: Option<Pick>,
    point_shadows: PointShadows,
    point_slot: PointSlot,
    transparency: Transparency,
    temporality: Temporality,
    scratch: Scratch,
    groups: Groups,
    spheres: Vec<(Entity, (Vec3, f32))>,
    damage: Damage,
    material_shadow: Vec<u32>,
    probes: Probes,
    interpolation: f32,
    frames: VecDeque<(u64, SubmissionIndex)>,
    retired: Vec<(u64, Retired)>,
    timestamps: Option<Timestamps>,
    profiling: bool,
    queued: VecDeque<Queued>,
    timing: Option<(u64, Vec<dome_gpu::PassTime>)>,
    statistics: Statistics,
    capture_statistics: u32,
    frame: u64,
}

impl Renderer {
    pub fn new(context: &Gpu, format: TextureFormat) -> Self {
        assert!(
            matches!(
                format,
                TextureFormat::Rgba8Unorm | TextureFormat::Bgra8Unorm
            ),
            "a renderer resolves tone mapped frames into an eight bit target",
        );
        let device = context.device().clone();
        let queue = Queue::of(&device);
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let shadow_map = Texture::new(
            &device,
            "dome shadow map",
            SHADOW_ATLAS_COLUMNS,
            SHADOW_ATLAS_COLUMNS,
            1,
            TextureFormat::Depth32Float,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        );
        let shadow_sampler = Sampler::new(
            &device,
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                mag_filter: FilterMode::Nearest,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: Some(CompareFunction::LessEqual),
            },
        );
        let tables = program::table_capacity(&device);
        let draw = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::opaque(TextureFormat::Rgba16Float),
            ],
            PipelineState::COVERED.culled(Culling::Back),
        );
        let draw_two_sided = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::opaque(TextureFormat::Rgba16Float),
            ],
            PipelineState::COVERED,
        );
        let capture_draw = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
            PipelineState::DEPTH_WRITE.culled(Culling::Back),
        );
        let capture_draw_two_sided = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
            PipelineState::DEPTH_WRITE,
        );
        let capture_blended = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::silent(TextureFormat::Rgba16Float)],
            PipelineState::TRANSPARENT.culled(Culling::Back),
        );
        let capture_blended_two_sided = GraphicsPipeline::new(
            &device,
            program::capturing(tables),
            &[ColorTarget::silent(TextureFormat::Rgba16Float)],
            PipelineState::TRANSPARENT,
        );
        let transparent_draw = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::silent(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::TRANSPARENT.culled(Culling::Back),
        );
        let transparent_draw_two_sided = GraphicsPipeline::new(
            &device,
            program::instancing(tables),
            &[
                ColorTarget::silent(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::TRANSPARENT,
        );
        let line_pipeline = GraphicsPipeline::new(
            &device,
            program::debug_lines(),
            &[
                ColorTarget::color(TextureFormat::Rgba16Float).premultiplied(),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::OVERLAY,
        );
        let sky = GraphicsPipeline::new(
            &device,
            program::sky_program(),
            &[
                ColorTarget::opaque(TextureFormat::Rgba16Float),
                ColorTarget::silent(TextureFormat::Rgba16Float),
            ],
            PipelineState::COVERED,
        );
        let capture_sky = GraphicsPipeline::new(
            &device,
            program::sky_program(),
            &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
            PipelineState::COVERED,
        );
        let shadow = GraphicsPipeline::new(
            &device,
            program::shadowing(tables),
            &[],
            PipelineState::DEPTH_WRITE.culled(Culling::Back),
        );
        let shadow_two_sided = GraphicsPipeline::new(
            &device,
            program::shadowing(tables),
            &[],
            PipelineState::DEPTH_WRITE,
        );
        let shadow_clear =
            GraphicsPipeline::new(&device, program::shadow_clear(), &[], PipelineState::CLEAR);
        let depth = GraphicsPipeline::new(
            &device,
            program::depth_prepass(tables),
            &[],
            PipelineState::DEPTH_WRITE.culled(Culling::Back),
        );
        let depth_two_sided = GraphicsPipeline::new(
            &device,
            program::depth_prepass(tables),
            &[],
            PipelineState::DEPTH_WRITE,
        );
        let hzb_base = GraphicsPipeline::new(
            &device,
            program::hzb_base(),
            &[ColorTarget::opaque(TextureFormat::R32Float)],
            PipelineState::SCREEN,
        );
        let hzb_reduce = GraphicsPipeline::new(
            &device,
            program::hzb_reduce(),
            &[ColorTarget::opaque(TextureFormat::R32Float)],
            PipelineState::SCREEN,
        );
        let hzb_sampler = Sampler::new(
            &device,
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                mag_filter: FilterMode::Nearest,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: None,
            },
        );
        let shading = Shading::new(&device, &queue);
        let probes = Probes::new(&device, tables, shading.fallback(), shading.sampler());
        let baker = Baker::new(context);
        let captures = Captures::new(context);
        let point_shadows = PointShadows::new(&device);
        let point_rows = point_shadows.rows();
        let capture_statistics = STATISTICS_CELL + point_rows * crate::abi::POINT_SHADOW_FACES;
        let statistics =
            Statistics::new(&device, capture_statistics + crate::capture::view_count());
        let sky_record = GpuBuffer::new(
            &device,
            "dome sky",
            SKY_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        let sky_shade = shading.sky(&sky);
        let cull = ComputePipeline::new(&device, program::culling());
        let light_clusters = ComputePipeline::new(&device, program::clustering());
        let post = Post::new(&device, format);
        let meshes = MeshLibrary::new(&device);
        let materials = MaterialLibrary::new(&device, &queue, tables);
        let views = GpuBuffer::new(&device, "dome views", 3 * VIEW_BYTES, storage);
        let shadow_views = GpuBuffer::new(
            &device,
            "dome shadow views",
            u64::from(CASCADE_COUNT) * VIEW_BYTES,
            storage,
        );
        let light = GpuBuffer::new(&device, "dome light", LIGHT_BYTES, storage);
        let cascades = GpuBuffer::new(
            &device,
            "dome cascades",
            u64::from(CASCADE_COUNT) * CASCADE_BYTES,
            storage,
        );
        let instance_buffer = Growing::new(&device, "dome instances", storage);
        let depth_visible = Growing::new(&device, "dome depth visible", storage);
        let depth_arguments = Growing::new(
            &device,
            "dome depth arguments",
            storage | BufferUsages::INDIRECT,
        );
        let main_visible = Growing::new(&device, "dome visible", storage);
        let main_arguments = Growing::new(
            &device,
            "dome arguments",
            storage | BufferUsages::INDIRECT | BufferUsages::COPY_SRC,
        );
        let batch_bases = Growing::new(&device, "dome batch bases", storage);
        let shadow_visible = Growing::new(&device, "dome shadow visible", storage);
        let shadow_arguments = Growing::new(
            &device,
            "dome shadow arguments",
            storage | BufferUsages::INDIRECT,
        );
        let point_light = Growing::new(&device, "dome point lights", storage);
        let lighting = Growing::new(&device, "dome lighting", storage);
        let picker = Picker::new(&device, tables);
        let timestamps = device.timestamps().then(|| Timestamps::new(&device));
        Self {
            cull,
            light_clusters,
            draw,
            draw_two_sided,
            capture_draw,
            capture_draw_two_sided,
            capture_blended,
            capture_blended_two_sided,
            transparent_draw,
            transparent_draw_two_sided,
            scene_depth: None,
            sky,
            capture_sky,
            sky_record,
            sky_shade,
            line_pipeline,
            post,
            shadow,
            shadow_two_sided,
            shadow_clear,
            cascade_shadows: ShadowViews::new(),
            shadow_plan: ShadowPlan::new(),
            shadow_stale: true,
            depth,
            depth_two_sided,
            hzb_base,
            hzb_reduce,
            hzb_sampler,
            hzb: None,
            history: None,
            meshes,
            materials,
            material_records: Growing::sized(
                &device,
                "dome material records",
                storage,
                MATERIAL_BYTES,
            ),
            shadow_map,
            shadow_side: 1,
            views,
            shadow_views,
            light,
            shadow_sampler,
            shading,
            baker,
            atmospheres: AtmosphereBaker::new(context),
            ambient: None,
            cascades,
            instance_buffer,
            instances: Instances::new(),
            depth_visible,
            depth_arguments,
            main_visible,
            main_arguments,
            batch_bases,
            main_ids: Vec::new(),
            batches: crate::batches::Batches::new(),
            shadow_visible,
            shadow_arguments,
            shadow_span: 0,
            point_light,
            lighting,
            lighting_capacity: 0,
            cluster: None,
            palettes: Palettes::new(),
            line_records: Growing::new(&device, "dome debug lines", storage),
            line_staging: Vec::new(),
            line_group: None,
            line_vertices: 0,
            picker,
            pick_frame: None,
            pick_result: None,
            point_shadows,
            point_slot: PointSlot::new(point_rows),
            transparency: Transparency::new(&device),
            temporality: Temporality::new(&device),
            scratch: Scratch::default(),
            groups: Groups::new(),
            spheres: Vec::new(),
            damage: Damage::default(),
            material_shadow: Vec::new(),
            probes,
            interpolation: 1.0,
            captures,
            queue,
            device,
            frames: VecDeque::new(),
            retired: Vec::new(),
            timestamps,
            profiling: false,
            queued: VecDeque::new(),
            timing: None,
            statistics,
            capture_statistics,
            frame: 0,
        }
    }

    pub fn profiling(&self) -> bool {
        self.profiling
    }

    pub fn profile(&mut self, profiling: bool) {
        if self.profiling == profiling {
            return;
        }
        self.profiling = profiling;
        self.queued.clear();
        self.timing = None;
        self.statistics.discard();
        if let Some(held) = &self.timestamps {
            held.discard();
        }
    }

    pub fn take_stats(&mut self) -> Option<FrameStats> {
        if self.timing.is_none() {
            let timings = self.timestamps.as_ref()?;
            self.timing = timings
                .take(&self.queue)
                .unwrap_or_else(|failure| panic!("{failure}"));
        }
        let (frame, _) = self.timing.as_ref()?;
        let (counted, counts) = self.statistics.take()?;
        assert_eq!(
            counted, *frame,
            "a profiled frame reads back the draws of the frame it queued",
        );
        let (frame, passes) = self
            .timing
            .take()
            .expect("a profiled frame reads one frame of passes at a time");
        let queued = self
            .queued
            .pop_front()
            .expect("a profiled frame holds the counts its passes belong to");
        assert_eq!(
            queued.frame, frame,
            "a profiled frame reads back the passes of the frame it queued",
        );
        Some(stats_of(passes, queued, counts))
    }

    fn commit(
        &mut self,
        mut submission: Submission,
        timings: Option<&Timestamps>,
        surface: Option<SurfaceFrame>,
        queued: Queued,
        drawn: u64,
    ) {
        if let Some(frame) = surface {
            submission.present(frame);
        }
        if let Some(held) = timings {
            held.resolve(&mut submission, drawn);
            self.statistics.copy(&mut submission, drawn);
        }
        let index = submission
            .submit(&self.queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
        self.transparency.submitted(&index);
        if let Some(held) = timings {
            held.submitted(&index);
            self.statistics.submitted(&index);
            self.queued.push_back(queued);
        }
        self.frame = drawn;
        self.issue(index);
    }

    fn issue(&mut self, index: SubmissionIndex) {
        match self.frames.back_mut() {
            Some(held) if held.0 == self.frame => held.1 = index,
            _ => self.frames.push_back((self.frame, index)),
        }
    }

    pub fn set_interpolation(&mut self, phase: f32) {
        assert!(
            phase.is_finite() && (0.0..=1.0).contains(&phase),
            "a rendered frame interpolates at {phase} outside the span of its fixed step",
        );
        self.interpolation = phase;
    }

    fn refresh_ambient(&mut self, environment: Option<&Environment>) {
        self.shading.follow(environment);
        let identity = self.shading.identity();
        if self.ambient == identity {
            return;
        }
        self.sky_shade = self.shading.sky(&self.sky);
        self.ambient = identity;
    }

    pub fn mesh(
        &mut self,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
    ) -> Result<Mesh, GeometryError> {
        self.meshes.add(vertices, indices)
    }

    pub fn skinned_mesh(
        &mut self,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
        skin: &[SkinVertexRecord],
    ) -> Result<Mesh, GeometryError> {
        self.meshes.add_skinned(vertices, indices, skin)
    }

    pub fn progress_mesh_uploads(&mut self, budget: u64) {
        let (_, updated) = self.meshes.advance(&self.queue, budget);
        if updated > 0 {
            self.shadow_stale = true;
            self.pick_frame = None;
        }
    }

    pub fn mesh_uploaded(&self, mesh: Mesh) -> bool {
        self.meshes.published(mesh)
    }

    pub fn retire_mesh(&mut self, mesh: Mesh) {
        match self.frames.back().map(|(frame, _)| *frame) {
            Some(frame) => self.retired.push((frame, Retired::Mesh(mesh))),
            None => self.meshes.remove(mesh),
        }
        self.pick_frame = None;
    }

    pub fn retire_material(&mut self, material: Material) {
        match self.frames.back().map(|(frame, _)| *frame) {
            Some(frame) => self.retired.push((frame, Retired::Material(material))),
            None => self.materials.remove(material),
        }
        self.pick_frame = None;
    }

    fn release_retired(&mut self) {
        let mut released = None;
        while let Some((frame, index)) = self.frames.front() {
            let complete = self
                .queue
                .complete(index.clone())
                .unwrap_or_else(|failure| panic!("{failure}"));
            if !complete {
                break;
            }
            released = Some(*frame);
            self.frames.pop_front();
        }
        let Some(released) = released else {
            return;
        };
        let mut kept = 0;
        while kept < self.retired.len() {
            if self.retired[kept].0 > released {
                kept += 1;
                continue;
            }
            let (_, resource) = self.retired.swap_remove(kept);
            match resource {
                Retired::Mesh(mesh) => self.meshes.remove(mesh),
                Retired::Material(material) => self.materials.remove(material),
            }
        }
    }

    pub fn update_mesh(
        &mut self,
        mesh: Mesh,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
    ) -> Result<(), GeometryError> {
        self.meshes.update(mesh, vertices, indices, None)
    }

    pub fn update_skinned_mesh(
        &mut self,
        mesh: Mesh,
        vertices: &[crate::abi::Vertex],
        indices: &[u32],
        skin: &[SkinVertexRecord],
    ) -> Result<(), GeometryError> {
        assert_eq!(
            vertices.len(),
            skin.len(),
            "a mesh of {} vertices holds {} skin weights",
            vertices.len(),
            skin.len(),
        );
        assert!(
            !skin.is_empty(),
            "a skinned mesh of no vertex names no geometry",
        );
        self.meshes.update(mesh, vertices, indices, Some(skin))
    }

    pub fn texture(
        &self,
        label: &str,
        width: u32,
        height: u32,
        mip_levels: u32,
        format: TextureFormat,
        usages: TextureUsages,
    ) -> Texture {
        Texture::new(
            &self.device,
            label,
            width,
            height,
            mip_levels,
            format,
            usages,
        )
    }

    pub fn max_texture_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    pub fn write_texture(&self, texture: &Texture, levels: &[&[u8]]) {
        texture.write_levels(&self.queue, levels);
    }

    pub fn write_texture_rows(
        &self,
        texture: &Texture,
        level: u32,
        first_row: u32,
        rows: u32,
        pixels: &[u8],
    ) {
        texture.write_level_rows(&self.queue, level, first_row, rows, pixels);
    }

    pub fn sampler(&self, desc: SamplerDesc) -> Sampler {
        Sampler::new(&self.device, desc)
    }

    pub fn bake(&mut self, panorama: &Texture, sampler: &Sampler) -> BakeRequest {
        BakeRequest::new(self.baker.submit(panorama, sampler))
    }

    pub fn atmosphere(&mut self, atmosphere: &Atmosphere) -> AtmospherePanorama {
        self.atmospheres.bake(atmosphere)
    }

    pub fn take_baked(&mut self, request: &mut BakeRequest) -> Option<Baked> {
        let job = request.job()?;
        let baked = self.baker.take(job)?;
        request.claim();
        Some(baked)
    }

    pub fn wait_baked(&mut self, request: BakeRequest) -> Baked {
        let mut job = request
            .take()
            .expect("an environment bake waits for a request it holds");
        self.baker.wait(&mut job)
    }

    pub fn material(&mut self, desc: MaterialDesc) -> Material {
        self.pick_frame = None;
        self.materials.add(desc)
    }

    pub fn update_material(&mut self, material: Material, desc: MaterialDesc) {
        self.pick_frame = None;
        self.materials.set(material, desc);
    }

    fn scene_depth(&mut self, width: u32, height: u32) -> Texture {
        if let Some(held) = &self.scene_depth
            && held.width() == width
            && held.height() == height
        {
            return held.clone();
        }
        let depth = Texture::new(
            &self.device,
            "dome scene depth",
            width,
            height,
            1,
            TextureFormat::Depth32Float,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        );
        self.scene_depth = Some(depth.clone());
        depth
    }

    fn flush_materials(&mut self) {
        self.materials.take_shadow_dirty(&mut self.material_shadow);
        self.material_shadow.sort_unstable();
        self.material_shadow.dedup();
        let Some(dirty) = self.materials.take_dirty() else {
            return;
        };
        let records = self.materials.records();
        if records.is_empty() {
            return;
        }
        self.material_records.fit(
            &self.device,
            &self.queue,
            records.len() as u64 * MATERIAL_BYTES,
        );
        self.material_records.buffer().write_at(
            &self.queue,
            u64::from(dirty.start) * MATERIAL_BYTES,
            bytemuck::cast_slice(&records[dirty.start as usize..dirty.end as usize]),
        );
    }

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
        let vertical = crate::frame::vertical();
        self.temporality
            .prepare(&self.device, &self.queue, width, height);
        let jitter = self.temporality.jitter();
        let aspect = width as f32 / height as f32;
        let view = camera.view_jittered(transform, aspect, jitter, width, height);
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
        let probe = if self.captures.free().is_none() {
            None
        } else {
            self.stale_probe(world)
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
            probe_count,
            highlight: collection.highlight,
            total: collection.total,
            world,
        });
        let FrameShared {
            travel,
            sky,
            depth_history,
            cluster_bytes,
            cluster_x,
            cluster_y,
            cluster_view,
            cascades,
            cascade_side,
        } = recorded;
        self.lighting_capacity = cluster_bytes;
        if cascade_side != self.shadow_side {
            let atlas = cascade_side * SHADOW_ATLAS_COLUMNS;
            self.shadow_map = Texture::new(
                &self.device,
                "dome shadow map",
                atlas,
                atlas,
                1,
                TextureFormat::Depth32Float,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            );
            self.shadow_side = cascade_side;
        }
        let depth = self.scene_depth(texture.width(), texture.height());
        let mut submission = Submission::new(&self.device, "dome frame");
        self.statistics.reset(&mut submission);
        if collection.total == 0 {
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
            self.post.tonemap(
                &mut submission,
                &texture,
                &resolved,
                self.post.hdr(),
                timings,
            );
            self.transparency.feedback(&mut submission);
            let queued = Queued {
                frame: drawn,
                width,
                height,
                batches: 0,
            };
            self.commit(submission, timings, surface, queued, drawn);
            self.timestamps = clock;
            self.palettes.finish();
            self.temporality.finish(pose);
            self.capture(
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
                collection: &collection,
                cluster_bytes,
                cluster_x,
                cluster_y,
                sky,
                depth_history,
                probe_count,
                depth: depth.clone(),
                cluster_view,
                cascades,
                cascade_side,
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
        self.post.tonemap(
            &mut submission,
            &texture,
            &resolved,
            self.post.hdr(),
            timings,
        );
        self.transparency.feedback(&mut submission);
        let queued = Queued {
            frame: drawn,
            width,
            height,
            batches: collection.batches.len() as u32,
        };
        self.commit(submission, timings, surface, queued, drawn);
        self.timestamps = clock;
        self.palettes.finish();
        self.temporality.finish(pose);
        self.capture(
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
        self.scratch = scratch;
    }

    pub fn take_captures(&mut self) -> Vec<Capture> {
        self.settle_captures();
        self.captures.take()
    }

    pub fn capturing(&self) -> bool {
        self.captures.occupied()
    }

    fn material_bytes(&self) -> u64 {
        self.materials.records().len().max(1) as u64 * MATERIAL_BYTES
    }

    pub fn pick(&mut self, point: Vec2) {
        let Some(frame) = self.pick_frame.as_ref() else {
            self.pick_result = Some(Pick::Stale);
            return;
        };
        if self.main_ids.is_empty() {
            self.pick_result = Some(Pick::Miss);
            return;
        }
        self.pick_result = None;
        let materials = self.material_bytes();
        let pages = self.materials.page_count();
        let tables = (0..pages)
            .map(|page| {
                crate::batch::group(
                    &self.depth,
                    1,
                    &crate::batch::table_entries(
                        self.materials.textures(page),
                        self.materials.samplers(page),
                    ),
                )
            })
            .collect::<Vec<_>>();
        let resources = PickResources {
            visible: self.main_visible.buffer(),
            instances: self.instance_buffer.buffer(),
            arguments: self.main_arguments.buffer(),
            meshes: &self.meshes,
            palette: self.palettes.binding(),
            materials: self.material_records.buffer().binding(0, materials),
            tables: &tables,
            depth: &self.depth,
            depth_two_sided: &self.depth_two_sided,
        };
        self.picker
            .pick(&self.device, &self.queue, frame, &resources, point);
    }

    pub fn take_pick(&mut self) -> Option<Pick> {
        if let Some(result) = self.pick_result.take() {
            return Some(result);
        }
        self.picker.take()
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
    CLUSTER_BYTES == LIGHT_STRIDE as u64 * WORD_BYTES,
    "a light cluster keeps its count and every light beside it",
);
const _: () = assert!(
    VIEW_BYTES == 256,
    "a frame keeps its main and culling views on a storage binding boundary",
);

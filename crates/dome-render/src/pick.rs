use crate::abi::{ARGUMENT_WORDS, BatchRecord, ViewRecord, WORKGROUP};
use crate::camera::Camera;
use crate::failure::{
    RenderFailure, SubmitPoint, gpu_failure, message_failure, submission_failure,
};
use crate::frame::{Batch, Run, Screen, record_of_main_view};
use crate::growing::Growing;
use crate::material::Material;
use crate::mesh::MeshLibrary;
use crate::program;
use crate::renderer::ViewRect;
use crate::view::View;
use dome_ecs::Entity;
use dome_gpu::{
    BindGroup, Binding, BufferUsages, ColorTarget, ComputePipeline, Culling, DepthOps, Device,
    Draw, GpuBuffer, GraphicsPipeline, Pass, PipelineState, Queue, Readback, Resident, Sampler,
    Submission, TableCapacity, Texture, TextureFormat, TextureUsages,
};
use dome_math::{Mat4, Vec2, Vec3, Vec4};
use std::mem::size_of;

const VIEW_BYTES: u64 = size_of::<ViewRecord>() as u64;
const ARGUMENT_BYTES: u64 = (ARGUMENT_WORDS * 4) as u64;
const TARGET_SIDE: u32 = 1;
const INSTANCE_BYTES: u64 = size_of::<crate::abi::InstanceRecord>() as u64;
const BATCH_BYTES: u64 = size_of::<BatchRecord>() as u64;
const INDEX_BYTES: u64 = 4;
const LOD_COUNT_BYTES: u64 = 4 * 4;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
const ID_LIMIT: usize = 1 << 24;
const MATERIAL_LIMIT: u32 = 1 << 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickFace {
    Front,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickHit {
    pub view: usize,
    pub entity: Entity,
    pub material: Material,
    pub depth: f32,
    pub face: PickFace,
    pub position: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Hit(PickHit),
    Miss,
    Stale,
}

pub(crate) enum PickOutcome {
    Hit {
        view: usize,
        entity: Entity,
        material: u32,
        depth: f32,
        face: PickFace,
        position: Vec3,
        normal: Vec3,
        uv: Vec2,
    },
    Miss,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PickSnapshot {
    pub(crate) view: usize,
    pub(crate) rect: [u32; 4],
    pub(crate) clip: [u32; 16],
    pub(crate) eye: [u32; 3],
    pub(crate) forward: [u32; 3],
    pub(crate) camera: [u32; 3],
    pub(crate) vertical: u32,
    pub(crate) version: [u64; 8],
}

#[derive(Clone, Copy)]
pub(crate) struct PickFrame {
    pub(crate) view: usize,
    pub(crate) clip: Mat4,
    pub(crate) rect: ViewRect,
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    pub(crate) camera: Camera,
    pub(crate) vertical: f32,
    pub(crate) palette_base: u32,
    pub(crate) frame: u32,
    pub(crate) version: [u64; 8],
}

impl PickFrame {
    pub(crate) fn snapshot(&self) -> PickSnapshot {
        let mut clip = [0u32; 16];
        for (column, held) in self.clip.cols.iter().enumerate() {
            clip[column * 4] = held.x.to_bits();
            clip[column * 4 + 1] = held.y.to_bits();
            clip[column * 4 + 2] = held.z.to_bits();
            clip[column * 4 + 3] = held.w.to_bits();
        }
        PickSnapshot {
            view: self.view,
            rect: [self.rect.x, self.rect.y, self.rect.width, self.rect.height],
            clip,
            eye: [
                self.eye.x.to_bits(),
                self.eye.y.to_bits(),
                self.eye.z.to_bits(),
            ],
            forward: [
                self.forward.x.to_bits(),
                self.forward.y.to_bits(),
                self.forward.z.to_bits(),
            ],
            camera: [
                self.camera.vertical_fov.to_bits(),
                self.camera.near.to_bits(),
                self.camera.far.to_bits(),
            ],
            vertical: self.vertical.to_bits(),
            version: self.version,
        }
    }
}

pub(crate) struct PickResources<'a> {
    pub(crate) instances: &'a GpuBuffer,
    pub(crate) bases: &'a GpuBuffer,
    pub(crate) meshes: &'a MeshLibrary,
    pub(crate) palette: dome_gpu::BufferBinding<'a>,
    pub(crate) materials: dome_gpu::BufferBinding<'a>,
    pub(crate) tables: &'a [Option<BindGroup>],
    pub(crate) pool: BindGroup,
    pub(crate) depth: &'a GraphicsPipeline,
    pub(crate) depth_two_sided: &'a GraphicsPipeline,
    pub(crate) cull: &'a ComputePipeline,
    pub(crate) hzb_sampler: &'a Sampler,
}

pub(crate) struct Picker {
    pipeline: GraphicsPipeline,
    pipeline_two_sided: GraphicsPipeline,
    view: GpuBuffer,
    target: Texture,
    info: Texture,
    world: Texture,
    geometry: Texture,
    depth: Texture,
    placeholder: Texture,
    visible: Growing,
    arguments: Growing,
    lod: Growing,
    statistics: GpuBuffer,
    lod_counts: GpuBuffer,
    batches: Vec<Batch>,
    entities: Vec<Entity>,
    slots: u32,
    records: u32,
    pending: Option<PickPending>,
    spare: Option<Readback>,
    scene_group: Resident,
    view_group: Resident,
    depth_runs: Vec<Run>,
    color_runs: Vec<Run>,
}

struct PickPending {
    readback: Readback,
    entities: Vec<Entity>,
    near: f32,
    far: f32,
    view: usize,
}

impl Picker {
    pub(crate) fn new(device: &Device, tables: TableCapacity) -> Self {
        let target = |label| {
            Texture::new(
                device,
                label,
                TARGET_SIDE,
                TARGET_SIDE,
                1,
                TextureFormat::Rgba8Unorm,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            )
        };
        let geometry_target = |label| {
            Texture::new(
                device,
                label,
                TARGET_SIDE,
                TARGET_SIDE,
                1,
                TextureFormat::Rgba32Float,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            )
        };
        Self {
            pipeline: GraphicsPipeline::new(
                device,
                program::picking(tables),
                &[
                    ColorTarget::opaque(TextureFormat::Rgba8Unorm),
                    ColorTarget::opaque(TextureFormat::Rgba8Unorm),
                    ColorTarget::opaque(TextureFormat::Rgba32Float),
                    ColorTarget::opaque(TextureFormat::Rgba32Float),
                ],
                PipelineState::COVERED.culled(Culling::Back),
            ),
            pipeline_two_sided: GraphicsPipeline::new(
                device,
                program::picking(tables),
                &[
                    ColorTarget::opaque(TextureFormat::Rgba8Unorm),
                    ColorTarget::opaque(TextureFormat::Rgba8Unorm),
                    ColorTarget::opaque(TextureFormat::Rgba32Float),
                    ColorTarget::opaque(TextureFormat::Rgba32Float),
                ],
                PipelineState::COVERED,
            ),
            view: GpuBuffer::new(
                device,
                "dome pick view",
                VIEW_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            target: target("dome pick target"),
            info: target("dome pick info"),
            world: geometry_target("dome pick world"),
            geometry: geometry_target("dome pick geometry"),
            depth: Texture::new(
                device,
                "dome pick depth",
                TARGET_SIDE,
                TARGET_SIDE,
                1,
                TextureFormat::Depth32Float,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            ),
            placeholder: Texture::new(
                device,
                "dome pick hzb",
                1,
                1,
                1,
                TextureFormat::R32Float,
                TextureUsages::TEXTURE_BINDING,
            ),
            visible: Growing::new(device, "dome pick visible", BufferUsages::STORAGE),
            arguments: Growing::new(
                device,
                "dome pick arguments",
                BufferUsages::STORAGE | BufferUsages::INDIRECT,
            ),
            lod: Growing::new(device, "dome pick lod", BufferUsages::STORAGE),
            statistics: GpuBuffer::new(
                device,
                "dome pick statistics",
                crate::statistics::REGION_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            lod_counts: GpuBuffer::new(
                device,
                "dome pick lod counts",
                LOD_COUNT_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            batches: Vec::new(),
            entities: Vec::new(),
            slots: 0,
            records: 0,
            pending: None,
            spare: None,
            scene_group: Resident::default(),
            view_group: Resident::default(),
            depth_runs: Vec::new(),
            color_runs: Vec::new(),
        }
    }

    pub(crate) fn pages<'a>(&'a self, meshes: &'a MeshLibrary) -> impl Iterator<Item = u32> + 'a {
        self.batches
            .iter()
            .filter(move |batch| meshes.published(batch.mesh))
            .map(|batch| batch.page)
    }

    pub(crate) fn stage(
        &mut self,
        batches: &[Batch],
        entities: &[Entity],
        slots: u32,
        records: u32,
    ) {
        self.batches.clear();
        self.batches.extend_from_slice(batches);
        self.entities.clear();
        self.entities.extend_from_slice(entities);
        self.slots = slots;
        self.records = records;
    }

    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn pick(
        &mut self,
        device: &Device,
        queue: &Queue,
        frame: &PickFrame,
        resources: &PickResources<'_>,
        point: Vec2,
    ) -> Result<(), RenderFailure> {
        let width = frame.rect.width;
        let height = frame.rect.height;
        if !(point.x >= 0.0 && point.y >= 0.0 && point.x < width as f32 && point.y < height as f32)
        {
            return Err(message_failure(
                device,
                SubmitPoint::Pick,
                format!("a pick of {point:?} leaves the {width} by {height} viewport"),
            ));
        }
        if self.entities.len() >= ID_LIMIT {
            return Err(message_failure(
                device,
                SubmitPoint::Pick,
                format!(
                    "a pick names {} instances where its channels hold {ID_LIMIT}",
                    self.entities.len()
                ),
            ));
        }
        if self.pending.is_some() {
            return Ok(());
        }
        let instances = u32::try_from(self.entities.len()).map_err(|_| {
            message_failure(
                device,
                SubmitPoint::Pick,
                "a picked instance count outruns the channels a frame indexes",
            )
        })?;
        if instances == 0 || self.records == 0 {
            return Err(message_failure(
                device,
                SubmitPoint::Pick,
                "a pick draws the instances and batches its frame staged",
            ));
        }
        let slots = self.slots.max(1);
        let records = self.records;
        let argument_bytes = u64::from(records) * ARGUMENT_BYTES;
        let visible_bytes = u64::from(slots) * INDEX_BYTES;
        let instances_bytes = u64::from(instances) * INSTANCE_BYTES;
        let bases_bytes = u64::from(records) * BATCH_BYTES;
        let lod_bytes = u64::from(slots) * 4;
        self.visible
            .fit(device, queue, visible_bytes)
            .map_err(|failure| submission_failure(device, SubmitPoint::Pick, failure))?;
        self.arguments
            .fit(device, queue, argument_bytes)
            .map_err(|failure| submission_failure(device, SubmitPoint::Pick, failure))?;
        self.lod
            .fit(device, queue, lod_bytes)
            .map_err(|failure| submission_failure(device, SubmitPoint::Pick, failure))?;
        let clip = zoomed(frame.clip, width, height, point);
        let record = record_of_main_view(
            &View::of(clip),
            instances,
            frame.eye,
            frame.forward,
            frame.palette_base,
            frame.camera,
            Screen {
                width,
                height,
                vertical: frame.vertical,
                hzb_levels: 0,
                cluster_x: 0,
                cluster_y: 0,
                point_lights: 0,
                cluster_offset: 0,
                highlight: 0,
                frame: frame.frame,
            },
        );
        self.view.write(queue, bytemuck::bytes_of(&record));
        let scene = crate::batch::GeometryScene {
            palette: resources.palette,
            materials: resources.materials,
            instances: resources.instances.binding(0, instances_bytes),
        };
        let scene_entries = scene.entries();
        let layout = resources.depth.group_layout(0);
        let scene = self.scene_group.resolve(layout, &scene_entries, || {
            crate::batch::group(resources.depth, 0, &scene_entries)
        });
        let view_entries = crate::batch::view_entries(
            self.view.binding(0, VIEW_BYTES),
            self.visible.buffer().binding(0, visible_bytes),
        );
        let layout = resources.depth.group_layout(2);
        let view = self.view_group.resolve(layout, &view_entries, || {
            crate::batch::group(resources.depth, 2, &view_entries)
        });
        let cull_entries = [
            Binding::buffer(program::CULL_VIEW, self.view.binding(0, VIEW_BYTES)),
            Binding::buffer(
                program::CULL_INSTANCES,
                resources.instances.binding(0, instances_bytes),
            ),
            Binding::buffer(
                program::CULL_VISIBLE,
                self.visible.buffer().binding(0, visible_bytes),
            ),
            Binding::buffer(
                program::CULL_ARGUMENTS,
                self.arguments.buffer().binding(0, argument_bytes),
            ),
            Binding::buffer(program::CULL_BASES, resources.bases.binding(0, bases_bytes)),
            Binding::buffer(
                program::CULL_STATS,
                self.statistics.binding(0, crate::statistics::REGION_BYTES),
            ),
            Binding::texture(program::CULL_HZB, &self.placeholder),
            Binding::sampler(program::CULL_FILTER, resources.hzb_sampler),
            Binding::buffer(program::CULL_LOD, self.lod.buffer().binding(0, lod_bytes)),
            Binding::buffer(program::CULL_PALETTE, resources.palette),
            Binding::buffer(
                program::CULL_LOD_COUNTS,
                self.lod_counts.binding(0, LOD_COUNT_BYTES),
            ),
        ];
        let cull = resources.cull.bind_group(0, &cull_entries);
        crate::frame::runs(
            &self.batches,
            |_, batch| !batch.blended && resources.meshes.published(batch.mesh),
            &mut self.depth_runs,
        );
        crate::frame::runs(
            &self.batches,
            |_, batch| resources.meshes.published(batch.mesh),
            &mut self.color_runs,
        );
        let mut submission = Submission::new(device, "dome pick");
        submission.clear(self.arguments.buffer(), 0, argument_bytes);
        submission.clear(&self.statistics, 0, crate::statistics::REGION_BYTES);
        submission.clear(&self.lod_counts, 0, LOD_COUNT_BYTES);
        submission.dispatch(resources.cull, &cull, [instances.div_ceil(WORKGROUP), 1, 1]);
        submission.render(Pass::depth_only("pick depth", &self.depth), |render| {
            for run in &self.depth_runs {
                let pipeline = if run.two_sided {
                    resources.depth_two_sided
                } else {
                    resources.depth
                };
                render.draw(Draw::indirect(
                    pipeline,
                    &[
                        scene.clone(),
                        resources.tables[run.page as usize]
                            .clone()
                            .expect("a picked run names a page its tables hold"),
                        view.clone(),
                        resources.pool.clone(),
                    ],
                    resources.meshes.index_binding(),
                    self.arguments.buffer().binding(
                        u64::from(run.start) * ARGUMENT_BYTES,
                        u64::from(run.count) * ARGUMENT_BYTES,
                    ),
                    run.count,
                ));
            }
        });
        submission.render(
            Pass::new("pick", &self.target, CLEAR)
                .cleared(&self.info, CLEAR)
                .cleared(&self.world, CLEAR)
                .cleared(&self.geometry, CLEAR)
                .depth(&self.depth, DepthOps::KEEP),
            |render| {
                for run in &self.color_runs {
                    let pipeline = if run.two_sided {
                        &self.pipeline_two_sided
                    } else {
                        &self.pipeline
                    };
                    render.draw(Draw::indirect(
                        pipeline,
                        &[
                            scene.clone(),
                            resources.tables[run.page as usize]
                                .clone()
                                .expect("a picked run names a page its tables hold"),
                            view.clone(),
                            resources.pool.clone(),
                        ],
                        resources.meshes.index_binding(),
                        self.arguments.buffer().binding(
                            u64::from(run.start) * ARGUMENT_BYTES,
                            u64::from(run.count) * ARGUMENT_BYTES,
                        ),
                        run.count,
                    ));
                }
            },
        );
        let mut readback = match self.spare.take() {
            Some(held) => held,
            None => Readback::new(
                device,
                "dome pick readback",
                readback_slot(&self.target)
                    + readback_slot(&self.info)
                    + readback_slot(&self.world)
                    + readback_slot(&self.geometry)
                    + readback_slot(&self.depth),
            ),
        };
        readback.copy_textures(
            &mut submission,
            &[
                &self.target,
                &self.info,
                &self.world,
                &self.geometry,
                &self.depth,
            ],
        );
        let committed = submission
            .submit(queue)
            .map_err(|failure| submission_failure(device, SubmitPoint::Pick, failure))?;
        readback.commit(&committed);
        self.pending = Some(PickPending {
            readback,
            entities: self.entities.clone(),
            near: frame.camera.near,
            far: frame.camera.far,
            view: frame.view,
        });
        Ok(())
    }

    pub(crate) fn take(&mut self, device: &Device) -> Result<Option<PickOutcome>, RenderFailure> {
        let Some(pending) = self.pending.as_mut() else {
            return Ok(None);
        };
        let bytes = match pending.readback.take() {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(None),
            Err(failure) => {
                return Err(gpu_failure(device, SubmitPoint::Pick, failure));
            }
        };
        let held = self
            .pending
            .take()
            .expect("a pick waits in the slot it read");
        let target_slot = readback_slot(&self.target);
        let info_slot = readback_slot(&self.info);
        let world_slot = readback_slot(&self.world);
        let geometry_slot = readback_slot(&self.geometry);
        let info_at = target_slot as usize;
        let world_at = (target_slot + info_slot) as usize;
        let geometry_at = (target_slot + info_slot + world_slot) as usize;
        let depth_at = (target_slot + info_slot + world_slot + geometry_slot) as usize;
        let pixel: [u8; 4] = bytes[..4].try_into().expect("a pick reads one pixel");
        self.spare = Some(held.readback);
        if pixel[3] == 0 {
            return Ok(Some(PickOutcome::Miss));
        }
        let shift = crate::abi::PICK_BYTE_SHIFT;
        let order = u32::from(pixel[0])
            | (u32::from(pixel[1]) << shift)
            | (u32::from(pixel[2]) << (shift * 2));
        let Some(entity) = held.entities.get(order as usize).copied() else {
            return Ok(Some(PickOutcome::Miss));
        };
        let info: [u8; 4] = bytes[info_at..info_at + 4]
            .try_into()
            .expect("a pick reads one info pixel");
        let material = u32::from(info[0]) | (u32::from(info[1]) << 8) | (u32::from(info[2]) << 16);
        if material >= MATERIAL_LIMIT {
            return Err(message_failure(
                device,
                SubmitPoint::Pick,
                format!("a picked material {material} outruns the channels a pick holds"),
            ));
        }
        let face = if info[3] >= 128 {
            PickFace::Front
        } else {
            PickFace::Back
        };
        let depth_bytes: [u8; 4] = bytes[depth_at..depth_at + 4]
            .try_into()
            .expect("a pick reads one depth pixel");
        let ndc = f32::from_le_bytes(depth_bytes);
        if !(ndc.is_finite() && (0.0..=1.0).contains(&ndc)) {
            return Err(message_failure(
                device,
                SubmitPoint::Pick,
                format!("a picked depth {ndc} leaves its clip volume"),
            ));
        }
        let depth = held.near * held.far / (held.far - ndc * (held.far - held.near));
        let world = read_f32x4(&bytes[world_at..world_at + 16]);
        let geometry = read_f32x4(&bytes[geometry_at..geometry_at + 16]);
        let position = Vec3::new(world[0], world[1], world[2]);
        let uv = Vec2::new(world[3], geometry[3]);
        let normal = Vec3::new(geometry[0], geometry[1], geometry[2]);
        let finite3 =
            |value: Vec3| value.x.is_finite() && value.y.is_finite() && value.z.is_finite();
        if !finite3(position)
            || !uv.x.is_finite()
            || !uv.y.is_finite()
            || !finite3(normal)
            || normal.length_squared() <= f32::EPSILON
        {
            return Err(message_failure(
                device,
                SubmitPoint::Pick,
                format!(
                    "a picked surface holds the position {position:?}, normal {normal:?} and uv {uv:?}"
                ),
            ));
        }
        Ok(Some(PickOutcome::Hit {
            view: held.view,
            entity,
            material,
            depth,
            face,
            position,
            normal: normal.normalize(),
            uv,
        }))
    }
}

fn read_f32x4(bytes: &[u8]) -> [f32; 4] {
    let mut values = [0.0f32; 4];
    for (at, value) in values.iter_mut().enumerate() {
        let start = at * 4;
        *value = f32::from_le_bytes(
            bytes[start..start + 4]
                .try_into()
                .expect("a pick reads a four float texel"),
        );
    }
    values
}

fn readback_slot(texture: &Texture) -> u64 {
    texture
        .readback_bytes()
        .next_multiple_of(Texture::READBACK_ALIGNMENT)
}

fn zoomed(clip: Mat4, width: u32, height: u32, point: Vec2) -> Mat4 {
    let width = width as f32;
    let height = height as f32;
    let ndc_x = (point.x + 0.5) / width * 2.0 - 1.0;
    let ndc_y = 1.0 - (point.y + 0.5) / height * 2.0;
    let column = |held: Vec4| {
        Vec4::new(
            (held.x - held.w * ndc_x) * width,
            (held.y - held.w * ndc_y) * height,
            held.z,
            held.w,
        )
    };
    Mat4::from_cols(
        column(clip.col(0)),
        column(clip.col(1)),
        column(clip.col(2)),
        column(clip.col(3)),
    )
}

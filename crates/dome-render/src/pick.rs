use crate::abi::{ARGUMENT_WORDS, ViewRecord};
use crate::frame::{Batch, Run, record_of_view};
use crate::mesh::MeshLibrary;
use crate::program;
use crate::view::View;
use dome_ecs::Entity;
use dome_gpu::{
    BindGroup, BufferUsages, ColorTarget, Culling, DepthOps, Device, Draw, GpuBuffer,
    GraphicsPipeline, Pass, PipelineState, Queue, Readback, Resident, Submission, TableCapacity,
    Texture, TextureFormat, TextureUsages,
};
use dome_math::{Mat4, Vec2, Vec3, Vec4};
use std::mem::size_of;

const VIEW_BYTES: u64 = size_of::<ViewRecord>() as u64;
const ARGUMENT_BYTES: u64 = (ARGUMENT_WORDS * 4) as u64;
const TARGET_SIDE: u32 = 1;
const INSTANCE_BYTES: u64 = size_of::<crate::abi::InstanceRecord>() as u64;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
const ID_LIMIT: usize = 1 << 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Hit(Entity),
    Miss,
    Stale,
}

#[derive(Clone, Copy)]
pub(crate) struct PickFrame {
    pub(crate) clip: Mat4,
    pub(crate) palette_base: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) frame: u32,
}

pub(crate) struct PickResources<'a> {
    pub(crate) visible: &'a GpuBuffer,
    pub(crate) instances: &'a GpuBuffer,
    pub(crate) arguments: &'a GpuBuffer,
    pub(crate) meshes: &'a MeshLibrary,
    pub(crate) palette: dome_gpu::BufferBinding<'a>,
    pub(crate) materials: dome_gpu::BufferBinding<'a>,
    pub(crate) tables: &'a [Option<BindGroup>],
    pub(crate) pool: BindGroup,
    pub(crate) depth: &'a GraphicsPipeline,
    pub(crate) depth_two_sided: &'a GraphicsPipeline,
}

pub(crate) struct Picker {
    pipeline: GraphicsPipeline,
    pipeline_two_sided: GraphicsPipeline,
    view: GpuBuffer,
    target: Texture,
    depth: Texture,
    batches: Vec<Batch>,
    entities: Vec<Entity>,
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
}

impl Picker {
    pub(crate) fn new(device: &Device, tables: TableCapacity) -> Self {
        Self {
            pipeline: GraphicsPipeline::new(
                device,
                program::picking(tables),
                &[ColorTarget::opaque(TextureFormat::Rgba8Unorm)],
                PipelineState::COVERED.culled(Culling::Back),
            ),
            pipeline_two_sided: GraphicsPipeline::new(
                device,
                program::picking(tables),
                &[ColorTarget::opaque(TextureFormat::Rgba8Unorm)],
                PipelineState::COVERED,
            ),
            view: GpuBuffer::new(
                device,
                "dome pick view",
                VIEW_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            target: Texture::new(
                device,
                "dome pick target",
                TARGET_SIDE,
                TARGET_SIDE,
                1,
                TextureFormat::Rgba8Unorm,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            ),
            depth: Texture::new(
                device,
                "dome pick depth",
                TARGET_SIDE,
                TARGET_SIDE,
                1,
                TextureFormat::Depth32Float,
                TextureUsages::RENDER_ATTACHMENT,
            ),
            batches: Vec::new(),
            entities: Vec::new(),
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

    pub(crate) fn stage(&mut self, batches: &[Batch], entities: &[Entity]) {
        self.batches.clear();
        self.batches.extend_from_slice(batches);
        self.entities.clear();
        self.entities.extend_from_slice(entities);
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
    ) {
        assert!(
            point.x >= 0.0
                && point.y >= 0.0
                && point.x < frame.width as f32
                && point.y < frame.height as f32,
            "a pick of {point:?} leaves the {} by {} viewport",
            frame.width,
            frame.height,
        );
        assert!(
            self.entities.len() < ID_LIMIT,
            "a pick names {} instances where its channels hold {ID_LIMIT}",
            self.entities.len(),
        );
        if self.pending.is_some() {
            return;
        }
        let clip = zoomed(frame.clip, frame.width, frame.height, point);
        let record = record_of_view(
            &View::of(clip),
            self.entities.len() as u32,
            Vec3::ZERO,
            Vec3::Z,
            frame.palette_base,
            frame.frame,
        );
        self.view.write(queue, bytemuck::bytes_of(&record));
        let instances = resources
            .instances
            .binding(0, self.entities.len().max(1) as u64 * INSTANCE_BYTES);
        let scene = crate::batch::GeometryScene {
            palette: resources.palette,
            materials: resources.materials,
            instances,
        };
        let scene_entries = scene.entries();
        let layout = resources.depth.group_layout(0);
        let scene = self.scene_group.resolve(layout, &scene_entries, || {
            crate::batch::group(resources.depth, 0, &scene_entries)
        });
        let view_entries = crate::batch::view_entries(
            self.view.binding(0, VIEW_BYTES),
            resources.visible.binding(0, resources.visible.size()),
        );
        let layout = resources.depth.group_layout(2);
        let view = self.view_group.resolve(layout, &view_entries, || {
            crate::batch::group(resources.depth, 2, &view_entries)
        });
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
                    resources.arguments.binding(
                        u64::from(run.start) * ARGUMENT_BYTES,
                        u64::from(run.count) * ARGUMENT_BYTES,
                    ),
                    run.count,
                ));
            }
        });
        submission.render(
            Pass::new("pick", &self.target, CLEAR).depth(&self.depth, DepthOps::KEEP),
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
                        resources.arguments.binding(
                            u64::from(run.start) * ARGUMENT_BYTES,
                            u64::from(run.count) * ARGUMENT_BYTES,
                        ),
                        run.count,
                    ));
                }
            },
        );
        let mut readback = match self.spare.take() {
            Some(mut held) => {
                held.fit(self.target.readback_bytes());
                held
            }
            None => Readback::new(device, "dome pick readback", self.target.readback_bytes()),
        };
        readback.copy_texture(&mut submission, &self.target);
        let committed = submission
            .submit(queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
        readback.commit(&committed);
        self.pending = Some(PickPending {
            readback,
            entities: self.entities.clone(),
        });
    }

    pub(crate) fn take(&mut self) -> Option<Pick> {
        let pending = self.pending.as_mut()?;
        let bytes = pending
            .readback
            .take()
            .unwrap_or_else(|failure| panic!("{failure}"))?;
        let held = self
            .pending
            .take()
            .expect("a pick waits in the slot it read");
        let pixel: [u8; 4] = bytes[..4].try_into().expect("a pick reads one pixel");
        self.spare = Some(held.readback);
        if pixel[3] == 0 {
            return Some(Pick::Miss);
        }
        let shift = crate::abi::PICK_BYTE_SHIFT;
        let order = u32::from(pixel[0])
            | (u32::from(pixel[1]) << shift)
            | (u32::from(pixel[2]) << (shift * 2));
        Some(
            held.entities
                .get(order as usize)
                .copied()
                .map_or(Pick::Miss, Pick::Hit),
        )
    }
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

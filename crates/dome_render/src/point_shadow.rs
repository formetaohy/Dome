pub use crate::abi::POINT_SHADOW_SIDE;
use crate::abi::{ARGUMENT_WORDS, PointLightRecord, ViewRecord};
pub(crate) use crate::abi::{POINT_SHADOW_CASTERS, POINT_SHADOW_FACES};
use crate::arguments::{Arguments, write_runs};
use crate::frame::record_of_view;
use crate::growing::Growing;
use crate::shadow_view::ShadowViews;
use crate::view::View;
use dome_gpu::{
    AddressMode, BufferBinding, BufferUsages, CompareFunction, Device, FilterMode, GpuBuffer,
    MipFilter, Queue, Sampler, SamplerDesc, Texture, TextureFormat, TextureUsages, Viewport,
};
use dome_math::{Mat4, Vec3};
use std::mem::size_of;

pub(crate) const POINT_SHADOW_NONE: f32 = -1.0;

const VIEW_BYTES: u64 = size_of::<ViewRecord>() as u64;
const INDEX_BYTES: u64 = size_of::<u32>() as u64;
const ARGUMENT_BYTES: u64 = (ARGUMENT_WORDS * 4) as u64;
const WORD_BYTES: u64 = 4;
const WIDE: f32 = std::f32::consts::FRAC_PI_2;

const FACES: [(Vec3, Vec3); POINT_SHADOW_FACES as usize] = [
    (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
    (Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, -1.0)),
    (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, -1.0, 0.0)),
];

pub(crate) struct PointShadowFrame<'a> {
    pub(crate) casting: &'a [(u32, PointLightRecord)],
    pub(crate) adopted: &'a [u32],
    pub(crate) instances: u32,
    pub(crate) slots: u32,
    pub(crate) palette_base: u32,
    pub(crate) arguments: &'a Arguments,
    pub(crate) swept: &'a [(Vec3, f32)],
    pub(crate) lost: bool,
}

pub(crate) struct PointShadows {
    atlas: Texture,
    sampler: Sampler,
    views: GpuBuffer,
    visible: Growing,
    arguments: Growing,
    view_records: Vec<ViewRecord>,
    rows: u32,
    slots: u32,
    ids: u32,
    visible_span: u64,
    argument_span: u64,
    cells: Vec<u32>,
    cache: ShadowViews<Mat4>,
}

impl PointShadows {
    pub(crate) fn new(device: &Device) -> Self {
        let limit = device.limits().max_texture_dimension_2d;
        assert!(
            limit >= POINT_SHADOW_FACES * POINT_SHADOW_SIDE,
            "a point shadow atlas spans {} texels where the device holds {limit}",
            POINT_SHADOW_FACES * POINT_SHADOW_SIDE,
        );
        let rows = POINT_SHADOW_CASTERS.min(capacity(device));
        Self {
            atlas: atlas(device, rows),
            sampler: Sampler::new(
                device,
                SamplerDesc {
                    min_filter: FilterMode::Nearest,
                    mag_filter: FilterMode::Nearest,
                    mip_filter: MipFilter::Nearest,
                    address_mode_u: AddressMode::ClampToEdge,
                    address_mode_v: AddressMode::ClampToEdge,
                    compare: Some(CompareFunction::LessEqual),
                },
            ),
            views: GpuBuffer::new(
                device,
                "dome point shadow views",
                u64::from(rows) * u64::from(POINT_SHADOW_FACES) * VIEW_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            visible: Growing::new(device, "dome point shadow visible", BufferUsages::STORAGE),
            arguments: Growing::new(
                device,
                "dome point shadow arguments",
                BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
            ),
            view_records: Vec::new(),
            rows,
            slots: 0,
            ids: 0,
            visible_span: 0,
            argument_span: 0,
            cells: Vec::new(),
            cache: ShadowViews::new(),
        }
    }

    pub(crate) fn prepare(&mut self, device: &Device, queue: &Queue, frame: &PointShadowFrame<'_>) {
        let PointShadowFrame {
            casting,
            adopted,
            instances,
            slots,
            palette_base,
            arguments,
            swept,
            lost,
        } = *frame;
        self.slots = slots;
        self.ids = arguments.ids();
        self.cache.resize(cells_of(self.rows));
        self.cache.begin();
        if lost {
            self.cache.invalidate();
        }
        for slot in adopted {
            for face in 0..POINT_SHADOW_FACES {
                self.cache
                    .invalidate_at((slot * POINT_SHADOW_FACES + face) as usize);
            }
        }
        let alignment = device.binding_alignment().max(WORD_BYTES);
        self.visible_span = (u64::from(slots) * INDEX_BYTES).next_multiple_of(alignment);
        self.argument_span = (u64::from(self.ids) * ARGUMENT_BYTES).next_multiple_of(alignment);
        let cells = u64::from(self.rows) * u64::from(POINT_SHADOW_FACES);
        let laid = self.visible.fit(device, queue, cells * self.visible_span);
        let relaid = self
            .arguments
            .fit(device, queue, cells * self.argument_span);
        if laid || relaid {
            self.cache.invalidate();
        }
        self.view_records.clear();
        self.view_records.resize(
            cells as usize,
            record_of_view(&View::of(Mat4::IDENTITY), 0, Vec3::ZERO, Vec3::Z, 0),
        );
        self.cells.clear();
        for (slot, light) in casting {
            assert!(
                *slot < self.rows,
                "a point light shadows row {slot} of the {} the atlas holds",
                self.rows,
            );
            let near = light.shadow.z;
            let far = light.shadow.w;
            let eye = Vec3::new(light.position.x, light.position.y, light.position.z);
            let projection = Mat4::perspective(WIDE, 1.0, near, far);
            for (face, (forward, up)) in FACES.iter().enumerate() {
                let clip = projection * Mat4::look_at(eye, eye + *forward, *up);
                let cell = *slot * POINT_SHADOW_FACES + face as u32;
                let record = record_of_view(
                    &View::of(clip),
                    instances,
                    Vec3::ZERO,
                    Vec3::Z,
                    palette_base,
                );
                self.view_records[cell as usize] = record;
                self.cache.plan(cell as usize, clip, clip, swept);
                self.cells.push(cell);
            }
        }
        self.views
            .write(queue, bytemuck::cast_slice(&self.view_records));
        for cell in 0..cells {
            write_runs(
                queue,
                self.arguments.buffer(),
                cell * self.argument_span,
                arguments,
            );
        }
        for index in 0..self.cells.len() {
            let cell = self.cells[index];
            if !self.cache.dirty(cell as usize) {
                continue;
            }
            self.arguments.buffer().write_at(
                queue,
                u64::from(cell) * self.argument_span,
                bytemuck::cast_slice(arguments.words()),
            );
        }
    }

    pub(crate) fn atlas(&self) -> &Texture {
        &self.atlas
    }

    pub(crate) fn sampler(&self) -> &Sampler {
        &self.sampler
    }

    pub(crate) fn rows(&self) -> u32 {
        self.rows
    }

    pub(crate) fn cells(&self) -> &[u32] {
        &self.cells
    }

    pub(crate) fn dirty(&self, cell: u32) -> bool {
        self.cache.dirty(cell as usize)
    }

    pub(crate) fn redrawn(&mut self, cell: u32) {
        self.cache.redraw(cell as usize);
    }

    pub(crate) fn redraws(&self) -> u32 {
        self.cache.redrawn()
    }

    pub(crate) fn view(&self, cell: u32) -> BufferBinding<'_> {
        self.views.binding(u64::from(cell) * VIEW_BYTES, VIEW_BYTES)
    }

    pub(crate) fn visible_view(&self, cell: u32) -> BufferBinding<'_> {
        self.visible.buffer().binding(
            u64::from(cell) * self.visible_span,
            u64::from(self.slots).max(1) * INDEX_BYTES,
        )
    }

    pub(crate) fn argument_view(&self, cell: u32) -> BufferBinding<'_> {
        self.arguments.buffer().binding(
            u64::from(cell) * self.argument_span,
            (u64::from(self.ids).max(1) * ARGUMENT_BYTES).min(self.argument_span),
        )
    }

    pub(crate) fn arguments(&self, cell: u32, batch: u32) -> BufferBinding<'_> {
        self.arguments.buffer().binding(
            u64::from(cell) * self.argument_span + u64::from(batch) * ARGUMENT_BYTES,
            ARGUMENT_BYTES,
        )
    }

    pub(crate) fn viewport(&self, cell: u32) -> Viewport {
        let slot = cell / POINT_SHADOW_FACES;
        let face = cell % POINT_SHADOW_FACES;
        Viewport::new(
            (face * POINT_SHADOW_SIDE) as f32,
            (slot * POINT_SHADOW_SIDE) as f32,
            POINT_SHADOW_SIDE as f32,
            POINT_SHADOW_SIDE as f32,
        )
    }
}

fn cells_of(rows: u32) -> usize {
    (rows * POINT_SHADOW_FACES) as usize
}

fn atlas(device: &Device, rows: u32) -> Texture {
    let width = POINT_SHADOW_FACES * POINT_SHADOW_SIDE;
    let height = rows * POINT_SHADOW_SIDE;
    Texture::new(
        device,
        "dome point shadows",
        width,
        height,
        1,
        TextureFormat::Depth32Float,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
    )
}

pub(crate) fn capacity(device: &Device) -> u32 {
    (device.limits().max_texture_dimension_2d / POINT_SHADOW_SIDE).max(1)
}

const _: () = assert!(
    POINT_SHADOW_SIDE.is_multiple_of(2),
    "a point shadow face holds whole texel pairs",
);

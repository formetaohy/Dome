pub use crate::abi::POINT_SHADOW_SIDE;
use crate::abi::{ARGUMENT_WORDS, CubeFacesRecord, PointLightRecord, ViewRecord};
pub(crate) use crate::abi::{POINT_SHADOW_CASTERS, POINT_SHADOW_FACES};
use crate::frame::record_of_view;
use crate::growing::Growing;
use crate::shadow_view::{Due, ShadowPlan, ShadowViews};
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
    pub(crate) ids: u32,
    pub(crate) swept: &'a [(Vec3, f32)],
    pub(crate) lost: bool,
}

pub(crate) struct PointShadows {
    atlas: Texture,
    sampler: Sampler,
    views: GpuBuffer,
    visible: Growing,
    arguments: Growing,
    faces: GpuBuffer,
    view_records: Vec<ViewRecord>,
    rows: u32,
    slots: u32,
    ids: u32,
    visible_span: u64,
    argument_span: u64,
    cells: Vec<u32>,
    places: Vec<u32>,
    cache: ShadowViews<Mat4>,
    due: Vec<Due>,
    adopted: Vec<bool>,
    redrawn_at: Vec<u64>,
    claimed: Vec<bool>,
    deferred: Vec<(u64, u32)>,
    rows_due: Vec<(u64, usize)>,
    claimed_rows: Vec<u32>,
    reach: Vec<(Vec3, f32)>,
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
            faces: GpuBuffer::new(
                device,
                "dome point shadow faces",
                size_of::<CubeFacesRecord>() as u64,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            rows,
            slots: 0,
            ids: 0,
            visible_span: 0,
            argument_span: 0,
            cells: Vec::new(),
            places: Vec::new(),
            cache: ShadowViews::new(),
            due: Vec::new(),
            adopted: vec![false; rows as usize],
            redrawn_at: Vec::new(),
            claimed: Vec::new(),
            deferred: Vec::new(),
            rows_due: Vec::new(),
            claimed_rows: Vec::new(),
            reach: Vec::new(),
        }
    }

    pub(crate) fn prepare(&mut self, device: &Device, queue: &Queue, frame: &PointShadowFrame<'_>) {
        let PointShadowFrame {
            casting,
            adopted,
            instances,
            slots,
            palette_base,
            ids,
            swept,
            lost,
        } = *frame;
        self.slots = slots;
        self.ids = ids;
        self.cache.resize(cells_of(self.rows));
        let cells = cells_of(self.rows);
        self.due.clear();
        self.due.resize(cells, Due::Clean);
        self.claimed.clear();
        self.claimed.resize(cells, false);
        self.redrawn_at.resize(cells, 0);
        self.adopted.clear();
        self.adopted.resize(self.rows as usize, false);
        for slot in adopted {
            self.adopted[*slot as usize] = true;
        }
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
        self.argument_span =
            (u64::from(self.ids.max(1)) * ARGUMENT_BYTES).next_multiple_of(alignment);
        let laid = self
            .visible
            .fit(device, queue, cells as u64 * self.visible_span);
        let relaid = self
            .arguments
            .fit(device, queue, cells as u64 * self.argument_span);
        if laid || relaid {
            self.cache.invalidate();
        }
        self.view_records.clear();
        self.view_records.resize(
            cells,
            record_of_view(&View::of(Mat4::IDENTITY), 0, Vec3::ZERO, Vec3::Z, 0),
        );
        self.cells.clear();
        self.places.clear();
        self.places.resize(cells, 0);
        for (slot, light) in casting {
            assert!(
                *slot < self.rows,
                "a point light shadows row {slot} of the {} the atlas holds",
                self.rows,
            );
            let near = light.shadow.z;
            let far = light.shadow.w;
            let eye = Vec3::new(light.position.x, light.position.y, light.position.z);
            self.reach.clear();
            self.reach.extend(
                swept
                    .iter()
                    .copied()
                    .filter(|(center, radius)| center.distance(eye) <= far + radius),
            );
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
                self.due[cell as usize] = self.cache.plan(cell as usize, clip, clip, &self.reach);
                self.places[cell as usize] = self.cells.len() as u32;
                self.cells.push(cell);
            }
        }
        self.views
            .write(queue, bytemuck::cast_slice(&self.view_records));
        self.faces.write(
            queue,
            bytemuck::bytes_of(&CubeFacesRecord {
                argument_words: (self.argument_span / WORD_BYTES) as u32,
                slot_words: (self.visible_span / WORD_BYTES) as u32,
            }),
        );
    }

    pub(crate) fn schedule(&mut self, plan: &mut ShadowPlan, budget: u32) {
        self.claimed.fill(false);
        self.deferred.clear();
        self.rows_due.clear();
        let mut left = budget;
        for index in 0..self.cells.len() {
            let cell = self.cells[index];
            let row = (cell / POINT_SHADOW_FACES) as usize;
            let due = self.due[cell as usize];
            if due == Due::Clean {
                continue;
            }
            if self.redrawn_at[cell as usize] == 0 || self.adopted[row] {
                self.claimed[cell as usize] = true;
                plan.mark_cell(index);
                continue;
            }
            match due {
                Due::Pose => {
                    if self.rows_due.iter().any(|(_, held)| *held == row) {
                        continue;
                    }
                    let oldest = self.oldest_of(row);
                    self.rows_due.push((oldest, row));
                }
                Due::Casters | Due::Clean => {
                    self.deferred
                        .push((self.redrawn_at[cell as usize], index as u32));
                }
            }
        }
        let mut rows = std::mem::take(&mut self.rows_due);
        rows.sort_unstable();
        for (_, row) in rows.drain(..) {
            if left < POINT_SHADOW_FACES {
                continue;
            }
            let mut claimed = 0;
            for face in 0..POINT_SHADOW_FACES as usize {
                let cell = row * POINT_SHADOW_FACES as usize + face;
                if self.claimed[cell] {
                    continue;
                }
                self.claimed[cell] = true;
                plan.mark_cell(self.places[cell] as usize);
                claimed += 1;
            }
            left -= claimed;
        }
        self.rows_due = rows;
        let mut deferred = std::mem::take(&mut self.deferred);
        deferred.sort_unstable();
        for (_, index) in deferred.drain(..) {
            if left == 0 {
                break;
            }
            let cell = self.cells[index as usize] as usize;
            if self.claimed[cell] {
                continue;
            }
            self.claimed[cell] = true;
            plan.mark_cell(index as usize);
            left -= 1;
        }
        self.deferred = deferred;
        self.claimed_rows.clear();
        self.claimed_rows.extend(
            self.claimed
                .iter()
                .enumerate()
                .filter(|(_, held)| **held)
                .map(|(cell, _)| (cell / POINT_SHADOW_FACES as usize) as u32),
        );
        self.claimed_rows.dedup();
    }

    fn oldest_of(&self, row: usize) -> u64 {
        let base = row * POINT_SHADOW_FACES as usize;
        let span = &self.redrawn_at[base..base + POINT_SHADOW_FACES as usize];
        span.iter().copied().min().unwrap_or(0)
    }

    pub(crate) fn arguments_buffer(&self) -> &GpuBuffer {
        self.arguments.buffer()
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

    pub(crate) fn claimed_rows(&self) -> &[u32] {
        &self.claimed_rows
    }

    fn face_count() -> u64 {
        u64::from(POINT_SHADOW_FACES)
    }

    pub(crate) fn faces(&self) -> BufferBinding<'_> {
        self.faces.binding(0, size_of::<CubeFacesRecord>() as u64)
    }

    pub(crate) fn cube_views(&self, row: u32) -> BufferBinding<'_> {
        let span = Self::face_count() * VIEW_BYTES;
        self.views.binding(u64::from(row) * span, span)
    }

    pub(crate) fn cube_visible(&self, row: u32) -> BufferBinding<'_> {
        let span = Self::face_count() * self.visible_span;
        self.visible.buffer().binding(u64::from(row) * span, span)
    }

    pub(crate) fn cube_arguments(&self, row: u32) -> BufferBinding<'_> {
        let span = Self::face_count() * self.argument_span;
        self.arguments.buffer().binding(u64::from(row) * span, span)
    }

    pub(crate) fn row_arguments_offset(&self, row: u32) -> u64 {
        u64::from(row) * Self::face_count() * self.argument_span
    }

    pub(crate) fn row_arguments_bytes(&self) -> u64 {
        Self::face_count() * self.argument_span
    }

    pub(crate) fn redrawn(&mut self, cell: u32, frame: u64) {
        self.cache.redraw(cell as usize);
        self.redrawn_at[cell as usize] = frame;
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

const _: () = assert!(
    crate::abi::POINT_SHADOW_REDRAWS >= POINT_SHADOW_FACES,
    "a point shadow budget redraws every face of the light it refreshes",
);

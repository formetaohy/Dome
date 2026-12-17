use super::*;
use crate::abi::{
    CAPTURE_SLOTS, GRACE_DISPLAY_SMOOTHING, MAX_VIEWS, PAGE_TEXELS, POINT_PAGE_BASE, POINT_PAGES_X,
    POINT_SHADOW_CASTERS, POINT_SHADOW_FACES, POINT_SHADOW_SIDE, POINT_SLOT_PAGES, POOL_SIZE,
    PROBE_PAGES_X, PointLightRecord, SHADOW_CASCADES,
};
use crate::frame::record_of_view;
use crate::instances::Instances;
use crate::shadow::{CASCADE_PAGE_STRIDE, Cascade, CascadeKey};
use crate::view::View;
use dome_gpu::{
    BufferBinding, BufferUsages, Device, GpuBuffer, Queue, Texture, TextureFormat, TextureUsages,
};
use dome_math::{Mat4, Quat, Vec3, Vec4};
use std::collections::HashMap;

pub(crate) const POINT_SHADOW_NONE: f32 = -1.0;
pub(crate) const POINT_BASE: usize = POINT_PAGE_BASE as usize;
pub(crate) const POINT_PAGES_PER_FACE: usize = (POINT_PAGES_X * POINT_PAGES_X) as usize;
pub(crate) const POINT_SLOT_PAGE_COUNT: usize = POINT_SLOT_PAGES as usize;
pub(crate) const PROBE_BASE: usize = POINT_BASE + POINT_SLOTS * POINT_SLOT_PAGE_COUNT;
pub(crate) const PROBE_PAGES_PER_SLOT: usize = (PROBE_PAGES_X * PROBE_PAGES_X) as usize;
pub(crate) const PROBE_SLOTS: usize = CAPTURE_SLOTS as usize;
pub(crate) const POINT_SLOTS: usize = POINT_SHADOW_CASTERS as usize;

pub(crate) const POOL_PAGES: u32 = (POOL_SIZE / PAGE_TEXELS) * (POOL_SIZE / PAGE_TEXELS);
pub(crate) const SHADOW_BATCH: usize = 8;
pub(crate) const CASCADE_VIEWS: usize = SHADOW_CASCADES as usize * MAX_VIEWS as usize;
const TOTAL_VPAGES: usize = PROBE_BASE + PROBE_SLOTS * PROBE_PAGES_PER_SLOT;
const PAGE_VIEWS: usize = TOTAL_VPAGES + PROBE_PAGES_PER_SLOT;
const VIEW_BYTES: u64 = std::mem::size_of::<ViewRecord>() as u64;
const WIDE: f32 = std::f32::consts::FRAC_PI_2;
const DEFAULT_GRACE_FRAMES: u8 = 1;
const MAX_GRACE_BONUS: u8 = 3;

const FACES: [(Vec3, Vec3); POINT_SHADOW_FACES as usize] = [
    (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)),
    (Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, -1.0)),
    (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, -1.0, 0.0)),
];

pub(crate) fn point_generation(record: &PointLightRecord) -> u32 {
    let quantize = |held: f32| (held * 64.0).round() as i32 as u32;
    let mut hash = quantize(record.position.x) ^ quantize(record.position.y).rotate_left(8);
    hash ^= quantize(record.position.z).rotate_left(16);
    hash ^= record.position.w.to_bits().rotate_left(24);
    if record.spot.w >= 0.0 {
        hash ^= quantize(record.spot.x).rotate_left(5);
        hash ^= quantize(record.spot.y).rotate_left(13);
        hash ^= quantize(record.spot.z).rotate_left(21);
        hash ^= record.spot.w.to_bits().rotate_left(28);
        hash ^= record.radiance.w.to_bits().rotate_left(9);
    }
    let folded = (hash ^ (hash >> 16)) & 0xFFFF;
    if folded == 0 { 1 } else { folded }
}

pub(crate) fn point_base(slot: u32) -> u32 {
    POINT_PAGE_BASE + slot * POINT_SLOT_PAGES
}

pub(crate) fn probe_base(slot: u32) -> u32 {
    PROBE_BASE as u32 + slot * PROBE_PAGES_PER_SLOT_U32
}

pub(crate) fn probe_generation(key: &CascadeKey) -> u32 {
    let mut hash = 0u32;
    for axis in 0..3u32 {
        hash ^= (key.direction[axis as usize] as u32).rotate_left(axis * 7);
        hash ^= (key.cells[axis as usize] as u32).rotate_left(axis * 11 + 3);
    }
    hash ^= (key.radius_log2 as u32).rotate_left(21);
    hash ^= key.side.rotate_left(27);
    let folded = (hash ^ (hash >> 16)) & 0xFFFF;
    if folded == 0 { 1 } else { folded }
}

const PROBE_PAGES_PER_SLOT_U32: u32 = PROBE_PAGES_X * PROBE_PAGES_X;

const _: () = assert!(
    POINT_PAGE_BASE == CASCADE_PAGE_STRIDE * SHADOW_CASCADES * MAX_VIEWS,
    "point pages follow the cascade pages of every view in the shared pool",
);
const _: () = assert!(
    POINT_SHADOW_SIDE == POINT_PAGES_X * PAGE_TEXELS,
    "a point shadow face splits into whole pool pages",
);

pub(crate) struct ShadowPrepare<'a> {
    pub(crate) cascades: &'a [[Cascade; 4]],
    pub(crate) points: &'a [(u32, PointLightRecord)],
    pub(crate) instances: &'a Instances,
    pub(crate) swept: &'a [(Vec3, f32)],
    pub(crate) palette_base: u32,
    pub(crate) total: u32,
    pub(crate) lost: bool,
    pub(crate) frame: u32,
}

pub(crate) struct ProbePrepare<'a> {
    pub(crate) slot: u32,
    pub(crate) cascade: &'a Cascade,
    pub(crate) statistics: u32,
    pub(crate) palette_base: u32,
    pub(crate) total: u32,
    pub(crate) frame: u32,
}

pub(crate) struct PageTask {
    pub(crate) phys: u32,
    pub(crate) statistics: u32,
    pub(crate) view: ViewRecord,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct BlurBounds {
    pub origin: [u32; 2],
    pub extent: [u32; 2],
    pub left: [i32; 2],
    pub right: [i32; 2],
    pub up: [i32; 2],
    pub down: [i32; 2],
}

pub(crate) const BLUR_BOUND_STRIDE: u64 = 256;

fn locate(
    vpage: usize,
    cascade_pages: &[u32],
    cascade_gens: &[u32],
    point_gens: &[u32],
    probe_gens: &[u32],
) -> Option<(usize, u32, u32, u32, u32)> {
    if vpage < POINT_BASE {
        let at = vpage / CASCADE_PAGE_STRIDE as usize;
        let pages = cascade_pages.get(at).copied().filter(|held| *held > 0)?;
        let local = (vpage % CASCADE_PAGE_STRIDE as usize) as u32;
        if local >= pages * pages {
            return None;
        }
        return Some((
            at * CASCADE_PAGE_STRIDE as usize,
            pages,
            local % pages,
            local / pages,
            cascade_gens.get(at).copied().unwrap_or(0),
        ));
    }
    if vpage < PROBE_BASE {
        let relative = vpage - POINT_BASE;
        let slot = relative / POINT_SLOT_PAGE_COUNT;
        let within = relative % POINT_SLOT_PAGE_COUNT;
        let face = within / POINT_PAGES_PER_FACE;
        let cell = (within % POINT_PAGES_PER_FACE) as u32;
        return Some((
            POINT_BASE + slot * POINT_SLOT_PAGE_COUNT + face * POINT_PAGES_PER_FACE,
            POINT_PAGES_X,
            cell % POINT_PAGES_X,
            cell / POINT_PAGES_X,
            point_gens.get(slot).copied().unwrap_or(0),
        ));
    }
    let relative = vpage - PROBE_BASE;
    let slot = relative / PROBE_PAGES_PER_SLOT;
    let cell = (relative % PROBE_PAGES_PER_SLOT) as u32;
    Some((
        PROBE_BASE + slot * PROBE_PAGES_PER_SLOT,
        PROBE_PAGES_X,
        cell % PROBE_PAGES_X,
        cell / PROBE_PAGES_X,
        probe_gens.get(slot).copied().unwrap_or(0),
    ))
}

fn neighbors_of(
    table: &[u32],
    vpage: usize,
    cascade_pages: &[u32],
    cascade_gens: &[u32],
    point_gens: &[u32],
    probe_gens: &[u32],
) -> ([i32; 2], [i32; 2], [i32; 2], [i32; 2]) {
    let Some((base, pages_x, px, py, generation)) =
        locate(vpage, cascade_pages, cascade_gens, point_gens, probe_gens)
    else {
        return ([-1, -1], [-1, -1], [-1, -1], [-1, -1]);
    };
    let pool_x = (POOL_SIZE / PAGE_TEXELS) as i64;
    let origin_of = |x: i64, y: i64| -> [i32; 2] {
        if x < 0 || y < 0 || x >= i64::from(pages_x) || y >= i64::from(pages_x) {
            return [-1, -1];
        }
        let entry = table[base + (y as usize) * pages_x as usize + x as usize];
        let phys_plus = entry & 0xFFFF;
        if phys_plus == 0 || (entry >> 16) != (generation & 0xFFFF) {
            return [-1, -1];
        }
        let phys = i64::from(phys_plus - 1);
        [
            ((phys % pool_x) * i64::from(PAGE_TEXELS)) as i32,
            ((phys / pool_x) * i64::from(PAGE_TEXELS)) as i32,
        ]
    };
    let (px, py) = (i64::from(px), i64::from(py));
    (
        origin_of(px - 1, py),
        origin_of(px + 1, py),
        origin_of(px, py - 1),
        origin_of(px, py + 1),
    )
}

pub(crate) struct VirtualShadows {
    depth: Texture,
    moments_a: Texture,
    moments_b: Texture,
    table_buffer: GpuBuffer,
    page_views: GpuBuffer,
    table: Vec<u32>,
    reverse: Vec<i32>,
    ring: u32,
    gens: [u32; CASCADE_VIEWS],
    cascade_pages: [u32; CASCADE_VIEWS],
    point_gens: Vec<u32>,
    probe_gens: Vec<u32>,
    prev_keys: [Option<CascadeKey>; CASCADE_VIEWS],
    view_keys: [Option<CascadeKey>; CASCADE_VIEWS],
    frame_slots: HashMap<CascadeKey, usize>,
    next_slot: usize,
    demanded: Vec<bool>,
    idle: Vec<u8>,
    jitter: Vec<u8>,
    cascade_grace: u8,
    point_grace: u8,
    dirty: Vec<bool>,
    tasks: Vec<PageTask>,
    probe_tasks: Vec<PageTask>,
}

impl VirtualShadows {
    pub(crate) fn new(device: &Device) -> Self {
        let moments = |label| {
            Texture::new(
                device,
                label,
                POOL_SIZE,
                POOL_SIZE,
                1,
                TextureFormat::Rg32Float,
                TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
            )
        };
        Self {
            depth: Texture::new(
                device,
                "dome shadow pool depth",
                POOL_SIZE,
                POOL_SIZE,
                1,
                TextureFormat::Depth32Float,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            ),
            moments_a: moments("dome shadow moments a"),
            moments_b: moments("dome shadow moments b"),
            table_buffer: GpuBuffer::new(
                device,
                "dome shadow pages",
                TOTAL_VPAGES as u64 * 4,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            page_views: GpuBuffer::new(
                device,
                "dome shadow page views",
                PAGE_VIEWS as u64 * VIEW_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            table: vec![0; TOTAL_VPAGES],
            reverse: vec![-1; POOL_PAGES as usize],
            ring: 0,
            gens: [1; CASCADE_VIEWS],
            cascade_pages: [0; CASCADE_VIEWS],
            point_gens: vec![0; POINT_SLOTS],
            probe_gens: vec![0; PROBE_SLOTS],
            prev_keys: [None; CASCADE_VIEWS],
            view_keys: [None; CASCADE_VIEWS],
            frame_slots: HashMap::new(),
            next_slot: 0,
            demanded: vec![false; TOTAL_VPAGES],
            idle: vec![0; TOTAL_VPAGES],
            jitter: vec![0; TOTAL_VPAGES],
            cascade_grace: DEFAULT_GRACE_FRAMES,
            point_grace: DEFAULT_GRACE_FRAMES,
            dirty: vec![false; TOTAL_VPAGES],
            tasks: Vec::new(),
            probe_tasks: Vec::new(),
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.frame_slots.clear();
        self.next_slot = 0;
    }

    pub(crate) fn note_cascades(&mut self, view: usize, cascades: &mut [Cascade; 4]) {
        assert!(view < MAX_VIEWS as usize, "a shadow view names view {view}");
        for (at, cascade) in cascades.iter_mut().enumerate() {
            let key = cascade.key;
            let slot = match self.frame_slots.get(&key).copied() {
                Some(slot) => slot,
                None => {
                    let slot = self.next_slot;
                    assert!(
                        slot < CASCADE_VIEWS,
                        "a frame shares {} cascade volumes across its views where the pool holds {CASCADE_VIEWS}",
                        slot + 1,
                    );
                    self.next_slot += 1;
                    self.frame_slots.insert(key, slot);
                    slot
                }
            };
            if self.prev_keys[slot] != Some(key) {
                let next = (self.gens[slot] & 0xFFFF).wrapping_add(1);
                self.gens[slot] = if next == 0 { 1 } else { next };
                self.prev_keys[slot] = Some(key);
            }
            cascade.base = slot as u32 * CASCADE_PAGE_STRIDE;
            cascade.generation = self.gens[slot];
            self.view_keys[view * SHADOW_CASCADES as usize + at] = Some(key);
        }
    }

    pub(crate) fn grace_ranges(&self) -> (u32, u32) {
        (
            grace_max(self.cascade_grace, &self.jitter[0..POINT_BASE]),
            grace_max(self.point_grace, &self.jitter[POINT_BASE..PROBE_BASE]),
        )
    }

    pub(crate) fn set_grace(&mut self, grace: u8) {
        self.cascade_grace = grace;
        self.point_grace = grace;
    }

    pub(crate) fn set_cascade_grace(&mut self, grace: u8) {
        self.cascade_grace = grace;
    }

    pub(crate) fn set_point_grace(&mut self, grace: u8) {
        self.point_grace = grace;
    }

    pub(crate) fn cascade_key(&self, view: usize, at: usize) -> Option<CascadeKey> {
        self.view_keys
            .get(view * SHADOW_CASCADES as usize + at)
            .copied()
            .flatten()
    }

    #[cfg(test)]
    pub(crate) fn active_slots(&self) -> usize {
        self.frame_slots.len()
    }

    pub(crate) fn prepare(&mut self, queue: &Queue, frame: ShadowPrepare<'_>) {
        let ShadowPrepare {
            cascades,
            points,
            instances,
            swept,
            palette_base,
            total,
            lost,
            frame,
        } = frame;
        if lost {
            self.table.iter_mut().for_each(|entry| *entry = 0);
            self.reverse.iter_mut().for_each(|entry| *entry = -1);
            self.idle.iter_mut().for_each(|held| *held = 0);
            self.jitter.iter_mut().for_each(|held| *held = 0);
            self.ring = 0;
        }
        self.demanded.iter_mut().for_each(|held| *held = false);
        self.dirty.iter_mut().for_each(|held| *held = false);
        for slot in instances.slots() {
            let Some(bounds) = slot.bounds else {
                continue;
            };
            for cascades in cascades.iter().take(MAX_VIEWS as usize) {
                for cascade in cascades.iter() {
                    if let Some(rect) = project(cascade, bounds) {
                        let slot = cascade.base as usize / CASCADE_PAGE_STRIDE as usize;
                        mark(&mut self.demanded, slot, cascade.pages_x, rect);
                    }
                }
            }
        }
        for &(center, radius) in swept {
            for cascades in cascades.iter().take(MAX_VIEWS as usize) {
                for cascade in cascades.iter() {
                    if let Some(rect) = project(cascade, (center, radius)) {
                        let slot = cascade.base as usize / CASCADE_PAGE_STRIDE as usize;
                        mark(&mut self.dirty, slot, cascade.pages_x, rect);
                    }
                }
            }
        }
        let point_faces: Vec<Vec<(usize, Mat4, Vec3)>> = points
            .iter()
            .map(|(_, record)| {
                let near = record.shadow.z;
                let far = record.shadow.w;
                let eye = Vec3::new(record.position.x, record.position.y, record.position.z);
                if record.spot.w >= 0.0 {
                    let forward = Vec3::new(record.spot.x, record.spot.y, record.spot.z);
                    let up = Vec3::new(record.spot_up.x, record.spot_up.y, record.spot_up.z);
                    let outer = record.spot.w.clamp(-1.0, 1.0).acos();
                    let projection = Mat4::perspective(2.0 * outer, 1.0, near, far);
                    return vec![(
                        0,
                        projection * Mat4::look_at(eye, eye + forward, up),
                        forward,
                    )];
                }
                let projection = Mat4::perspective(WIDE, 1.0, near, far);
                FACES
                    .iter()
                    .enumerate()
                    .map(|(face, (forward, up))| {
                        (
                            face * POINT_PAGES_PER_FACE,
                            projection * Mat4::look_at(eye, eye + *forward, *up),
                            *forward,
                        )
                    })
                    .collect()
            })
            .collect();
        for (at, (slot, record)) in points.iter().enumerate() {
            let eye = Vec3::new(record.position.x, record.position.y, record.position.z);
            let far = record.shadow.w;
            let face_base = POINT_BASE + *slot as usize * POINT_SLOT_PAGE_COUNT;
            for (offset, clip, forward) in &point_faces[at] {
                let base = face_base + *offset;
                for instance in instances.slots() {
                    let Some(bounds) = instance.bounds else {
                        continue;
                    };
                    if let Some(rect) = project_face(*clip, eye, *forward, far, bounds) {
                        mark_at(&mut self.demanded, base, POINT_PAGES_X, rect);
                    }
                }
                for &(center, radius) in swept {
                    if let Some(rect) = project_face(*clip, eye, *forward, far, (center, radius)) {
                        mark_at(&mut self.dirty, base, POINT_PAGES_X, rect);
                    }
                }
            }
        }
        invalidate_undemanded(
            &mut self.table,
            &mut self.reverse,
            &self.demanded,
            &mut self.idle,
            &mut self.jitter,
            self.cascade_grace,
            0..POINT_BASE,
        );
        invalidate_undemanded(
            &mut self.table,
            &mut self.reverse,
            &self.demanded,
            &mut self.idle,
            &mut self.jitter,
            self.point_grace,
            POINT_BASE..PROBE_BASE,
        );
        self.tasks.clear();
        let mut seen = [false; CASCADE_VIEWS];
        for cascades in cascades.iter().take(MAX_VIEWS as usize) {
            for (at, cascade) in cascades.iter().enumerate() {
                let slot = cascade.base as usize / CASCADE_PAGE_STRIDE as usize;
                if seen[slot] {
                    continue;
                }
                seen[slot] = true;
                self.cascade_pages[slot] = cascade.pages_x;
                let generation = cascade.generation & 0xFFFF;
                for py in 0..cascade.pages_x {
                    for px in 0..cascade.pages_x {
                        let vpage = slot * CASCADE_PAGE_STRIDE as usize
                            + (py * cascade.pages_x + px) as usize;
                        if !self.demanded[vpage] {
                            continue;
                        }
                        let entry = self.table[vpage];
                        let valid = entry & 0xFFFF != 0 && (entry >> 16) == generation;
                        let phys = if valid {
                            (entry & 0xFFFF) - 1
                        } else {
                            self.alloc(vpage, generation)
                        };
                        if !valid || self.dirty[vpage] {
                            self.tasks.push(PageTask {
                                phys,
                                statistics: STATISTICS_CASCADE + at as u32,
                                view: record_of_view(
                                    &View::of(squeezed(cascade.clip, px, py, cascade.pages_x)),
                                    total,
                                    Vec3::ZERO,
                                    Vec3::Z,
                                    palette_base,
                                    frame,
                                ),
                            });
                        }
                    }
                }
            }
        }
        for (at, (slot, record)) in points.iter().enumerate() {
            let generation = point_generation(record);
            self.point_gens[*slot as usize] = generation;
            let face_base = POINT_BASE + *slot as usize * POINT_SLOT_PAGE_COUNT;
            for (offset, face_clip, _) in &point_faces[at] {
                for py in 0..POINT_PAGES_X {
                    for px in 0..POINT_PAGES_X {
                        let vpage = face_base + *offset + (py * POINT_PAGES_X + px) as usize;
                        if !self.demanded[vpage] {
                            continue;
                        }
                        let entry = self.table[vpage];
                        let valid = entry & 0xFFFF != 0 && (entry >> 16) == generation;
                        let phys = if valid {
                            (entry & 0xFFFF) - 1
                        } else {
                            self.alloc(vpage, generation)
                        };
                        if !valid || self.dirty[vpage] {
                            self.tasks.push(PageTask {
                                phys,
                                statistics: STATISTICS_CELL + slot,
                                view: record_of_view(
                                    &View::of(squeezed(*face_clip, px, py, POINT_PAGES_X)),
                                    total,
                                    Vec3::ZERO,
                                    Vec3::Z,
                                    palette_base,
                                    frame,
                                ),
                            });
                        }
                    }
                }
            }
        }
        self.table_buffer
            .write(queue, bytemuck::cast_slice(&self.table));
        let views: Vec<ViewRecord> = self.tasks.iter().map(|task| task.view).collect();
        assert!(
            views.len() <= TOTAL_VPAGES,
            "a frame schedules {} shadow views where its page view buffer holds {TOTAL_VPAGES}",
            views.len(),
        );
        if !views.is_empty() {
            self.page_views
                .write_at(queue, 0, bytemuck::cast_slice(&views));
        }
    }

    fn alloc(&mut self, vpage: usize, generation: u32) -> u32 {
        let phys = self.ring % POOL_PAGES;
        self.ring = self.ring.wrapping_add(1);
        let old = self.reverse[phys as usize];
        if old >= 0 && old as usize != vpage {
            self.table[old as usize] = 0;
        }
        self.reverse[phys as usize] = vpage as i32;
        self.table[vpage] = (generation << 16) | (phys + 1);
        phys
    }

    pub(crate) fn tasks(&self) -> &[PageTask] {
        &self.tasks
    }

    pub(crate) fn probe_tasks(&self) -> &[PageTask] {
        &self.probe_tasks
    }

    pub(crate) fn blur_tasks(&self, tasks: &[PageTask]) -> Vec<BlurBounds> {
        let pool_x = POOL_SIZE / PAGE_TEXELS;
        tasks
            .iter()
            .map(|task| {
                let vpage = self.reverse[task.phys as usize];
                let (left, right, up, down) = if vpage >= 0 {
                    neighbors_of(
                        &self.table,
                        vpage as usize,
                        &self.cascade_pages,
                        &self.gens,
                        &self.point_gens,
                        &self.probe_gens,
                    )
                } else {
                    ([-1, -1], [-1, -1], [-1, -1], [-1, -1])
                };
                BlurBounds {
                    origin: [
                        (task.phys % pool_x) * PAGE_TEXELS,
                        (task.phys / pool_x) * PAGE_TEXELS,
                    ],
                    extent: [PAGE_TEXELS, PAGE_TEXELS],
                    left,
                    right,
                    up,
                    down,
                }
            })
            .collect()
    }

    pub(crate) fn prepare_probe(&mut self, queue: &Queue, ready: ProbePrepare<'_>) {
        let ProbePrepare {
            slot,
            cascade,
            statistics,
            palette_base,
            total,
            frame,
        } = ready;
        self.probe_tasks.clear();
        let generation = cascade.generation & 0xFFFF;
        self.probe_gens[slot as usize] = generation;
        let base = PROBE_BASE + slot as usize * PROBE_PAGES_PER_SLOT;
        let pages = cascade.pages_x;
        for py in 0..pages {
            for px in 0..pages {
                let vpage = base + (py * pages + px) as usize;
                let entry = self.table[vpage];
                let valid = entry & 0xFFFF != 0 && (entry >> 16) == generation;
                let phys = if valid {
                    (entry & 0xFFFF) - 1
                } else {
                    self.alloc(vpage, generation)
                };
                self.probe_tasks.push(PageTask {
                    phys,
                    statistics,
                    view: record_of_view(
                        &View::of(squeezed(cascade.clip, px, py, pages)),
                        total,
                        Vec3::ZERO,
                        Vec3::Z,
                        palette_base,
                        frame,
                    ),
                });
            }
        }
        self.table_buffer
            .write(queue, bytemuck::cast_slice(&self.table));
        let views: Vec<ViewRecord> = self.probe_tasks.iter().map(|task| task.view).collect();
        assert!(
            views.len() <= PROBE_PAGES_PER_SLOT,
            "a probe schedules {} shadow views where its page view slice holds {PROBE_PAGES_PER_SLOT}",
            views.len(),
        );
        if !views.is_empty() {
            self.page_views.write_at(
                queue,
                TOTAL_VPAGES as u64 * VIEW_BYTES,
                bytemuck::cast_slice(&views),
            );
        }
    }

    pub(crate) fn depth(&self) -> &Texture {
        &self.depth
    }

    pub(crate) fn moments_a(&self) -> &Texture {
        &self.moments_a
    }

    pub(crate) fn moments_b(&self) -> &Texture {
        &self.moments_b
    }

    pub(crate) fn table_binding(&self) -> BufferBinding<'_> {
        self.table_buffer.binding(0, TOTAL_VPAGES as u64 * 4)
    }

    pub(crate) fn page_view_binding(&self, at: usize) -> BufferBinding<'_> {
        self.page_views.binding(at as u64 * VIEW_BYTES, VIEW_BYTES)
    }

    pub(crate) fn probe_page_view_binding(&self, at: usize) -> BufferBinding<'_> {
        self.page_views
            .binding((TOTAL_VPAGES + at) as u64 * VIEW_BYTES, VIEW_BYTES)
    }

    pub(crate) fn page_viewport(&self, phys: u32) -> (f32, f32) {
        let pool_pages_x = POOL_SIZE / PAGE_TEXELS;
        (
            (phys % pool_pages_x * PAGE_TEXELS) as f32,
            (phys / pool_pages_x * PAGE_TEXELS) as f32,
        )
    }
}

pub(super) fn smooth_grace_display(previous: Option<f32>, value: u32) -> f32 {
    match previous {
        None => value as f32,
        Some(previous) => previous + (value as f32 - previous) * GRACE_DISPLAY_SMOOTHING,
    }
}

fn grace_max(base: u8, jitter: &[u8]) -> u32 {
    let bonus = jitter
        .iter()
        .map(|held| u32::from((*held).min(MAX_GRACE_BONUS)))
        .max()
        .unwrap_or(0);
    u32::from(base) + bonus
}

fn invalidate_undemanded(
    table: &mut [u32],
    reverse: &mut [i32],
    demanded: &[bool],
    idle: &mut [u8],
    jitter: &mut [u8],
    grace: u8,
    range: std::ops::Range<usize>,
) {
    for vpage in range {
        if demanded[vpage] {
            if idle[vpage] > 0 {
                jitter[vpage] = jitter[vpage].saturating_add(1).min(MAX_GRACE_BONUS);
            } else {
                jitter[vpage] = jitter[vpage].saturating_sub(1);
            }
            idle[vpage] = 0;
            continue;
        }
        idle[vpage] = idle[vpage].saturating_add(1);
        let allowed = grace.saturating_add(jitter[vpage].min(MAX_GRACE_BONUS));
        if idle[vpage] <= allowed {
            continue;
        }
        let entry = table[vpage];
        let phys_plus = entry & 0xFFFF;
        if phys_plus > 0 {
            let phys = (phys_plus - 1) as usize;
            if reverse[phys] == vpage as i32 {
                reverse[phys] = -1;
            }
        }
        table[vpage] = 0;
    }
}

fn project(cascade: &Cascade, bounds: (Vec3, f32)) -> Option<(f32, f32, f32, f32)> {
    let (center, radius) = bounds;
    let placed = cascade.clip * Vec4::new(center.x, center.y, center.z, 1.0);
    if placed.w <= 0.0 {
        return None;
    }
    let inverse = 1.0 / placed.w;
    let uv_x = placed.x * inverse * 0.5 + 0.5;
    let uv_y = placed.y * inverse * -0.5 + 0.5;
    let extent = cascade.texel * cascade.side as f32 * 0.5;
    let span = radius / (2.0 * extent.max(1e-6));
    Some((uv_x - span, uv_y - span, uv_x + span, uv_y + span))
}

fn mark(flags: &mut [bool], cascade: usize, pages_x: u32, rect: (f32, f32, f32, f32)) {
    mark_at(flags, cascade * CASCADE_PAGE_STRIDE as usize, pages_x, rect);
}

fn mark_at(flags: &mut [bool], base: usize, pages_x: u32, rect: (f32, f32, f32, f32)) {
    let (min_x, min_y, max_x, max_y) = rect;
    if max_x < 0.0 || max_y < 0.0 || min_x > 1.0 || min_y > 1.0 {
        return;
    }
    let first_x = ((min_x.max(0.0) * pages_x as f32).floor() as u32).min(pages_x - 1);
    let first_y = ((min_y.max(0.0) * pages_x as f32).floor() as u32).min(pages_x - 1);
    let last_x = ((max_x.min(1.0) * pages_x as f32).floor() as u32).min(pages_x - 1);
    let last_y = ((max_y.min(1.0) * pages_x as f32).floor() as u32).min(pages_x - 1);
    for py in first_y..=last_y {
        for px in first_x..=last_x {
            let vpage = base + (py * pages_x + px) as usize;
            flags[vpage] = true;
        }
    }
}

fn project_face(
    clip: Mat4,
    eye: Vec3,
    forward: Vec3,
    far: f32,
    bounds: (Vec3, f32),
) -> Option<(f32, f32, f32, f32)> {
    let (center, radius) = bounds;
    let offset = center - eye;
    if offset.length() > far + radius {
        return None;
    }
    let depth = offset.dot(forward);
    if depth + radius <= 0.0 {
        return None;
    }
    if depth <= radius {
        return Some((0.0, 0.0, 1.0, 1.0));
    }
    let placed = clip * Vec4::new(center.x, center.y, center.z, 1.0);
    if placed.w <= 0.0 {
        return Some((0.0, 0.0, 1.0, 1.0));
    }
    let inverse = 1.0 / placed.w;
    let uv_x = placed.x * inverse * 0.5 + 0.5;
    let uv_y = placed.y * inverse * -0.5 + 0.5;
    let span = radius / (2.0 * depth);
    Some((uv_x - span, uv_y - span, uv_x + span, uv_y + span))
}

fn squeezed(clip: Mat4, px: u32, py: u32, pages: u32) -> Mat4 {
    let pages = pages as f32;
    let u0 = px as f32 / pages;
    let u1 = (px + 1) as f32 / pages;
    let v0 = py as f32 / pages;
    let v1 = (py + 1) as f32 / pages;
    let x0 = 2.0 * u0 - 1.0;
    let x1 = 2.0 * u1 - 1.0;
    let y0 = 1.0 - 2.0 * v1;
    let y1 = 1.0 - 2.0 * v0;
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = ((x1 - x0) * 0.5).max(1e-6);
    let hy = ((y1 - y0) * 0.5).max(1e-6);
    let squeeze = Mat4::from_scale_rotation_translation(
        Vec3::new(1.0 / hx, 1.0 / hy, 1.0),
        Quat::IDENTITY,
        Vec3::ZERO,
    ) * Mat4::from_scale_rotation_translation(
        Vec3::ONE,
        Quat::IDENTITY,
        Vec3::new(-cx, -cy, 0.0),
    );
    squeeze * clip
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_math::Vec2;

    fn cascade() -> Cascade {
        Cascade {
            clip: Mat4::IDENTITY,
            key: CascadeKey {
                direction: [0, 0, 0],
                cells: [0, 0, 0],
                radius_log2: 0,
                side: 1024,
            },
            split: 100.0,
            side: 1024,
            texel: 1.0,
            depth_span: 100.0,
            atlas_origin: Vec2::ZERO,
            atlas_scale: 1.0,
            atlas_texel: 0.0,
            pages_x: 8,
            base: 0,
            generation: 1,
        }
    }

    #[test]
    fn projection_maps_a_sphere_to_its_uv_rect() {
        let rect = project(&cascade(), (Vec3::ZERO, 256.0)).expect("the sphere projects");
        assert!((rect.0 - 0.25).abs() < 1e-6, "{rect:?}");
        assert!((rect.1 - 0.25).abs() < 1e-6, "{rect:?}");
        assert!((rect.2 - 0.75).abs() < 1e-6, "{rect:?}");
        assert!((rect.3 - 0.75).abs() < 1e-6, "{rect:?}");
    }

    #[test]
    fn marking_covers_exactly_the_overlapped_pages() {
        let mut flags = vec![false; TOTAL_VPAGES];
        mark(&mut flags, 1, 8, (0.25, 0.25, 0.75, 0.75));
        let base = CASCADE_PAGE_STRIDE as usize;
        for py in 0..8usize {
            for px in 0..8usize {
                let expected = (2..=6).contains(&px) && (2..=6).contains(&py);
                assert_eq!(flags[base + py * 8 + px], expected, "page {px},{py}");
            }
        }
        assert!(flags[..base].iter().all(|held| !held));
    }

    fn point_record(position: Vec3, range: f32) -> PointLightRecord {
        PointLightRecord {
            position: crate::abi::Fvec4 {
                x: position.x,
                y: position.y,
                z: position.z,
                w: range,
            },
            radiance: crate::abi::Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            shadow: crate::abi::Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.1,
                w: range,
            },
            spot: crate::abi::Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: -1.0,
            },
            spot_right: crate::abi::Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            spot_up: crate::abi::Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
        }
    }

    #[test]
    fn point_generation_is_stable_and_position_sensitive() {
        let first = point_generation(&point_record(Vec3::new(1.0, 2.0, 3.0), 10.0));
        let again = point_generation(&point_record(Vec3::new(1.001, 2.0, 3.0), 10.0));
        let moved = point_generation(&point_record(Vec3::new(2.0, 2.0, 3.0), 10.0));
        assert_ne!(first, 0);
        assert_eq!(first, again);
        assert_ne!(first, moved);
    }

    #[test]
    fn face_projection_rejects_spheres_beyond_the_far_plane() {
        let clip = Mat4::perspective(WIDE, 1.0, 0.1, 10.0)
            * Mat4::look_at(Vec3::ZERO, Vec3::X, Vec3::new(0.0, -1.0, 0.0));
        let beyond = project_face(
            clip,
            Vec3::ZERO,
            Vec3::X,
            10.0,
            (Vec3::new(30.0, 0.0, 0.0), 1.0),
        );
        assert!(beyond.is_none());
        let ahead = project_face(
            clip,
            Vec3::ZERO,
            Vec3::X,
            10.0,
            (Vec3::new(5.0, 0.0, 0.0), 1.0),
        )
        .expect("a sphere ahead projects");
        assert!((ahead.0 - 0.4).abs() < 1e-6, "{ahead:?}");
        assert!((ahead.2 - 0.6).abs() < 1e-6, "{ahead:?}");
    }

    #[test]
    fn undemanded_pages_lose_their_physical_homes() {
        let mut table = vec![0u32; 6];
        let mut reverse = vec![-1i32; 4];
        let mut idle = vec![0u8; 6];
        let mut jitter = vec![0u8; 6];
        table[0] = (7 << 16) | 2;
        reverse[1] = 0;
        table[2] = (7 << 16) | 4;
        reverse[3] = 2;
        table[4] = (9 << 16) | 1;
        reverse[0] = 4;
        let demanded = [true, false, false, false, true, false];
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            1,
            0..5,
        );
        // one idle frame is grace: entries survive it
        assert_eq!(table[0], (7 << 16) | 2);
        assert_eq!(reverse[1], 0);
        assert_eq!(table[2], (7 << 16) | 4);
        assert_eq!(reverse[3], 2);
        assert_eq!(table[4], (9 << 16) | 1);
        assert_eq!(table[5], 0);
        // a second idle frame invalidates them
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            1,
            0..5,
        );
        assert_eq!(table[0], (7 << 16) | 2);
        assert_eq!(table[2], 0);
        assert_eq!(reverse[3], -1);
        assert_eq!(table[4], (9 << 16) | 1);
        // demand again resets the counter before invalidation
        table[1] = (3 << 16) | 3;
        reverse[2] = 1;
        let mut demanded = [false; 6];
        demanded[1] = true;
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            1,
            0..6,
        );
        assert_eq!(table[1], (3 << 16) | 3);
        assert_eq!(table[0], (7 << 16) | 2);
        assert_eq!(table[4], (9 << 16) | 1);
        demanded[1] = false;
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            1,
            0..6,
        );
        assert_eq!(table[1], (3 << 16) | 3);
        assert_eq!(table[0], 0);
        assert_eq!(reverse[1], -1);
        assert_eq!(table[4], 0);
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            1,
            0..6,
        );
        // the re-demand earned one bonus frame of grace
        assert_eq!(table[1], (3 << 16) | 3);
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            1,
            0..6,
        );
        assert!(table.iter().all(|held| *held == 0));
        assert!(reverse.iter().all(|held| *held == -1));
    }

    #[test]
    fn configured_grace_frames_are_honored() {
        let mut table = vec![(5 << 16) | 1, (5 << 16) | 2];
        let mut reverse = vec![0, 1];
        let mut idle = vec![0u8; 2];
        let mut jitter = vec![0u8; 2];
        let demanded = [false, false];
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            0,
            0..2,
        );
        assert_eq!(table, vec![0, 0]);
        assert_eq!(reverse, vec![-1, -1]);

        let mut table = vec![(5 << 16) | 1];
        let mut reverse = vec![0];
        let mut idle = vec![0u8; 1];
        let mut jitter = vec![0u8; 1];
        let demanded = [false];
        for _ in 0..3 {
            invalidate_undemanded(
                &mut table,
                &mut reverse,
                &demanded,
                &mut idle,
                &mut jitter,
                3,
                0..1,
            );
            assert_eq!(table[0], (5 << 16) | 1);
        }
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            3,
            0..1,
        );
        assert_eq!(table[0], 0);
        assert_eq!(reverse[0], -1);
    }

    #[test]
    fn grace_max_adds_the_capped_bonus() {
        assert_eq!(grace_max(1, &[]), 1);
        assert_eq!(grace_max(1, &[0, 0, 0]), 1);
        assert_eq!(grace_max(1, &[0, 2, 1]), 3);
        assert_eq!(grace_max(4, &[9, 200]), 4 + u32::from(MAX_GRACE_BONUS));
        assert_eq!(grace_max(0, &[1]), 1);
    }

    #[test]
    fn grace_display_smooths_toward_each_reading() {
        assert_eq!(smooth_grace_display(None, 4), 4.0);
        let mut shown = Some(1.0f32);
        let mut previous = 1.0f32;
        for _ in 0..50 {
            shown = Some(smooth_grace_display(shown, 4));
            let value = shown.unwrap();
            assert!(
                value > previous && value <= 4.0,
                "monotone approach {value}"
            );
            previous = value;
        }
        assert!(
            (previous - 4.0).abs() < 0.001,
            "converges to the reading: {previous}"
        );
        assert_eq!(
            smooth_grace_display(Some(1.0), 4),
            1.0 + 3.0 * GRACE_DISPLAY_SMOOTHING,
        );
        for start in [0.0f32, 1.0, 4.0, 7.0] {
            for target in 0..=8u32 {
                let mut shown = Some(start);
                let mut rounded_previous = start.round() as u32;
                for _ in 0..60 {
                    shown = Some(smooth_grace_display(shown, target));
                    let rounded = shown.unwrap().round() as u32;
                    if target >= start as u32 {
                        assert!(rounded >= rounded_previous, "no undershoot at {target}");
                    } else {
                        assert!(rounded <= rounded_previous, "no overshoot at {target}");
                    }
                    rounded_previous = rounded;
                }
                assert_eq!(
                    rounded_previous, target,
                    "steady state from {start} settles on {target}",
                );
            }
        }
    }

    #[test]
    fn grace_display_rejects_one_frame_blips() {
        let mut shown = Some(1.0f32);
        for _ in 0..20 {
            shown = Some(smooth_grace_display(shown, 1));
        }
        shown = Some(smooth_grace_display(shown, 4));
        assert_eq!(shown.unwrap().round() as u32, 2);
        for _ in 0..20 {
            shown = Some(smooth_grace_display(shown, 1));
            assert_eq!(shown.unwrap().round() as u32, 1);
        }
        let mut steps = 0u32;
        while shown.unwrap().round() as u32 != 4 && steps < 30 {
            shown = Some(smooth_grace_display(shown, 4));
            steps += 1;
        }
        assert!(steps <= 12, "sustained step settles in {steps} frames");
        assert_eq!(shown.unwrap().round() as u32, 4);
    }

    #[test]
    fn grace_display_recovers_from_multi_frame_glitches() {
        let settled = |width: usize| {
            let mut shown = Some(1.0f32);
            for _ in 0..20 {
                shown = Some(smooth_grace_display(shown, 1));
            }
            for _ in 0..width {
                shown = Some(smooth_grace_display(shown, 4));
            }
            let peak = shown.unwrap().round() as u32;
            let mut recovered = 0usize;
            while shown.unwrap().round() as u32 != 1 && recovered < 30 {
                shown = Some(smooth_grace_display(shown, 1));
                recovered += 1;
            }
            assert_eq!(shown.unwrap().round() as u32, 1, "width {width} settles");
            (peak, recovered)
        };
        let cases = [(1, 2, 1), (2, 2, 4), (3, 2, 5), (4, 3, 6), (5, 3, 7)];
        for (width, peak, recovered) in cases {
            assert_eq!(settled(width), (peak, recovered), "a {width} frame glitch",);
        }
    }

    #[test]
    fn cascade_and_point_ranges_expire_independently() {
        let mut table = vec![(5 << 16) | 1, 0, (5 << 16) | 2, 0];
        let mut reverse = vec![0, 2, -1, -1];
        let mut idle = vec![0u8; 4];
        let mut jitter = vec![0u8; 4];
        let demanded = [false; 4];
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            3,
            0..2,
        );
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            0,
            2..4,
        );
        assert_eq!(table[0], (5 << 16) | 1);
        assert_eq!(table[2], 0);
        assert_eq!(reverse[1], -1);
        for _ in 0..2 {
            invalidate_undemanded(
                &mut table,
                &mut reverse,
                &demanded,
                &mut idle,
                &mut jitter,
                3,
                0..2,
            );
            assert_eq!(table[0], (5 << 16) | 1);
        }
        invalidate_undemanded(
            &mut table,
            &mut reverse,
            &demanded,
            &mut idle,
            &mut jitter,
            3,
            0..2,
        );
        assert_eq!(table[0], 0);
        assert_eq!(reverse[0], -1);
    }

    #[test]
    fn toggling_pages_earn_grace_and_stable_pages_lose_it() {
        let mut table = vec![(5 << 16) | 1];
        let mut reverse = vec![0];
        let mut idle = vec![0u8; 1];
        let mut jitter = vec![0u8; 1];
        let run = |table: &mut Vec<u32>,
                   reverse: &mut Vec<i32>,
                   idle: &mut Vec<u8>,
                   jitter: &mut Vec<u8>,
                   demanded: bool| {
            invalidate_undemanded(table, reverse, &[demanded], idle, jitter, 1, 0..1);
        };
        // three evict-and-return cycles earn the full bonus
        for _ in 0..3 {
            run(&mut table, &mut reverse, &mut idle, &mut jitter, false);
            run(&mut table, &mut reverse, &mut idle, &mut jitter, false);
            table[0] = (5 << 16) | 1;
            reverse[0] = 0;
            run(&mut table, &mut reverse, &mut idle, &mut jitter, true);
        }
        assert_eq!(jitter[0], 3);
        // with the bonus the page survives four idle frames
        for _ in 0..4 {
            run(&mut table, &mut reverse, &mut idle, &mut jitter, false);
            assert_eq!(table[0], (5 << 16) | 1);
        }
        run(&mut table, &mut reverse, &mut idle, &mut jitter, false);
        assert_eq!(table[0], 0);
        // stable demand decays the bonus back to the configured base
        table[0] = (5 << 16) | 1;
        reverse[0] = 0;
        for _ in 0..4 {
            run(&mut table, &mut reverse, &mut idle, &mut jitter, true);
        }
        assert_eq!(jitter[0], 0);
        run(&mut table, &mut reverse, &mut idle, &mut jitter, false);
        assert_eq!(table[0], (5 << 16) | 1);
        run(&mut table, &mut reverse, &mut idle, &mut jitter, false);
        assert_eq!(table[0], 0);
    }

    #[test]
    fn cascade_neighbors_resolve_physical_origins() {
        let mut table = vec![0u32; TOTAL_VPAGES];
        table[0] = (7 << 16) | 6;
        table[1] = (7 << 16) | 10;
        table[2] = (9 << 16) | 3;
        table[3] = (7 << 16) | 20;
        let (left, right, up, down) =
            neighbors_of(&table, 0, &[2, 0, 0, 0], &[7, 1, 1, 1], &[], &[]);
        assert_eq!(left, [-1, -1]);
        assert_eq!(right, [9 * PAGE_TEXELS as i32, 0]);
        assert_eq!(up, [-1, -1]);
        assert_eq!(down, [-1, -1]);
        let (_, _, _, down) = neighbors_of(&table, 1, &[2, 0, 0, 0], &[7, 1, 1, 1], &[], &[]);
        assert_eq!(down, [19 * PAGE_TEXELS as i32, 0]);
        let (left, _, _, _) = neighbors_of(&table, 1, &[2, 0, 0, 0], &[7, 1, 1, 1], &[], &[]);
        assert_eq!(left, [5 * PAGE_TEXELS as i32, 0]);
    }

    #[test]
    fn point_neighbors_stay_inside_the_face() {
        let mut table = vec![0u32; TOTAL_VPAGES];
        let first = POINT_BASE;
        let second = POINT_BASE + 2;
        table[first] = (3 << 16) | 4;
        table[second] = (3 << 16) | 8;
        let gens = [3u32; POINT_SLOTS];
        let (_, right, _, _) = neighbors_of(&table, second, &[0; 4], &[1, 1, 1, 1], &gens, &[]);
        assert_eq!(right, [-1, -1]);
        let (left, _, up, _) = neighbors_of(&table, second, &[0; 4], &[1, 1, 1, 1], &gens, &[]);
        assert_eq!(left, [-1, -1]);
        assert_eq!(up, [3 * PAGE_TEXELS as i32, 0]);
        let stale = neighbors_of(&table, first, &[0; 4], &[1, 1, 1, 1], &[9], &[]);
        assert_eq!(stale.1, [-1, -1]);
    }
}

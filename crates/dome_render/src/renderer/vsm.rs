use super::*;
use crate::abi::{PAGE_TEXELS, POOL_SIZE};
use crate::frame::record_of_view;
use crate::instances::Instances;
use crate::shadow::{CASCADE_PAGE_STRIDE, Cascade, CascadeKey};
use crate::view::View;
use dome_gpu::{
    BufferBinding, BufferUsages, Device, GpuBuffer, Queue, Texture, TextureFormat, TextureUsages,
};
use dome_math::{Mat4, Quat, Vec3, Vec4};

pub(crate) const POOL_PAGES: u32 = (POOL_SIZE / PAGE_TEXELS) * (POOL_SIZE / PAGE_TEXELS);
const TOTAL_VPAGES: usize = (CASCADE_PAGE_STRIDE * 4) as usize;
const VIEW_BYTES: u64 = std::mem::size_of::<ViewRecord>() as u64;

pub(crate) struct ShadowPrepare<'a> {
    pub(crate) cascades: &'a [Cascade; 4],
    pub(crate) instances: &'a Instances,
    pub(crate) swept: &'a [(Vec3, f32)],
    pub(crate) palette_base: u32,
    pub(crate) total: u32,
    pub(crate) lost: bool,
}

pub(crate) struct PageTask {
    pub(crate) cascade: usize,
    pub(crate) phys: u32,
    pub(crate) view: ViewRecord,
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
    gens: [u32; 4],
    prev_keys: [Option<CascadeKey>; 4],
    demanded: Vec<bool>,
    dirty: Vec<bool>,
    tasks: Vec<PageTask>,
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
                TOTAL_VPAGES as u64 * VIEW_BYTES,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            table: vec![0; TOTAL_VPAGES],
            reverse: vec![-1; POOL_PAGES as usize],
            ring: 0,
            gens: [1, 1, 1, 1],
            prev_keys: [None, None, None, None],
            demanded: vec![false; TOTAL_VPAGES],
            dirty: vec![false; TOTAL_VPAGES],
            tasks: Vec::new(),
        }
    }

    pub(crate) fn note_cascades(&mut self, cascades: &mut [Cascade; 4]) {
        for (at, cascade) in cascades.iter_mut().enumerate() {
            if self.prev_keys[at] != Some(cascade.key) {
                let next = (self.gens[at] & 0xFFFF).wrapping_add(1);
                self.gens[at] = if next == 0 { 1 } else { next };
                self.prev_keys[at] = Some(cascade.key);
            }
            cascade.generation = self.gens[at];
        }
    }

    pub(crate) fn prepare(&mut self, queue: &Queue, frame: ShadowPrepare<'_>) {
        let ShadowPrepare {
            cascades,
            instances,
            swept,
            palette_base,
            total,
            lost,
        } = frame;
        if lost {
            self.table.iter_mut().for_each(|entry| *entry = 0);
            self.reverse.iter_mut().for_each(|entry| *entry = -1);
            self.ring = 0;
        }
        self.demanded.iter_mut().for_each(|held| *held = false);
        self.dirty.iter_mut().for_each(|held| *held = false);
        for slot in instances.slots() {
            let Some(bounds) = slot.bounds else {
                continue;
            };
            for (at, cascade) in cascades.iter().enumerate() {
                if let Some(rect) = project(cascade, bounds) {
                    mark(&mut self.demanded, at, cascade.pages_x, rect);
                }
            }
        }
        for &(center, radius) in swept {
            for (at, cascade) in cascades.iter().enumerate() {
                if let Some(rect) = project(cascade, (center, radius)) {
                    mark(&mut self.dirty, at, cascade.pages_x, rect);
                }
            }
        }
        self.tasks.clear();
        for (at, cascade) in cascades.iter().enumerate() {
            let generation = cascade.generation & 0xFFFF;
            for py in 0..cascade.pages_x {
                for px in 0..cascade.pages_x {
                    let vpage =
                        at * CASCADE_PAGE_STRIDE as usize + (py * cascade.pages_x + px) as usize;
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
                        self.tasks
                            .push(task(cascade, at, px, py, phys, palette_base, total));
                    }
                }
            }
        }
        self.table_buffer
            .write(queue, bytemuck::cast_slice(&self.table));
        let views: Vec<ViewRecord> = self.tasks.iter().map(|task| task.view).collect();
        if !views.is_empty() {
            self.page_views.write(queue, bytemuck::cast_slice(&views));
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

    pub(crate) fn page_viewport(&self, phys: u32) -> (f32, f32) {
        let pool_pages_x = POOL_SIZE / PAGE_TEXELS;
        (
            (phys % pool_pages_x * PAGE_TEXELS) as f32,
            (phys / pool_pages_x * PAGE_TEXELS) as f32,
        )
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
            let vpage = cascade * CASCADE_PAGE_STRIDE as usize + (py * pages_x + px) as usize;
            flags[vpage] = true;
        }
    }
}

fn task(
    cascade: &Cascade,
    at: usize,
    px: u32,
    py: u32,
    phys: u32,
    palette_base: u32,
    total: u32,
) -> PageTask {
    let pages = cascade.pages_x as f32;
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
    let clip = squeeze * cascade.clip;
    PageTask {
        cascade: at,
        phys,
        view: record_of_view(&View::of(clip), total, Vec3::ZERO, Vec3::Z, palette_base),
    }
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
}

use crate::abi::JointRecord;
use dome_ecs::Entity;
use dome_gpu::{BufferBinding, BufferUsages, Device, GpuBuffer, Queue, Submission};
use dome_math::{Mat4, Vec3};
use std::collections::HashMap;

const JOINT_BYTES: u64 = std::mem::size_of::<Mat4>() as u64;
const POOL_BYTES: u64 = 4096;
const HALVES: usize = 2;
const FNV_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Skinning {
    pub(crate) palette: u32,
    pub(crate) joints: u32,
}

pub(crate) const NONE: Skinning = Skinning {
    palette: 0,
    joints: 0,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Stamp(u64);

impl Stamp {
    pub(crate) fn new() -> Self {
        Self(FNV_BASIS)
    }

    pub(crate) fn point(self, point: Vec3) -> Self {
        self.floats(&[point.x, point.y, point.z])
    }

    pub(crate) fn reach(self, radius: f32) -> Self {
        self.floats(&[radius])
    }

    pub(crate) fn matrix(self, matrix: Mat4) -> Self {
        (0..4).fold(self, |held, index| {
            let column = matrix.col(index);
            held.floats(&[column.x, column.y, column.z, column.w])
        })
    }

    fn floats(self, values: &[f32]) -> Self {
        let mut state = self.0;
        for value in values {
            state ^= u64::from(value.to_bits());
            state = state.wrapping_mul(FNV_PRIME);
        }
        Self(state)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Posed {
    pub(crate) skinning: Skinning,
    pub(crate) bounds: (Vec3, f32),
    pub(crate) stamp: Stamp,
}

#[derive(Clone, Copy)]
struct Range {
    palette: u32,
    joints: u32,
}

struct Alloc {
    range: Range,
    refs: u32,
    matrices: Vec<Mat4>,
    joints: Vec<(Mat4, Mat4)>,
    center: Vec3,
    radius: f32,
    bind_base: Stamp,
    stamp: Option<Stamp>,
    bounds: (Vec3, f32),
    halves: [Option<Stamp>; HALVES],
    fresh: bool,
}

pub(crate) struct Palettes {
    held: HashMap<Entity, u32>,
    allocs: std::collections::BTreeMap<u32, Alloc>,
    free: Vec<Range>,
    pool: Option<GpuBuffer>,
    joints: u32,
    used: u32,
    at: usize,
    posed: u32,
    merged: Vec<Range>,
    records: Vec<JointRecord>,
    runs: Vec<(u32, u32, u32)>,
    dirty: Vec<u32>,
    whole: Vec<u32>,
    changed: bool,
}

impl Palettes {
    pub(crate) fn new() -> Self {
        Self {
            held: HashMap::new(),
            allocs: std::collections::BTreeMap::new(),
            free: Vec::new(),
            pool: None,
            joints: 0,
            used: 0,
            at: 0,
            posed: 0,
            merged: Vec::new(),
            records: Vec::new(),
            runs: Vec::new(),
            dirty: Vec::new(),
            whole: Vec::new(),
            changed: true,
        }
    }

    pub(crate) fn try_reuse(
        &mut self,
        entity: Entity,
        joints: &[(Mat4, Mat4)],
        center: Vec3,
        radius: f32,
    ) -> Option<Posed> {
        if let Some(palette) = self.held.get(&entity).copied() {
            let alloc = &self.allocs[&palette];
            if alloc.joints.as_slice() != joints || alloc.center != center || alloc.radius != radius
            {
                return None;
            }
            return alloc.stamp.map(|stamp| posed_of(alloc, stamp));
        }
        let palette = self.find(joints, center, radius)?;
        self.allocs
            .get_mut(&palette)
            .expect("a found pose holds its range")
            .refs += 1;
        self.held.insert(entity, palette);
        let alloc = &self.allocs[&palette];
        alloc.stamp.map(|stamp| posed_of(alloc, stamp))
    }

    pub(crate) fn forget(&mut self, entity: Entity) {
        if self.held.contains_key(&entity) {
            self.detach(entity);
            self.changed = true;
        }
    }

    pub(crate) fn store(
        &mut self,
        entity: Entity,
        joints: &[(Mat4, Mat4)],
        center: Vec3,
        radius: f32,
    ) -> Posed {
        self.changed = true;
        assert!(
            !joints.is_empty(),
            "a skinned instance poses at least one joint",
        );
        let wanted = joints.len() as u32;
        if let Some(palette) = self.held.get(&entity).copied() {
            let alloc = &self.allocs[&palette];
            if alloc.joints.as_slice() == joints
                && alloc.center == center
                && alloc.radius == radius
                && let Some(stamp) = alloc.stamp
            {
                return posed_of(alloc, stamp);
            }
            if alloc.range.joints == wanted && alloc.refs == 1 {
                return self.fill(palette, joints, center, radius);
            }
            self.detach(entity);
        }
        if let Some(palette) = self.find(joints, center, radius) {
            self.allocs
                .get_mut(&palette)
                .expect("a found pose holds its range")
                .refs += 1;
            self.held.insert(entity, palette);
            let alloc = &self.allocs[&palette];
            return posed_of(alloc, alloc.stamp.expect("a found pose holds its stamp"));
        }
        let palette = self.claim(wanted);
        self.held.insert(entity, palette);
        self.fill(palette, joints, center, radius)
    }

    fn find(&self, joints: &[(Mat4, Mat4)], center: Vec3, radius: f32) -> Option<u32> {
        self.allocs
            .iter()
            .find(|(_, alloc)| {
                alloc.stamp.is_some()
                    && alloc.joints.as_slice() == joints
                    && alloc.center == center
                    && alloc.radius == radius
            })
            .map(|(palette, _)| *palette)
    }

    fn detach(&mut self, entity: Entity) {
        let Some(palette) = self.held.remove(&entity) else {
            return;
        };
        let alloc = self
            .allocs
            .get_mut(&palette)
            .expect("a held entity holds its range");
        alloc.refs -= 1;
        if alloc.refs == 0 {
            let released = self
                .allocs
                .remove(&palette)
                .expect("a held entity holds its range");
            self.release(released.range);
            self.coalesce();
        }
    }

    fn fill(&mut self, palette: u32, joints: &[(Mat4, Mat4)], center: Vec3, radius: f32) -> Posed {
        let alloc = self
            .allocs
            .get_mut(&palette)
            .expect("a claimed pose holds the range it claimed");
        let binds_changed = alloc.center != center
            || alloc.radius != radius
            || alloc.joints.len() != joints.len()
            || alloc
                .joints
                .iter()
                .zip(joints.iter())
                .any(|(held, next)| held.1 != next.1);
        if binds_changed {
            alloc.bind_base = bind_stamp(center, radius, joints);
        }
        alloc.center = center;
        alloc.radius = radius;
        alloc.joints.clear();
        alloc.joints.extend_from_slice(joints);
        alloc.matrices.clear();
        alloc
            .matrices
            .extend(joints.iter().map(|(world, bind)| *world * *bind));
        let bounds = skinned_bounds(center, radius, &alloc.matrices);
        alloc.bounds = bounds;
        let stamp = pose_stamp(alloc.bind_base, joints);
        alloc.stamp = Some(stamp);
        posed_of(alloc, stamp)
    }

    pub(crate) fn commit(&mut self, device: &Device, queue: &Queue) {
        if !self.changed {
            return;
        }
        self.changed = false;
        self.fit(device, queue, self.used);
        self.posed = self.base();
        let at = self.at;
        let bases = [self.half_base(0), self.half_base(1)];
        let pool = self
            .pool
            .clone()
            .expect("a committed frame holds the buffer its poses write");
        let mut dirty = std::mem::take(&mut self.dirty);
        let mut whole = std::mem::take(&mut self.whole);
        dirty.clear();
        whole.clear();
        for (palette, alloc) in &self.allocs {
            let Some(stamp) = alloc.stamp else {
                continue;
            };
            if alloc.fresh {
                whole.push(*palette);
            } else if alloc.halves[at] != Some(stamp) {
                dirty.push(*palette);
            }
        }
        self.flush(&dirty, &[at], bases, queue, &pool);
        self.flush(&whole, &[0, 1], bases, queue, &pool);
        dirty.clear();
        whole.clear();
        self.dirty = dirty;
        self.whole = whole;
    }

    fn flush(
        &mut self,
        poses: &[u32],
        sides: &[usize],
        bases: [u64; 2],
        queue: &Queue,
        pool: &GpuBuffer,
    ) {
        if poses.is_empty() {
            return;
        }
        self.records.clear();
        self.runs.clear();
        for palette in poses {
            let alloc = self
                .allocs
                .get(palette)
                .expect("a staged pose holds its range");
            let from = self.records.len() as u32;
            self.records
                .extend(alloc.matrices.iter().copied().map(joint_record));
            let to = self.records.len() as u32;
            match self.runs.last_mut() {
                Some(last) if last.0 + (last.2 - last.1) == *palette => last.2 = to,
                _ => self.runs.push((*palette, from, to)),
            }
        }
        for &(palette, from, to) in self.runs.iter() {
            let bytes = bytemuck::cast_slice(&self.records[from as usize..to as usize]);
            for side in sides {
                pool.write_at(
                    queue,
                    bases[*side] + u64::from(palette) * JOINT_BYTES,
                    bytes,
                );
            }
        }
        for palette in poses {
            let alloc = self
                .allocs
                .get_mut(palette)
                .expect("a staged pose holds its range");
            let stamp = alloc
                .stamp
                .expect("a staged pose holds the stamp it stored");
            for side in sides {
                alloc.halves[*side] = Some(stamp);
            }
            alloc.fresh = false;
        }
    }

    fn coalesce(&mut self) {
        if self.free.len() < 2 {
            return;
        }
        self.free.sort_unstable_by_key(|range| range.palette);
        let mut merged = std::mem::take(&mut self.merged);
        merged.clear();
        for range in self.free.drain(..) {
            match merged.last_mut() {
                Some(last) if last.palette + last.joints == range.palette => {
                    last.joints += range.joints
                }
                _ => merged.push(range),
            }
        }
        self.merged = merged;
        std::mem::swap(&mut self.free, &mut self.merged);
        self.merged.clear();
    }

    pub(crate) fn finish(&mut self) {
        self.at = 1 - self.at;
    }

    pub(crate) fn binding(&self) -> BufferBinding<'_> {
        let pool = self
            .pool
            .as_ref()
            .expect("a committed frame holds the palette it poses");
        pool.binding(0, self.bytes())
    }

    pub(crate) fn base(&self) -> u32 {
        self.at as u32 * self.joints
    }

    pub(crate) fn previous_base(&self) -> u32 {
        (1 - self.at) as u32 * self.joints
    }

    pub(crate) fn posed(&self) -> u32 {
        self.posed
    }

    fn half_base(&self, half: usize) -> u64 {
        u64::from(half as u32 * self.joints) * JOINT_BYTES
    }

    fn bytes(&self) -> u64 {
        HALVES as u64 * u64::from(self.joints) * JOINT_BYTES
    }

    fn claim(&mut self, joints: u32) -> u32 {
        let range = match self.take(joints) {
            Some(range) => range,
            None => {
                let range = Range {
                    palette: self.used,
                    joints,
                };
                self.used += joints;
                range
            }
        };
        let palette = range.palette;
        self.allocs.insert(
            palette,
            Alloc {
                range,
                refs: 1,
                matrices: Vec::new(),
                joints: Vec::new(),
                center: Vec3::ZERO,
                radius: 0.0,
                bind_base: Stamp::new(),
                stamp: None,
                bounds: (Vec3::ZERO, 0.0),
                halves: [None; HALVES],
                fresh: true,
            },
        );
        palette
    }

    fn release(&mut self, range: Range) {
        self.free.push(range);
    }

    fn take(&mut self, joints: u32) -> Option<Range> {
        let at = self.free.iter().position(|held| held.joints >= joints)?;
        let held = self.free.swap_remove(at);
        if held.joints == joints {
            return Some(held);
        }
        self.free.push(Range {
            palette: held.palette + joints,
            joints: held.joints - joints,
        });
        Some(Range {
            palette: held.palette,
            joints,
        })
    }

    fn fit(&mut self, device: &Device, queue: &Queue, joints: u32) {
        let wanted = HALVES as u64 * u64::from(joints) * JOINT_BYTES;
        let held = HALVES as u64 * u64::from(self.joints) * JOINT_BYTES;
        if self.pool.is_some() && wanted <= held {
            return;
        }
        let grown = wanted
            .next_multiple_of(POOL_BYTES * HALVES as u64)
            .max(held.saturating_mul(2))
            .max(POOL_BYTES * HALVES as u64);
        let pool = GpuBuffer::new(device, "dome joints", grown, storage());
        if let Some(previous) = &self.pool {
            let mut submission = Submission::new(device, "dome palette growth");
            let span = u64::from(self.joints) * JOINT_BYTES;
            let half = grown / HALVES as u64;
            for at in 0..HALVES {
                if span > 0 {
                    submission.copy(previous, at as u64 * span, &pool, at as u64 * half, span);
                }
            }
            submission
                .submit(queue)
                .unwrap_or_else(|failure| panic!("{failure}"));
        }
        self.joints = (grown / HALVES as u64 / JOINT_BYTES) as u32;
        self.pool = Some(pool);
    }
}

fn storage() -> BufferUsages {
    BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC
}

fn posed_of(alloc: &Alloc, stamp: Stamp) -> Posed {
    Posed {
        skinning: Skinning {
            palette: alloc.range.palette,
            joints: alloc.range.joints,
        },
        bounds: alloc.bounds,
        stamp,
    }
}

fn bind_stamp(center: Vec3, radius: f32, joints: &[(Mat4, Mat4)]) -> Stamp {
    joints.iter().fold(
        Stamp::new().point(center).reach(radius),
        |stamp, (_, bind)| stamp.matrix(*bind),
    )
}

fn pose_stamp(base: Stamp, joints: &[(Mat4, Mat4)]) -> Stamp {
    joints
        .iter()
        .fold(base, |stamp, (world, _)| stamp.matrix(*world))
}

fn skinned_bounds(center: Vec3, radius: f32, palette: &[Mat4]) -> (Vec3, f32) {
    let mut low = Vec3::splat(f32::INFINITY);
    let mut high = Vec3::splat(f32::NEG_INFINITY);
    for matrix in palette {
        let reached = matrix.transform_point(center);
        let reach = radius * matrix_reach(*matrix);
        low = low.min(reached - Vec3::splat(reach));
        high = high.max(reached + Vec3::splat(reach));
    }
    let middle = (low + high) * 0.5;
    let reach = palette.iter().fold(0.0_f32, |held, matrix| {
        let at = matrix.transform_point(center);
        let extent = radius * matrix_reach(*matrix);
        held.max(at.distance(middle) + extent)
    });
    (middle, reach)
}

fn matrix_reach(matrix: Mat4) -> f32 {
    let matrix = matrix.to_mat3();
    (matrix.col(0).length_squared()
        + matrix.col(1).length_squared()
        + matrix.col(2).length_squared())
    .sqrt()
}

fn joint_record(matrix: Mat4) -> JointRecord {
    JointRecord {
        col0: crate::frame::vector(matrix.col(0)),
        col1: crate::frame::vector(matrix.col(1)),
        col2: crate::frame::vector(matrix.col(2)),
        col3: crate::frame::vector(matrix.col(3)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::World;

    #[test]
    fn forget_releases_the_range_for_reuse() {
        let mut world = World::new();
        let first = world.spawn();
        let second = world.spawn();
        let joints = [(Mat4::IDENTITY, Mat4::IDENTITY); 2];
        let mut palettes = Palettes::new();
        let posed = palettes.store(first, &joints, Vec3::ZERO, 1.0);
        assert_eq!(posed.skinning.palette, 0);
        let reused = palettes
            .try_reuse(first, &joints, Vec3::ZERO, 1.0)
            .expect("unchanged joints reuse");
        assert_eq!(reused.skinning, posed.skinning);
        assert_eq!(reused.stamp, posed.stamp);
        palettes.forget(first);
        assert!(
            palettes
                .try_reuse(first, &joints, Vec3::ZERO, 1.0)
                .is_none()
        );
        let again = palettes.store(second, &joints, Vec3::ZERO, 1.0);
        assert_eq!(again.skinning.palette, 0);
    }

    #[test]
    fn identical_instances_share_one_range() {
        let mut world = World::new();
        let entities: Vec<Entity> = (0..4).map(|_| world.spawn()).collect();
        let joints = [(Mat4::IDENTITY, Mat4::IDENTITY); 2];
        let mut palettes = Palettes::new();
        let first = palettes.store(entities[0], &joints, Vec3::ZERO, 1.0);
        assert_eq!(first.skinning.palette, 0);
        let second = palettes.store(entities[1], &joints, Vec3::ZERO, 1.0);
        assert_eq!(second.skinning, first.skinning);
        assert_eq!(palettes.used, 2);
        let third = palettes
            .try_reuse(entities[2], &joints, Vec3::ZERO, 1.0)
            .expect("an unregistered twin reuses the shared range");
        assert_eq!(third.skinning, first.skinning);
        assert_eq!(palettes.used, 2);
        palettes.forget(entities[0]);
        let fourth = palettes
            .try_reuse(entities[3], &joints, Vec3::ZERO, 1.0)
            .expect("the range survives while sharers remain");
        assert_eq!(fourth.skinning.palette, 0);
        assert_eq!(palettes.used, 2);
        for entity in &entities[1..] {
            palettes.forget(*entity);
        }
        let fresh = world.spawn();
        let again = palettes.store(fresh, &joints, Vec3::ZERO, 1.0);
        assert_eq!(again.skinning.palette, 0);
        assert_eq!(palettes.used, 2);
    }

    #[test]
    fn a_sharer_changing_joints_detaches() {
        let mut world = World::new();
        let first = world.spawn();
        let second = world.spawn();
        let joints = [(Mat4::IDENTITY, Mat4::IDENTITY); 2];
        let moved = [(Mat4::from_translation(Vec3::X), Mat4::IDENTITY); 2];
        let mut palettes = Palettes::new();
        let posed = palettes.store(first, &joints, Vec3::ZERO, 1.0);
        assert_eq!(
            palettes.store(second, &joints, Vec3::ZERO, 1.0).skinning,
            posed.skinning
        );
        let detached = palettes.store(second, &moved, Vec3::ZERO, 1.0);
        assert_ne!(detached.skinning.palette, posed.skinning.palette);
        assert_eq!(palettes.used, 4);
        let kept = palettes
            .try_reuse(first, &joints, Vec3::ZERO, 1.0)
            .expect("the remaining sharer keeps its range");
        assert_eq!(kept.skinning, posed.skinning);
    }
}

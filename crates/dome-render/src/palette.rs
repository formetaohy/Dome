use crate::abi::JointRecord;
use crate::abi::{SKIN_BINDS, SKIN_PALETTES, SKIN_WORLDS, WORKGROUP};
use crate::failure::{RenderFailure, SubmitPoint, submission_failure};
use dome_ecs::Entity;
use dome_gpu::{Binding, BufferUsages, ComputePipeline, Device, GpuBuffer, Queue, Submission};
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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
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

struct Inputs<'a> {
    queue: &'a Queue,
    transforms: &'a GpuBuffer,
    binds: &'a GpuBuffer,
}

#[derive(Clone, Copy)]
struct Range {
    palette: u32,
    joints: u32,
}

struct Alloc {
    range: Range,
    refs: u32,
    worlds: Vec<Mat4>,
    binds: Vec<Mat4>,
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
    index: HashMap<Stamp, Vec<u32>>,
    free: Vec<Range>,
    pool: Option<GpuBuffer>,
    transforms: Option<GpuBuffer>,
    binds: Option<GpuBuffer>,
    pipeline: Option<ComputePipeline>,
    joints: u32,
    used: u32,
    at: usize,
    posed: u32,
    merged: Vec<Range>,
    transform_records: Vec<JointRecord>,
    bind_records: Vec<JointRecord>,
    runs: Vec<(u32, u32, u32)>,
    dirty: Vec<u32>,
    whole: Vec<u32>,
    staged: Vec<u32>,
    changed: bool,
}

impl Palettes {
    pub(crate) fn new() -> Self {
        Self {
            held: HashMap::new(),
            allocs: std::collections::BTreeMap::new(),
            index: HashMap::new(),
            free: Vec::new(),
            pool: None,
            transforms: None,
            binds: None,
            pipeline: None,
            joints: 0,
            used: 0,
            at: 0,
            posed: 0,
            merged: Vec::new(),
            transform_records: Vec::new(),
            bind_records: Vec::new(),
            runs: Vec::new(),
            dirty: Vec::new(),
            whole: Vec::new(),
            staged: Vec::new(),
            changed: true,
        }
    }

    pub(crate) fn prepare(&mut self, device: &Device) {
        assert!(
            self.pipeline.is_none(),
            "a palette compute pipeline prepares once",
        );
        self.pipeline = Some(ComputePipeline::new(device, crate::program::skinning()));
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
            if !same_pose(alloc, joints, center, radius) {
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
            if same_pose(alloc, joints, center, radius)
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
        let stamp = pose_key(joints, center, radius);
        let bucket = self.index.get(&stamp)?;
        bucket
            .iter()
            .copied()
            .filter(|palette| {
                self.allocs.get(palette).is_some_and(|alloc| {
                    alloc.stamp == Some(stamp) && same_pose(alloc, joints, center, radius)
                })
            })
            .min()
    }

    fn detach(&mut self, entity: Entity) {
        let Some(palette) = self.held.remove(&entity) else {
            return;
        };
        let released = {
            let alloc = self
                .allocs
                .get_mut(&palette)
                .expect("a held entity holds its range");
            alloc.refs -= 1;
            alloc.refs == 0
        };
        if released {
            let stamp = self.allocs.get(&palette).and_then(|alloc| alloc.stamp);
            self.unindex(palette, stamp);
            let released = self
                .allocs
                .remove(&palette)
                .expect("a held entity holds its range");
            self.release(released.range);
            self.coalesce();
        }
    }

    fn fill(&mut self, palette: u32, joints: &[(Mat4, Mat4)], center: Vec3, radius: f32) -> Posed {
        let previous = self.allocs.get(&palette).and_then(|alloc| alloc.stamp);
        self.unindex(palette, previous);
        let alloc = self
            .allocs
            .get_mut(&palette)
            .expect("a claimed pose holds the range it claimed");
        let binds_changed = alloc.center != center
            || alloc.radius != radius
            || alloc.binds.len() != joints.len()
            || alloc
                .binds
                .iter()
                .zip(joints.iter())
                .any(|(held, next)| *held != next.1);
        if binds_changed {
            alloc.bind_base = bind_stamp(center, radius, joints);
        }
        alloc.center = center;
        alloc.radius = radius;
        alloc.worlds.clear();
        alloc.worlds.extend(joints.iter().map(|(world, _)| *world));
        alloc.binds.clear();
        alloc.binds.extend(joints.iter().map(|(_, bind)| *bind));
        let bounds = skinned_bounds(center, radius, &alloc.worlds, &alloc.binds);
        alloc.bounds = bounds;
        let stamp = pose_stamp(alloc.bind_base, &alloc.worlds);
        alloc.stamp = Some(stamp);
        let posed = posed_of(alloc, stamp);
        self.index(palette, Some(stamp));
        posed
    }

    fn index(&mut self, palette: u32, stamp: Option<Stamp>) {
        if let Some(stamp) = stamp {
            self.index.entry(stamp).or_default().push(palette);
        }
    }

    fn unindex(&mut self, palette: u32, stamp: Option<Stamp>) {
        let Some(stamp) = stamp else {
            return;
        };
        let Some(bucket) = self.index.get_mut(&stamp) else {
            return;
        };
        if let Some(at) = bucket.iter().position(|held| *held == palette) {
            bucket.swap_remove(at);
        }
        if bucket.is_empty() {
            self.index.remove(&stamp);
        }
    }

    pub(crate) fn commit(&mut self, device: &Device, queue: &Queue) -> Result<(), RenderFailure> {
        if !self.changed {
            return Ok(());
        }
        self.changed = false;
        if self.pipeline.is_none() {
            self.pipeline = Some(ComputePipeline::new(device, crate::program::skinning()));
        }
        self.fit(device, queue, self.used)?;
        self.posed = self.base();
        let at = self.at;
        let bases = [self.half_base(0), self.half_base(1)];
        let pool = self
            .pool
            .clone()
            .expect("a committed frame holds the buffer its poses write");
        let transforms = self
            .transforms
            .clone()
            .expect("a committed frame holds the joint transforms its poses read");
        let binds = self
            .binds
            .clone()
            .expect("a committed frame holds the inverse binds its poses read");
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
        let input = Inputs {
            queue,
            transforms: &transforms,
            binds: &binds,
        };
        let mut written = [false; HALVES];
        let mut staged = std::mem::take(&mut self.staged);
        for side in 0..HALVES {
            staged.clear();
            if side == at {
                merge_sorted(&dirty, &whole, &mut staged);
            } else {
                staged.extend_from_slice(&whole);
            }
            self.flush_side(&staged, side, bases, &input, &mut written);
        }
        for (side, written) in written.into_iter().enumerate() {
            if written {
                self.dispatch(device, queue, &pool, &transforms, &binds, side)?;
            }
        }
        for palette in &whole {
            self.allocs
                .get_mut(palette)
                .expect("a staged pose holds its range")
                .fresh = false;
        }
        self.staged = staged;
        dirty.clear();
        whole.clear();
        self.dirty = dirty;
        self.whole = whole;
        Ok(())
    }

    fn flush_side(
        &mut self,
        poses: &[u32],
        side: usize,
        bases: [u64; 2],
        input: &Inputs<'_>,
        written: &mut [bool; HALVES],
    ) {
        if poses.is_empty() {
            return;
        }
        self.transform_records.clear();
        self.bind_records.clear();
        self.runs.clear();
        for palette in poses {
            let alloc = self
                .allocs
                .get(palette)
                .expect("a staged pose holds its range");
            let from = self.transform_records.len() as u32;
            self.transform_records
                .extend(alloc.worlds.iter().copied().map(joint_record));
            self.bind_records
                .extend(alloc.binds.iter().copied().map(joint_record));
            let to = self.transform_records.len() as u32;
            match self.runs.last_mut() {
                Some(last) if last.0 + (last.2 - last.1) == *palette => last.2 = to,
                _ => self.runs.push((*palette, from, to)),
            }
        }
        for &(palette, from, to) in self.runs.iter() {
            let world_bytes =
                bytemuck::cast_slice(&self.transform_records[from as usize..to as usize]);
            let bind_bytes = bytemuck::cast_slice(&self.bind_records[from as usize..to as usize]);
            let at = bases[side] + u64::from(palette) * JOINT_BYTES;
            input.transforms.write_at(input.queue, at, world_bytes);
            input.binds.write_at(input.queue, at, bind_bytes);
        }
        for palette in poses {
            let alloc = self
                .allocs
                .get_mut(palette)
                .expect("a staged pose holds its range");
            let stamp = alloc
                .stamp
                .expect("a staged pose holds the stamp it stored");
            alloc.halves[side] = Some(stamp);
        }
        written[side] = true;
    }

    fn dispatch(
        &self,
        device: &Device,
        queue: &Queue,
        pool: &GpuBuffer,
        transforms: &GpuBuffer,
        binds: &GpuBuffer,
        side: usize,
    ) -> Result<(), RenderFailure> {
        let pipeline = self
            .pipeline
            .as_ref()
            .expect("a prepared renderer computes its skinning palettes");
        let base = self.half_base(side);
        let span = u64::from(self.joints) * JOINT_BYTES;
        let group = pipeline.bind_group(
            0,
            &[
                Binding::buffer(SKIN_WORLDS, transforms.binding(base, span)),
                Binding::buffer(SKIN_BINDS, binds.binding(base, span)),
                Binding::buffer(SKIN_PALETTES, pool.binding(base, span)),
            ],
        );
        let full = self.joints / WORKGROUP;
        assert_eq!(
            full * WORKGROUP,
            self.joints,
            "a palette pool holds whole compute workgroups",
        );
        let mut submission = Submission::new(device, "dome skinning");
        submission.dispatch(pipeline, &group, [full, 1, 1]);
        submission
            .submit(queue)
            .map_err(|failure| submission_failure(device, SubmitPoint::Palette, failure))?;
        Ok(())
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

    pub(crate) fn binding(&self) -> dome_gpu::BufferBinding<'_> {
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
                worlds: Vec::new(),
                binds: Vec::new(),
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

    fn fit(&mut self, device: &Device, queue: &Queue, joints: u32) -> Result<(), RenderFailure> {
        let alignment = device.binding_alignment().max(4);
        let half_unit = POOL_BYTES.next_multiple_of(alignment);
        let wanted = HALVES as u64 * u64::from(joints) * JOINT_BYTES;
        let held = HALVES as u64 * u64::from(self.joints) * JOINT_BYTES;
        if self.pool.is_some() && wanted <= held {
            return Ok(());
        }
        let grown = wanted
            .next_multiple_of(half_unit * HALVES as u64)
            .max(held.saturating_mul(2))
            .max(half_unit * HALVES as u64);
        let pool = GpuBuffer::new(device, "dome joint palette", grown, storage());
        let transforms = GpuBuffer::new(device, "dome joint transforms", grown, storage());
        let binds = GpuBuffer::new(device, "dome inverse binds", grown, storage());
        if let (Some(prev_pool), Some(prev_transforms), Some(prev_binds)) =
            (&self.pool, &self.transforms, &self.binds)
        {
            let mut submission = Submission::new(device, "dome palette growth");
            let span = u64::from(self.joints) * JOINT_BYTES;
            let half = grown / HALVES as u64;
            for at in 0..HALVES {
                if span > 0 {
                    let from = at as u64 * span;
                    let to = at as u64 * half;
                    submission.copy(prev_pool, from, &pool, to, span);
                    submission.copy(prev_transforms, from, &transforms, to, span);
                    submission.copy(prev_binds, from, &binds, to, span);
                }
            }
            submission
                .submit(queue)
                .map_err(|failure| submission_failure(device, SubmitPoint::Palette, failure))?;
        }
        self.joints = (grown / HALVES as u64 / JOINT_BYTES) as u32;
        self.pool = Some(pool);
        self.transforms = Some(transforms);
        self.binds = Some(binds);
        Ok(())
    }
}

fn merge_sorted(left: &[u32], right: &[u32], out: &mut Vec<u32>) {
    let mut first = 0;
    let mut second = 0;
    while first < left.len() || second < right.len() {
        let next = match (left.get(first), right.get(second)) {
            (Some(a), Some(b)) if a < b => {
                first += 1;
                *a
            }
            (Some(a), Some(b)) if b < a => {
                second += 1;
                *b
            }
            (Some(a), Some(_)) => {
                first += 1;
                second += 1;
                *a
            }
            (Some(a), None) => {
                first += 1;
                *a
            }
            (None, Some(b)) => {
                second += 1;
                *b
            }
            (None, None) => break,
        };
        out.push(next);
    }
}

fn pose_key(joints: &[(Mat4, Mat4)], center: Vec3, radius: f32) -> Stamp {
    joints
        .iter()
        .fold(bind_stamp(center, radius, joints), |stamp, (world, _)| {
            stamp.matrix(*world)
        })
}

fn same_pose(alloc: &Alloc, joints: &[(Mat4, Mat4)], center: Vec3, radius: f32) -> bool {
    alloc.center == center
        && alloc.radius == radius
        && alloc.worlds.len() == joints.len()
        && alloc
            .worlds
            .iter()
            .zip(joints)
            .all(|(held, (world, _))| *held == *world)
        && alloc
            .binds
            .iter()
            .zip(joints)
            .all(|(held, (_, bind))| *held == *bind)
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

fn pose_stamp(base: Stamp, worlds: &[Mat4]) -> Stamp {
    worlds
        .iter()
        .fold(base, |stamp, world| stamp.matrix(*world))
}

fn skinned_bounds(center: Vec3, radius: f32, worlds: &[Mat4], binds: &[Mat4]) -> (Vec3, f32) {
    let mut low = Vec3::splat(f32::INFINITY);
    let mut high = Vec3::splat(f32::NEG_INFINITY);
    for (world, bind) in worlds.iter().zip(binds) {
        let matrix = *world * *bind;
        let reached = matrix.transform_point(center);
        let reach = radius * matrix_reach(matrix);
        low = low.min(reached - Vec3::splat(reach));
        high = high.max(reached + Vec3::splat(reach));
    }
    let middle = (low + high) * 0.5;
    let reach = worlds
        .iter()
        .zip(binds)
        .fold(0.0_f32, |held, (world, bind)| {
            let matrix = *world * *bind;
            let at = matrix.transform_point(center);
            let extent = radius * matrix_reach(matrix);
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

    fn reference_bounds(center: Vec3, radius: f32, joints: &[(Mat4, Mat4)]) -> (Vec3, f32) {
        let matrices: Vec<Mat4> = joints.iter().map(|(world, bind)| *world * *bind).collect();
        let mut low = Vec3::splat(f32::INFINITY);
        let mut high = Vec3::splat(f32::NEG_INFINITY);
        for matrix in &matrices {
            let reached = matrix.transform_point(center);
            let reach = radius * matrix_reach(*matrix);
            low = low.min(reached - Vec3::splat(reach));
            high = high.max(reached + Vec3::splat(reach));
        }
        let middle = (low + high) * 0.5;
        let reach = matrices.iter().fold(0.0_f32, |held, matrix| {
            let at = matrix.transform_point(center);
            let extent = radius * matrix_reach(*matrix);
            held.max(at.distance(middle) + extent)
        });
        (middle, reach)
    }

    fn assert_approx(left: (Vec3, f32), right: (Vec3, f32), tolerance: f32) {
        assert!(
            (left.0.x - right.0.x).abs() <= tolerance
                && (left.0.y - right.0.y).abs() <= tolerance
                && (left.0.z - right.0.z).abs() <= tolerance
                && (left.1 - right.1).abs() <= tolerance,
            "{left:?} differs from {right:?}",
        );
    }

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

    #[test]
    fn pose_stamp_index_reuses_poses_and_coalesces_adjacent_batches() {
        let mut world = World::new();
        let mut palettes = Palettes::new();
        let mut last = Vec::new();
        for at in 0..64u32 {
            let entity = world.spawn();
            let joints = [
                (
                    Mat4::from_translation(Vec3::new(at as f32, 0.0, 0.0)),
                    Mat4::IDENTITY,
                ),
                (
                    Mat4::from_translation(Vec3::new(0.0, at as f32, 0.0)),
                    Mat4::IDENTITY,
                ),
                (
                    Mat4::IDENTITY,
                    Mat4::from_translation(Vec3::new(0.0, 0.0, at as f32)),
                ),
                (Mat4::IDENTITY, Mat4::IDENTITY),
            ];
            let posed = palettes.store(entity, &joints, Vec3::ZERO, 1.0);
            assert_eq!(palettes.index.get(&posed.stamp).map(Vec::len), Some(1));
            last = joints.to_vec();
        }
        let twin = world.spawn();
        let shared = palettes.store(twin, &last, Vec3::ZERO, 1.0);
        let bucket = palettes
            .index
            .get(&shared.stamp)
            .expect("a stamped pose is indexed");
        assert_eq!(bucket.len(), 1, "identical poses share one indexed range");
        let count = palettes.index.len();
        palettes.forget(twin);
        assert_eq!(palettes.index.len(), count);
        let mut merged = Vec::new();
        merge_sorted(&[0, 4, 9], &[2, 4, 10], &mut merged);
        assert_eq!(merged, [0, 2, 4, 9, 10]);
    }

    #[test]
    fn skinned_bounds_match_composed_palette_matrices() {
        let mut world = World::new();
        let entity = world.spawn();
        let center = Vec3::new(0.5, -0.25, 1.0);
        let radius = 0.75;
        let joints = [
            (
                Mat4::from_scale_rotation_translation(
                    Vec3::new(1.5, 0.5, 2.0),
                    dome_math::Quat::from_rotation_y(0.7),
                    Vec3::new(3.0, 1.0, -2.0),
                ),
                Mat4::from_translation(Vec3::new(-0.5, 0.25, 1.0)),
            ),
            (
                Mat4::from_translation(Vec3::new(-1.0, 2.0, 0.5)),
                Mat4::from_scale_rotation_translation(
                    Vec3::new(0.5, 1.5, 1.0),
                    dome_math::Quat::from_rotation_x(-0.4),
                    Vec3::new(0.25, -0.5, 0.0),
                ),
            ),
        ];
        let mut palettes = Palettes::new();
        let posed = palettes.store(entity, &joints, center, radius);
        let expected = reference_bounds(center, radius, &joints);
        assert_approx(posed.bounds, expected, 1e-4);

        let moved = [
            (
                Mat4::from_translation(Vec3::new(1.0, 3.0, -1.0)),
                joints[0].1,
            ),
            (
                Mat4::from_translation(Vec3::new(-2.0, 0.5, 4.0)),
                joints[1].1,
            ),
        ];
        let posed = palettes.store(entity, &moved, center, radius);
        let expected = reference_bounds(center, radius, &moved);
        assert_approx(posed.bounds, expected, 1e-4);
    }

    #[test]
    fn palette_growth_reports_validation_failure() {
        use dome_gpu::{Gpu, GpuRequest, GpuUnavailable};
        let gpu = match Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => return,
            Err(error) => panic!("{error}"),
        };
        let device = gpu.device();
        let queue = gpu.queue();
        let mut palettes = Palettes::new();
        palettes
            .fit(device, &queue, 1)
            .expect("the first palette allocation fits");
        device.inject_validation_failure("injected palette failure");
        let failure = palettes
            .fit(device, &queue, 65)
            .expect_err("palette growth reports its submit failure");
        assert_eq!(failure.point(), SubmitPoint::Palette);
        assert!(!failure.device_lost());
        assert!(failure.message().contains("injected palette failure"));
    }

    #[test]
    fn inverse_bind_only_changes_the_bind_stamp_and_bounds() {
        let mut world = World::new();
        let entity = world.spawn();
        let world_matrix = Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0));
        let first = [(world_matrix, Mat4::IDENTITY)];
        let second = [(
            world_matrix,
            Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        )];
        let mut palettes = Palettes::new();
        let left = palettes.store(entity, &first, Vec3::ZERO, 1.0);
        let right = palettes.store(entity, &second, Vec3::ZERO, 1.0);
        assert_ne!(left.stamp, right.stamp);
        assert_ne!(left.bounds, right.bounds);
        assert_approx(
            right.bounds,
            reference_bounds(Vec3::ZERO, 1.0, &second),
            1e-4,
        );
    }
}

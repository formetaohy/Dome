use crate::abi::JointRecord;
use dome_ecs::Entity;
use dome_gpu::{BufferBinding, BufferUsages, Device, GpuBuffer, Queue, Submission};
use dome_math::{Mat4, Transform, Vec3};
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

    pub(crate) fn transform(self, transform: Transform) -> Self {
        self.floats(&[
            transform.translation.x,
            transform.translation.y,
            transform.translation.z,
            transform.rotation.x,
            transform.rotation.y,
            transform.rotation.z,
            transform.rotation.w,
            transform.scale.x,
            transform.scale.y,
            transform.scale.z,
        ])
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

struct Held {
    range: Range,
    matrices: Vec<Mat4>,
    joints: Vec<(Transform, Mat4)>,
    center: Vec3,
    radius: f32,
    bind_base: Stamp,
    stamp: Option<Stamp>,
    bounds: (Vec3, f32),
    halves: [Option<Stamp>; HALVES],
    fresh: bool,
    epoch: u64,
}

pub(crate) struct Palettes {
    held: HashMap<Entity, Held>,
    free: Vec<Range>,
    staged: Vec<Entity>,
    epoch: u64,
    pool: Option<GpuBuffer>,
    joints: u32,
    used: u32,
    at: usize,
    posed: u32,
    stale: Vec<Entity>,
    merged: Vec<Range>,
    records: Vec<JointRecord>,
    runs: Vec<(u32, u32, u32)>,
    dirty: Vec<(u32, Entity)>,
    whole: Vec<(u32, Entity)>,
}

impl Palettes {
    pub(crate) fn new() -> Self {
        Self {
            held: HashMap::new(),
            free: Vec::new(),
            staged: Vec::new(),
            epoch: 0,
            pool: None,
            joints: 0,
            used: 0,
            at: 0,
            posed: 0,
            stale: Vec::new(),
            merged: Vec::new(),
            records: Vec::new(),
            runs: Vec::new(),
            dirty: Vec::new(),
            whole: Vec::new(),
        }
    }

    pub(crate) fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.staged.clear();
    }

    pub(crate) fn try_reuse(
        &mut self,
        entity: Entity,
        joints: &[(Transform, Mat4)],
        center: Vec3,
        radius: f32,
    ) -> Option<Posed> {
        let epoch = self.epoch;
        let held = self.held.get_mut(&entity)?;
        if held.joints.as_slice() != joints || held.center != center || held.radius != radius {
            return None;
        }
        let stamp = held.stamp?;
        let posed = Posed {
            skinning: Skinning {
                palette: held.range.palette,
                joints: held.range.joints,
            },
            bounds: held.bounds,
            stamp,
        };
        held.epoch = epoch;
        self.staged.push(entity);
        Some(posed)
    }

    pub(crate) fn store(
        &mut self,
        entity: Entity,
        joints: &[(Transform, Mat4)],
        center: Vec3,
        radius: f32,
    ) -> Posed {
        assert!(
            !joints.is_empty(),
            "a skinned instance poses at least one joint",
        );
        let wanted = joints.len() as u32;
        match self.held.get(&entity) {
            Some(held) if held.range.joints == wanted => {}
            Some(held) => {
                let range = held.range;
                self.release(range);
                self.claim(entity, wanted);
            }
            None => self.claim(entity, wanted),
        }
        let epoch = self.epoch;
        let (skinning, stamp, bounds) = {
            let held = self
                .held
                .get_mut(&entity)
                .expect("a claimed pose holds the range it claimed");
            let binds_changed = held.center != center
                || held.radius != radius
                || held.joints.len() != joints.len()
                || held
                    .joints
                    .iter()
                    .zip(joints.iter())
                    .any(|(held, next)| held.1 != next.1);
            if binds_changed {
                held.bind_base = bind_stamp(center, radius, joints);
            }
            held.center = center;
            held.radius = radius;
            held.joints.clear();
            held.joints.extend_from_slice(joints);
            held.matrices.clear();
            held.matrices.extend(
                joints
                    .iter()
                    .map(|(transform, bind)| transform.matrix() * *bind),
            );
            let bounds = skinned_bounds(center, radius, &held.matrices);
            held.bounds = bounds;
            let stamp = pose_stamp(held.bind_base, joints);
            held.stamp = Some(stamp);
            held.epoch = epoch;
            (
                Skinning {
                    palette: held.range.palette,
                    joints: held.range.joints,
                },
                stamp,
                bounds,
            )
        };
        self.staged.push(entity);
        Posed {
            skinning,
            bounds,
            stamp,
        }
    }

    pub(crate) fn commit(&mut self, device: &Device, queue: &Queue) {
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
        for entity in self.staged.iter() {
            let Some(slot) = self.held.get(entity) else {
                continue;
            };
            let Some(stamp) = slot.stamp else {
                continue;
            };
            if !slot.fresh && slot.halves[at] == Some(stamp) {
                continue;
            }
            if slot.fresh {
                whole.push((slot.range.palette, *entity));
            } else {
                dirty.push((slot.range.palette, *entity));
            }
        }
        self.staged.clear();
        dirty.sort_unstable_by_key(|(palette, _)| *palette);
        whole.sort_unstable_by_key(|(palette, _)| *palette);
        self.flush(&dirty, &[at], bases, queue, &pool);
        self.flush(&whole, &[0, 1], bases, queue, &pool);
        dirty.clear();
        whole.clear();
        self.dirty = dirty;
        self.whole = whole;
    }

    fn flush(
        &mut self,
        poses: &[(u32, Entity)],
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
        for (palette, entity) in poses {
            let slot = self
                .held
                .get_mut(entity)
                .expect("a staged pose holds its range");
            let from = self.records.len() as u32;
            self.records
                .extend(slot.matrices.iter().copied().map(joint_record));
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
        for (_, entity) in poses {
            let slot = self
                .held
                .get_mut(entity)
                .expect("a staged pose holds its range");
            let stamp = slot.stamp.expect("a staged pose holds the stamp it stored");
            for side in sides {
                slot.halves[*side] = Some(stamp);
            }
            slot.fresh = false;
        }
    }

    fn sweep_stale(&mut self, except: Entity) {
        let mut stale = std::mem::take(&mut self.stale);
        stale.clear();
        for (entity, held) in &self.held {
            if *entity != except && held.epoch != self.epoch {
                stale.push(*entity);
            }
        }
        for entity in stale.drain(..) {
            if let Some(released) = self.held.remove(&entity) {
                self.release(released.range);
            }
        }
        self.stale = stale;
        self.coalesce();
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

    fn claim(&mut self, entity: Entity, joints: u32) {
        let range = match self.take(joints) {
            Some(range) => range,
            None => {
                self.sweep_stale(entity);
                match self.take(joints) {
                    Some(range) => range,
                    None => {
                        let range = Range {
                            palette: self.used,
                            joints,
                        };
                        self.used += joints;
                        range
                    }
                }
            }
        };
        let epoch = self.epoch;
        self.held.insert(
            entity,
            Held {
                range,
                matrices: Vec::new(),
                joints: Vec::new(),
                center: Vec3::ZERO,
                radius: 0.0,
                bind_base: Stamp::new(),
                stamp: None,
                bounds: (Vec3::ZERO, 0.0),
                halves: [None; HALVES],
                fresh: true,
                epoch,
            },
        );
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

fn bind_stamp(center: Vec3, radius: f32, joints: &[(Transform, Mat4)]) -> Stamp {
    joints.iter().fold(
        Stamp::new().point(center).reach(radius),
        |stamp, (_, bind)| stamp.matrix(*bind),
    )
}

fn pose_stamp(base: Stamp, joints: &[(Transform, Mat4)]) -> Stamp {
    joints
        .iter()
        .fold(base, |stamp, (transform, _)| stamp.transform(*transform))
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

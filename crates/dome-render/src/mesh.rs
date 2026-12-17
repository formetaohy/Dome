use crate::abi::{PackedMorphRecord, PackedSkinRecord, PackedVertexRecord};
use crate::cook::{Cluster, CookedMesh};
use crate::failure::{RenderFailure, SubmitPoint};
use crate::packing;
use crate::stats::Footprint;
use crate::watermark::Watermark;
use dome_ecs::{State, StateHasher};
use dome_gpu::{BufferUsages, Device, GpuBuffer, Queue, Submission};
use dome_math::Vec3;
use std::collections::VecDeque;
use std::fmt::{self, Display, Formatter};
use std::mem::size_of;

const VERTEX_BYTES: u64 = size_of::<PackedVertexRecord>() as u64;
const SKIN_BYTES: u64 = size_of::<PackedSkinRecord>() as u64;
const MORPH_BYTES: u64 = size_of::<PackedMorphRecord>() as u64;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MorphTarget {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
}
const INDEX_BYTES: u64 = size_of::<u32>() as u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryError {
    Arena { bytes: u64, limit: u64 },
}

impl Display for GeometryError {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Arena { bytes, limit } => write!(
                out,
                "the geometry of a scene spans {bytes} bytes where the device holds {limit}"
            ),
        }
    }
}

impl std::error::Error for GeometryError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mesh {
    index: u32,
    generation: u64,
    fingerprint: u64,
}

impl Mesh {
    pub(crate) fn index(self) -> u32 {
        self.index
    }

    #[cfg(test)]
    pub(crate) fn independent(index: u32) -> Self {
        Self {
            index,
            generation: 1,
            fingerprint: u64::from(index),
        }
    }

    #[cfg(test)]
    pub(crate) fn simulated(index: u32, generation: u64, fingerprint: u64) -> Self {
        Self {
            index,
            generation,
            fingerprint,
        }
    }
}

impl State for Mesh {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.fingerprint);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub first: u32,
    pub count: u32,
    pub index_first: u32,
    pub index_count: u32,
    pub skin_first: u32,
    pub skin_count: u32,
    pub joint_bound: u32,
    pub center: Vec3,
    pub radius: f32,
    pub lod_first: [u32; 4],
    pub lod_count: [u32; 4],
    pub lod_index_first: [u32; 4],
    pub lod_index_count: [u32; 4],
    pub lod_error: [f32; 4],
    pub lod_clusters: [u32; 4],
    pub lod_skin_first: [u32; 4],
    pub morph_firsts: [u32; 4],
    pub morph_count: u32,
    pub morph_weights: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
struct Block {
    first: u32,
    count: u32,
}

#[derive(Clone)]
struct Arena {
    end: u32,
    free: Vec<Block>,
}

impl Arena {
    fn new() -> Self {
        Self {
            end: 0,
            free: Vec::new(),
        }
    }

    fn claim(&mut self, count: u32) -> Block {
        assert!(count > 0, "a claimed span holds no record");
        if let Some(at) = self.free.iter().position(|held| held.count >= count) {
            let held = self.free.swap_remove(at);
            if held.count == count {
                return held;
            }
            self.free.push(Block {
                first: held.first + count,
                count: held.count - count,
            });
            return Block {
                first: held.first,
                count,
            };
        }
        let claimed = Block {
            first: self.end,
            count,
        };
        self.end += count;
        claimed
    }

    fn head(&self, count: u64) -> Option<u64> {
        if self.free.iter().any(|held| u64::from(held.count) >= count) {
            return None;
        }
        Some(u64::from(self.end) + count)
    }

    fn live(&self) -> u32 {
        self.end - self.free.iter().map(|held| held.count).sum::<u32>()
    }

    fn tail(&self) -> u32 {
        match self.free.last() {
            Some(held) if held.first + held.count == self.end => held.count,
            _ => 0,
        }
    }

    fn trim(&mut self) -> u32 {
        if self.tail() > 0 {
            self.end -= self.tail();
            self.free.pop();
        }
        self.end
    }

    fn release(&mut self, block: Block) {
        self.free.push(block);
        self.free.sort_unstable_by_key(|held| held.first);
        let mut merged: Vec<Block> = Vec::with_capacity(self.free.len());
        for held in self.free.drain(..) {
            match merged.last_mut() {
                Some(last) if last.first + last.count == held.first => last.count += held.count,
                _ => merged.push(held),
            }
        }
        self.free = merged;
    }
}

struct Slot {
    generation: u64,
    fingerprint: u64,
    geometry: Option<Geometry>,
    clusters: Vec<Cluster>,
}

struct Pending {
    index: u32,
    geometry: Geometry,
    vertices: Vec<PackedVertexRecord>,
    indices: Vec<u32>,
    skin: Option<Vec<PackedSkinRecord>>,
    morphs: Vec<PackedMorphRecord>,
    lods: Vec<PendingLod>,
    clusters: Vec<Cluster>,
    written_vertices: u32,
    written_indices: u32,
    written_skins: u32,
    written_morphs: u32,
}

struct PendingLod {
    vertices: Vec<PackedVertexRecord>,
    indices: Vec<u32>,
    skins: Vec<PackedSkinRecord>,
    written_vertices: u32,
    written_indices: u32,
    written_skins: u32,
}

impl Pending {
    fn new(index: u32, geometry: Geometry, cooked: &CookedMesh) -> Self {
        let mut pending_lods = Vec::with_capacity(cooked.lods().len());
        for lod in cooked.lods() {
            pending_lods.push(PendingLod {
                vertices: packing::pack_vertices(&lod.vertices),
                indices: lod.indices.clone(),
                skins: packing::pack_skins(&lod.skins),
                written_vertices: 0,
                written_indices: 0,
                written_skins: 0,
            });
        }
        Self {
            index,
            geometry,
            vertices: packing::pack_vertices(cooked.vertices()),
            indices: cooked.render_indices().to_vec(),
            skin: cooked.skin().map(packing::pack_skins),
            morphs: packing::pack_morphs(cooked.morphs(), cooked.vertices().len()),
            lods: pending_lods,
            clusters: cooked.clusters().to_vec(),
            written_vertices: 0,
            written_indices: 0,
            written_skins: 0,
            written_morphs: 0,
        }
    }

    fn finished(&self) -> bool {
        self.written_vertices as usize == self.vertices.len()
            && self.written_indices as usize == self.indices.len()
            && self.lods.iter().all(|held| {
                held.written_vertices as usize == held.vertices.len()
                    && held.written_indices as usize == held.indices.len()
                    && held.written_skins as usize == held.skins.len()
            })
            && self
                .skin
                .as_ref()
                .is_none_or(|skin| self.written_skins as usize == skin.len())
            && self.written_morphs as usize == self.morphs.len()
    }
}

struct Pool {
    buffer: GpuBuffer,
    capacity: u32,
    arena: Arena,
    record: u64,
    label: &'static str,
    usage: BufferUsages,
    max: u32,
    watermark: Watermark,
}

impl Pool {
    fn new(
        device: &Device,
        label: &'static str,
        record: u64,
        usage: BufferUsages,
        max: u32,
    ) -> Self {
        let usage = usage | BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
        Self {
            buffer: GpuBuffer::new(device, label, record, usage),
            capacity: 1,
            arena: Arena::new(),
            record,
            label,
            usage,
            max,
            watermark: Watermark::new(),
        }
    }

    fn buffer(&self) -> &GpuBuffer {
        &self.buffer
    }

    fn whole(&self) -> dome_gpu::BufferBinding<'_> {
        self.buffer.binding(0, self.buffer.size())
    }

    fn claim(&mut self, records: u32) -> Block {
        self.arena.claim(records)
    }

    fn release(&mut self, block: Block) {
        self.arena.release(block);
    }

    fn check(&self, records: u64) -> Result<(), GeometryError> {
        let Some(held) = self.arena.head(records) else {
            return Ok(());
        };
        if held <= u64::from(self.max) {
            return Ok(());
        }
        Err(GeometryError::Arena {
            bytes: held * self.record,
            limit: u64::from(self.max) * self.record,
        })
    }

    fn fit(&mut self, device: &Device, queue: &Queue) -> Result<(), RenderFailure> {
        let needed = self.arena.end;
        if needed <= self.capacity {
            return Ok(());
        }
        let capacity = grown(needed, self.max);
        if capacity > self.capacity {
            self.resize(device, queue, capacity)?;
        }
        Ok(())
    }

    fn reclaim(&mut self, device: &Device, queue: &Queue) -> Result<(), RenderFailure> {
        if !self.watermark.due(self.resident(), self.used()) {
            return Ok(());
        }
        let capacity = self.arena.trim().max(1);
        if capacity < self.capacity {
            self.resize(device, queue, capacity)?;
        }
        Ok(())
    }

    fn resident(&self) -> u64 {
        u64::from(self.capacity) * self.record
    }

    fn used(&self) -> u64 {
        u64::from(self.arena.live()) * self.record
    }

    fn resize(
        &mut self,
        device: &Device,
        queue: &Queue,
        capacity: u32,
    ) -> Result<(), RenderFailure> {
        let carried = self.capacity.min(capacity);
        let buffer = GpuBuffer::new(
            device,
            self.label,
            u64::from(capacity) * self.record,
            self.usage,
        );
        if carried > 0 {
            let mut migration = Submission::new(device, "dome geometry migration");
            migration.copy(
                &self.buffer,
                0,
                &buffer,
                0,
                u64::from(carried) * self.record,
            );
            migration.submit(queue).map_err(|failure| {
                crate::failure::submission_failure(device, SubmitPoint::Mesh, failure)
            })?;
        }
        self.buffer = buffer;
        self.capacity = capacity;
        Ok(())
    }
}

pub(crate) struct MeshLibrary {
    device: Device,
    vertices: Pool,
    skins: Pool,
    morphs: Pool,
    indices: Pool,
    slots: Vec<Slot>,
    free: Vec<u32>,
    pending: VecDeque<Pending>,
    generation: u64,
}

impl MeshLibrary {
    pub(crate) fn new(device: &Device) -> Self {
        let buffer_bytes = device.limits().max_buffer_size;
        let binding_bytes = buffer_bytes.min(device.limits().max_storage_buffer_binding_size);
        Self {
            device: device.clone(),
            vertices: Pool::new(
                device,
                "dome mesh vertices",
                VERTEX_BYTES,
                BufferUsages::STORAGE,
                records_of(binding_bytes, VERTEX_BYTES),
            ),
            skins: Pool::new(
                device,
                "dome skin vertices",
                SKIN_BYTES,
                BufferUsages::STORAGE,
                records_of(binding_bytes, SKIN_BYTES),
            ),
            morphs: Pool::new(
                device,
                "dome morph vertices",
                MORPH_BYTES,
                BufferUsages::STORAGE,
                records_of(binding_bytes, MORPH_BYTES),
            ),
            indices: Pool::new(
                device,
                "dome mesh indices",
                INDEX_BYTES,
                BufferUsages::INDEX,
                records_of(buffer_bytes, INDEX_BYTES),
            ),
            slots: Vec::new(),
            free: Vec::new(),
            pending: VecDeque::new(),
            generation: 0,
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn add_cooked(&mut self, cooked: &CookedMesh) -> Result<Mesh, GeometryError> {
        self.validate(cooked)?;
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                self.slots.push(Slot {
                    generation: 1,
                    fingerprint: 0,
                    geometry: None,
                    clusters: Vec::new(),
                });
                self.slots.len() as u32 - 1
            }
        };
        self.cancel(index);
        let generation = self.slots[index as usize].generation;
        let fingerprint = cooked.fingerprint();
        self.stage(index, cooked);
        self.slots[index as usize].fingerprint = fingerprint;
        Ok(Mesh {
            index,
            generation,
            fingerprint,
        })
    }

    pub(crate) fn remove(&mut self, mesh: Mesh) {
        self.bump();
        self.checked(mesh);
        self.cancel(mesh.index);
        if let Some(geometry) = self.slots[mesh.index as usize].geometry.take() {
            self.return_spans(geometry);
        }
        self.slots[mesh.index as usize].clusters.clear();
        self.retire(mesh.index);
    }

    pub(crate) fn update(
        &mut self,
        mesh: Mesh,
        cooked: &CookedMesh,
    ) -> Result<Mesh, GeometryError> {
        self.checked(mesh);
        self.validate(cooked)?;
        self.cancel(mesh.index);
        let fingerprint = cooked.fingerprint();
        self.stage(mesh.index, cooked);
        self.slots[mesh.index as usize].fingerprint = fingerprint;
        Ok(Mesh {
            index: mesh.index,
            generation: mesh.generation,
            fingerprint,
        })
    }

    fn checked(&self, mesh: Mesh) -> &Slot {
        self.slots
            .get(mesh.index as usize)
            .filter(|slot| {
                slot.generation == mesh.generation && slot.fingerprint == mesh.fingerprint
            })
            .unwrap_or_else(|| panic!("mesh {} holds no geometry", mesh.index))
    }

    fn retire(&mut self, index: u32) {
        let slot = &mut self.slots[index as usize];
        slot.generation = slot
            .generation
            .checked_add(1)
            .unwrap_or_else(|| panic!("mesh {index} exhausts its generations"));
        self.free.push(index);
    }

    fn stage(&mut self, index: u32, cooked: &CookedMesh) {
        self.bump();
        let vertices = cooked.vertices();
        let first = self.vertices.claim(vertices.len() as u32).first;
        let index_first = self
            .indices
            .claim(cooked.render_indices().len() as u32)
            .first;
        let (skin_first, skin_count) = match cooked.skin() {
            None => (0, 0),
            Some(skin) => (self.skins.claim(skin.len() as u32).first, skin.len() as u32),
        };
        let mut morph_firsts = [0u32; 4];
        let morph_count = cooked.morphs().len() as u32;
        if !cooked.morphs().is_empty() {
            morph_firsts[0] = self.morphs.claim(vertices.len() as u32 * 4).first;
        }
        let cluster_counts = cooked.lod_cluster_counts();
        let mut lod_first = [first; 4];
        let mut lod_count = [vertices.len() as u32, 0, 0, 0];
        let mut lod_index_first = [index_first; 4];
        let mut lod_index_count = [cooked.render_indices().len() as u32, 0, 0, 0];
        let lod_error = cooked.lod_errors();
        let mut lod_clusters = [cluster_counts[0], 0, 0, 0];
        let mut lod_skin_first = [skin_first; 4];
        for (level, held) in cooked.lods().iter().enumerate() {
            let at = level + 1;
            lod_first[at] = self.vertices.claim(held.vertices.len() as u32).first;
            lod_index_first[at] = self.indices.claim(held.indices.len() as u32).first;
            lod_count[at] = held.vertices.len() as u32;
            lod_index_count[at] = held.indices.len() as u32;
            lod_clusters[at] = cluster_counts[at];
            if !held.morphs.is_empty() {
                morph_firsts[at] = self.morphs.claim(held.vertices.len() as u32 * 4).first;
            }
            if cooked.skin().is_some() {
                lod_skin_first[at] = self.skins.claim(held.skins.len() as u32).first;
            }
        }
        let geometry = Geometry {
            first,
            count: vertices.len() as u32,
            index_first,
            index_count: cooked.render_indices().len() as u32,
            skin_first,
            skin_count,
            joint_bound: cooked.joint_bound(),
            center: cooked.center(),
            radius: cooked.radius(),
            lod_first,
            lod_count,
            lod_index_first,
            lod_index_count,
            lod_error,
            lod_clusters,
            lod_skin_first,
            morph_firsts,
            morph_count,
            morph_weights: cooked.weights(),
        };
        self.pending
            .push_back(Pending::new(index, geometry, cooked));
    }

    fn cancel(&mut self, index: u32) {
        let Some(at) = self.pending.iter().position(|held| held.index == index) else {
            return;
        };
        let held = self
            .pending
            .remove(at)
            .expect("a positioned upload leaves the queue");
        self.return_spans(held.geometry);
    }

    pub(crate) fn advance(
        &mut self,
        queue: &Queue,
        mut budget: u64,
    ) -> Result<(u32, u32), RenderFailure> {
        self.vertices.fit(&self.device, queue)?;
        self.skins.fit(&self.device, queue)?;
        self.morphs.fit(&self.device, queue)?;
        self.indices.fit(&self.device, queue)?;
        if self.pending.is_empty() {
            return Ok((0, 0));
        }
        let mut added = 0;
        let mut updated = 0;
        loop {
            let finished = self.pending.front().is_some_and(|front| front.finished());
            if !finished && budget == 0 {
                break;
            }
            let Some(front) = self.pending.front_mut() else {
                break;
            };
            pour(
                self.vertices.buffer(),
                queue,
                &front.vertices,
                &mut front.written_vertices,
                front.geometry.first,
                VERTEX_BYTES,
                &mut budget,
            );
            pour(
                self.indices.buffer(),
                queue,
                &front.indices,
                &mut front.written_indices,
                front.geometry.index_first,
                INDEX_BYTES,
                &mut budget,
            );
            if let Some(skin) = front.skin.as_ref() {
                pour(
                    self.skins.buffer(),
                    queue,
                    skin,
                    &mut front.written_skins,
                    front.geometry.skin_first,
                    SKIN_BYTES,
                    &mut budget,
                );
            }
            pour(
                self.morphs.buffer(),
                queue,
                &front.morphs,
                &mut front.written_morphs,
                front.geometry.morph_firsts[0],
                MORPH_BYTES,
                &mut budget,
            );
            for (level, held) in front.lods.iter_mut().enumerate() {
                let at = level + 1;
                pour(
                    self.vertices.buffer(),
                    queue,
                    &held.vertices,
                    &mut held.written_vertices,
                    front.geometry.lod_first[at],
                    VERTEX_BYTES,
                    &mut budget,
                );
                pour(
                    self.indices.buffer(),
                    queue,
                    &held.indices,
                    &mut held.written_indices,
                    front.geometry.lod_index_first[at],
                    INDEX_BYTES,
                    &mut budget,
                );
                pour(
                    self.skins.buffer(),
                    queue,
                    &held.skins,
                    &mut held.written_skins,
                    front.geometry.lod_skin_first[at],
                    SKIN_BYTES,
                    &mut budget,
                );
            }
            if !front.finished() {
                break;
            }
            let pending = self
                .pending
                .pop_front()
                .expect("a finished upload fronts the queue");
            if let Some(previous) = self.slots[pending.index as usize]
                .geometry
                .replace(pending.geometry)
            {
                self.return_spans(previous);
                updated += 1;
            } else {
                added += 1;
            }
            self.slots[pending.index as usize].clusters = pending.clusters;
            self.bump();
        }
        Ok((added, updated))
    }

    pub(crate) fn reclaim(&mut self, queue: &Queue) -> Result<(), RenderFailure> {
        if !self.pending.is_empty() {
            return Ok(());
        }
        self.vertices.reclaim(&self.device, queue)?;
        self.skins.reclaim(&self.device, queue)?;
        self.morphs.reclaim(&self.device, queue)?;
        self.indices.reclaim(&self.device, queue)?;
        Ok(())
    }

    pub(crate) fn footprint(&self) -> Footprint {
        let staged = self
            .pending
            .iter()
            .map(|held| {
                held.vertices.len() as u64 * VERTEX_BYTES
                    + held.indices.len() as u64 * INDEX_BYTES
                    + held
                        .skin
                        .as_ref()
                        .map_or(0, |skin| skin.len() as u64 * SKIN_BYTES)
                    + held.morphs.len() as u64 * MORPH_BYTES
            })
            .sum::<u64>();
        let resident = self.vertices.resident()
            + self.skins.resident()
            + self.morphs.resident()
            + self.indices.resident();
        let used =
            self.vertices.used() + self.skins.used() + self.morphs.used() + self.indices.used();
        Footprint::of(resident + staged, used + staged)
    }

    fn validate(&self, cooked: &CookedMesh) -> Result<(), GeometryError> {
        if let Some(skin) = cooked.skin() {
            self.skins.check(skin.len() as u64)?;
        }
        if !cooked.morphs().is_empty() {
            self.morphs.check(cooked.vertices().len() as u64 * 4)?;
        }
        self.vertices.check(cooked.vertices().len() as u64)?;
        self.indices.check(cooked.render_indices().len() as u64)?;
        Ok(())
    }

    fn return_spans(&mut self, geometry: Geometry) {
        self.vertices.release(Block {
            first: geometry.first,
            count: geometry.count,
        });
        self.indices.release(Block {
            first: geometry.index_first,
            count: geometry.index_count,
        });
        if geometry.skin_count > 0 {
            self.skins.release(Block {
                first: geometry.skin_first,
                count: geometry.skin_count,
            });
        }
        if geometry.morph_count > 0 {
            for level in 0..4 {
                if geometry.lod_count[level] > 0 {
                    self.morphs.release(Block {
                        first: geometry.morph_firsts[level],
                        count: geometry.lod_count[level] * 4,
                    });
                }
            }
        }
        for level in 1..4 {
            if geometry.lod_count[level] > 0 {
                self.vertices.release(Block {
                    first: geometry.lod_first[level],
                    count: geometry.lod_count[level],
                });
                self.indices.release(Block {
                    first: geometry.lod_index_first[level],
                    count: geometry.lod_index_count[level],
                });
                if geometry.skin_count > 0 {
                    self.skins.release(Block {
                        first: geometry.lod_skin_first[level],
                        count: geometry.lod_count[level],
                    });
                }
            }
        }
    }

    pub(crate) fn published(&self, mesh: Mesh) -> bool {
        self.slots.get(mesh.index as usize).is_some_and(|slot| {
            slot.generation == mesh.generation
                && slot.fingerprint == mesh.fingerprint
                && slot.geometry.is_some()
        })
    }

    pub(crate) fn geometry(&self, mesh: Mesh) -> &Geometry {
        self.checked(mesh)
            .geometry
            .as_ref()
            .unwrap_or_else(|| panic!("mesh {} holds no geometry", mesh.index))
    }

    pub(crate) fn clusters(&self, mesh: Mesh) -> &[Cluster] {
        &self.checked(mesh).clusters
    }

    pub(crate) fn vertex_binding(&self) -> dome_gpu::BufferBinding<'_> {
        self.vertices.whole()
    }

    pub(crate) fn index_binding(&self) -> dome_gpu::BufferBinding<'_> {
        self.indices.whole()
    }

    pub(crate) fn skin_binding(&self) -> dome_gpu::BufferBinding<'_> {
        self.skins.whole()
    }

    pub(crate) fn morph_binding(&self) -> dome_gpu::BufferBinding<'_> {
        self.morphs.whole()
    }
}

fn records_of(bytes: u64, record: u64) -> u32 {
    (bytes / record).min(u64::from(u32::MAX)) as u32
}

fn pour<T: bytemuck::Pod>(
    buffer: &GpuBuffer,
    queue: &Queue,
    data: &[T],
    written: &mut u32,
    base: u32,
    bytes: u64,
    budget: &mut u64,
) {
    let remaining = data.len() as u32 - *written;
    if remaining == 0 || *budget == 0 {
        return;
    }
    let count = (*budget / bytes).min(u64::from(remaining)).max(1) as u32;
    let first = *written;
    buffer.write_at(
        queue,
        (u64::from(base) + u64::from(first)) * bytes,
        bytemuck::cast_slice(&data[first as usize..(first + count) as usize]),
    );
    *written += count;
    *budget = budget.saturating_sub(u64::from(count) * bytes);
}

fn grown(records: u32, cap: u32) -> u32 {
    records
        .checked_next_power_of_two()
        .unwrap_or(u32::MAX)
        .min(cap)
}

const _: () = assert!(
    size_of::<PackedVertexRecord>() == 36 && size_of::<PackedSkinRecord>() == 12,
    "the packed geometry records keep the spans their shaders read",
);

#[cfg(test)]
mod tests {
    use super::*;

    fn state_digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn mesh_pool_growth_reports_validation_failure() {
        use dome_gpu::{Gpu, GpuRequest, GpuUnavailable};
        let gpu = match Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => return,
            Err(error) => panic!("{error}"),
        };
        let device = gpu.device();
        let queue = gpu.queue();
        let vertex = |position: [f32; 3]| crate::Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
            color: [1.0; 4],
            tangent: [1.0, 0.0, 0.0, 1.0],
        };
        let vertices = [
            vertex([0.0, 0.0, 0.0]),
            vertex([1.0, 0.0, 0.0]),
            vertex([0.0, 1.0, 0.0]),
        ];
        let cooked = CookedMesh::cook(&vertices, &[0, 1, 2], None, &[], [0.0; 4]);
        let mut meshes = MeshLibrary::new(device);
        meshes
            .add_cooked(&cooked)
            .expect("the test mesh stages inside its arena");
        device.inject_validation_failure("injected mesh pool failure");
        let failure = meshes
            .advance(&queue, u64::MAX)
            .expect_err("mesh pool growth reports its submit failure");
        assert_eq!(failure.point(), SubmitPoint::Mesh);
        assert!(!failure.device_lost());
        assert!(failure.message().contains("injected mesh pool failure"));
    }

    #[test]
    fn mesh_state_ignores_slot_allocation_order() {
        let first = Mesh::simulated(0, 1, 42);
        let second = Mesh::simulated(9, 17, 42);
        assert_eq!(state_digest(&first), state_digest(&second));
        assert_ne!(
            state_digest(&first),
            state_digest(&Mesh::simulated(0, 1, 43))
        );
    }
}

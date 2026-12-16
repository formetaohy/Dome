use crate::abi::{
    PackedMorphRecord, PackedSkinRecord, PackedVertexRecord, SkinVertexRecord, Vertex,
};
use crate::packing;
use crate::stats::Footprint;
use crate::watermark::Watermark;
use dome_ecs::{State, StateHasher};
use dome_gpu::{BufferUsages, Device, GpuBuffer, Queue, Submission};
use dome_math::{Aabb, Vec3};
use std::collections::{HashMap, VecDeque};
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cluster {
    pub index_first: u32,
    pub index_count: u32,
    pub center: Vec3,
    pub radius: f32,
    pub axis: Vec3,
    pub sin: f32,
    pub joints: [u32; 8],
    pub joint_count: u32,
}

pub(crate) const CLUSTER_TRIANGLES: usize = 64;
const LOD_MIN_TRIANGLES: usize = 512;
const LOD_CELLS: f32 = 24.0;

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

    fn fit(&mut self, device: &Device, queue: &Queue) {
        let needed = self.arena.end;
        if needed <= self.capacity {
            return;
        }
        let capacity = grown(needed, self.max);
        if capacity > self.capacity {
            self.resize(device, queue, capacity);
        }
    }

    fn reclaim(&mut self, device: &Device, queue: &Queue) {
        if !self.watermark.due(self.resident(), self.used()) {
            return;
        }
        let capacity = self.arena.trim().max(1);
        if capacity < self.capacity {
            self.resize(device, queue, capacity);
        }
    }

    fn resident(&self) -> u64 {
        u64::from(self.capacity) * self.record
    }

    fn used(&self) -> u64 {
        u64::from(self.arena.live()) * self.record
    }

    fn resize(&mut self, device: &Device, queue: &Queue, capacity: u32) {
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
            migration
                .submit(queue)
                .unwrap_or_else(|failure| panic!("{failure}"));
        }
        self.buffer = buffer;
        self.capacity = capacity;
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

    pub(crate) fn add(
        &mut self,
        vertices: &[Vertex],
        indices: &[u32],
    ) -> Result<Mesh, GeometryError> {
        self.add_with_skin(vertices, indices, None, &[], [0.0; 4])
    }

    pub(crate) fn add_skinned(
        &mut self,
        vertices: &[Vertex],
        indices: &[u32],
        skin: &[SkinVertexRecord],
    ) -> Result<Mesh, GeometryError> {
        assert_eq!(
            vertices.len(),
            skin.len(),
            "a mesh of {} vertices holds {} skin weights",
            vertices.len(),
            skin.len(),
        );
        assert!(
            !skin.is_empty(),
            "a skinned mesh of no vertex names no geometry",
        );
        self.add_with_skin(vertices, indices, Some(skin), &[], [0.0; 4])
    }

    pub(crate) fn add_morphed(
        &mut self,
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
        morphs: &[MorphTarget],
        weights: [f32; 4],
    ) -> Result<Mesh, GeometryError> {
        self.add_with_skin(vertices, indices, skin, morphs, weights)
    }

    fn add_with_skin(
        &mut self,
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
        morphs: &[MorphTarget],
        weights: [f32; 4],
    ) -> Result<Mesh, GeometryError> {
        Self::shape(vertices, indices);
        self.validate(vertices, indices, skin, morphs)?;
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
        let fingerprint = mesh_fingerprint(vertices, indices, skin, morphs, weights);
        self.stage(index, vertices, indices, skin, morphs, weights);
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
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
    ) -> Result<Mesh, GeometryError> {
        Self::shape(vertices, indices);
        if let Some(skin) = skin {
            assert_eq!(
                vertices.len(),
                skin.len(),
                "a mesh of {} vertices holds {} skin weights",
                vertices.len(),
                skin.len(),
            );
            assert!(
                !skin.is_empty(),
                "a skinned mesh of no vertex names no geometry",
            );
        }
        self.checked(mesh);
        self.validate(vertices, indices, skin, &[])?;
        self.cancel(mesh.index);
        let fingerprint = mesh_fingerprint(vertices, indices, skin, &[], [0.0; 4]);
        self.stage(mesh.index, vertices, indices, skin, &[], [0.0; 4]);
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

    fn stage(
        &mut self,
        index: u32,
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
        morphs: &[MorphTarget],
        weights: [f32; 4],
    ) {
        self.bump();
        let (center, mut radius) = Self::bounds(vertices);
        let span = Self::morph_span(morphs, weights);
        radius += span;
        let (ordered, mut clusters) = partition(vertices, indices, skin);
        for cluster in &mut clusters {
            cluster.radius += span;
        }
        let mut levels: Vec<Lod> = Vec::new();
        if indices.len() / 3 >= LOD_MIN_TRIANGLES {
            let mut current: Option<(Vec<Vertex>, Vec<u32>, Vec<SkinVertexRecord>)> = None;
            let mut error = 0.0f32;
            for level in 0..3u32 {
                let (source_vertices, source_indices, source_skins): (
                    &[Vertex],
                    &[u32],
                    Option<&[SkinVertexRecord]>,
                ) = match &current {
                    Some((held_vertices, held_indices, held_skins)) => (
                        held_vertices,
                        held_indices,
                        skin.map(|_| held_skins.as_slice()),
                    ),
                    None => (vertices, indices, skin),
                };
                let source_morphs: &[MorphTarget] = match levels.last() {
                    Some(previous) => &previous.morphs,
                    None => morphs,
                };
                let cells = LOD_CELLS / (1u32 << level) as f32;
                let Some(mut held) = simplify(
                    source_vertices,
                    source_indices,
                    center,
                    radius,
                    cells,
                    source_morphs,
                    source_skins,
                ) else {
                    break;
                };
                error += held.error;
                held.error = error;
                for cluster in &mut held.clusters {
                    cluster.radius += span;
                }
                current = Some((
                    held.vertices.clone(),
                    held.indices.clone(),
                    held.skins.clone(),
                ));
                levels.push(held);
            }
        }
        let first = self.vertices.claim(vertices.len() as u32).first;
        let index_first = self.indices.claim(indices.len() as u32).first;
        let (skin_first, skin_count) = match skin {
            None => (0, 0),
            Some(skin) => (self.skins.claim(skin.len() as u32).first, skin.len() as u32),
        };
        let mut morph_firsts = [0u32; 4];
        let morph_count = morphs.len() as u32;
        if !morphs.is_empty() {
            morph_firsts[0] = self.morphs.claim(vertices.len() as u32 * 4).first;
        }
        let level0_clusters = clusters.len() as u32;
        let mut lod_first = [first; 4];
        let mut lod_count = [vertices.len() as u32, 0, 0, 0];
        let mut lod_index_first = [index_first; 4];
        let mut lod_index_count = [indices.len() as u32, 0, 0, 0];
        let mut lod_error = [0.0, f32::MAX, f32::MAX, f32::MAX];
        let mut lod_clusters = [level0_clusters, 0, 0, 0];
        let mut lod_skin_first = [skin_first; 4];
        let mut pending_lods: Vec<PendingLod> = Vec::new();
        for (level, held) in levels.iter().enumerate() {
            let at = level + 1;
            lod_first[at] = self.vertices.claim(held.vertices.len() as u32).first;
            lod_index_first[at] = self.indices.claim(held.indices.len() as u32).first;
            lod_count[at] = held.vertices.len() as u32;
            lod_index_count[at] = held.indices.len() as u32;
            lod_error[at] = held.error;
            lod_clusters[at] = held.clusters.len() as u32;
            if !held.morphs.is_empty() {
                morph_firsts[at] = self.morphs.claim(held.vertices.len() as u32 * 4).first;
            }
            if skin.is_some() {
                lod_skin_first[at] = self.skins.claim(held.skins.len() as u32).first;
            }
            pending_lods.push(PendingLod {
                vertices: packing::pack_vertices(&held.vertices),
                indices: held.indices.clone(),
                skins: packing::pack_skins(&held.skins),
                written_vertices: 0,
                written_indices: 0,
                written_skins: 0,
            });
            clusters.extend(held.clusters.iter().copied());
        }
        self.pending.push_back(Pending {
            index,
            geometry: Geometry {
                first,
                count: vertices.len() as u32,
                index_first,
                index_count: indices.len() as u32,
                skin_first,
                skin_count,
                joint_bound: skin.map_or(0, joint_bound),
                center,
                radius,
                lod_first,
                lod_count,
                lod_index_first,
                lod_index_count,
                lod_error,
                lod_clusters,
                lod_skin_first,
                morph_firsts,
                morph_count,
                morph_weights: weights,
            },
            vertices: packing::pack_vertices(vertices),
            indices: ordered,
            skin: skin.map(packing::pack_skins),
            morphs: packing::pack_morphs(morphs, vertices.len()),
            lods: pending_lods,
            clusters,
            written_vertices: 0,
            written_indices: 0,
            written_skins: 0,
            written_morphs: 0,
        });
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

    pub(crate) fn advance(&mut self, queue: &Queue, mut budget: u64) -> (u32, u32) {
        self.vertices.fit(&self.device, queue);
        self.skins.fit(&self.device, queue);
        self.morphs.fit(&self.device, queue);
        self.indices.fit(&self.device, queue);
        if self.pending.is_empty() {
            return (0, 0);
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
        (added, updated)
    }

    pub(crate) fn reclaim(&mut self, queue: &Queue) {
        if !self.pending.is_empty() {
            return;
        }
        self.vertices.reclaim(&self.device, queue);
        self.skins.reclaim(&self.device, queue);
        self.morphs.reclaim(&self.device, queue);
        self.indices.reclaim(&self.device, queue);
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

    fn shape(vertices: &[Vertex], indices: &[u32]) {
        assert!(
            !vertices.is_empty(),
            "a mesh of no vertex names no geometry"
        );
        assert!(!indices.is_empty(), "a mesh of no index names no geometry");
        assert!(
            indices.len().is_multiple_of(3),
            "a mesh of {} indices does not hold whole triangles",
            indices.len(),
        );
        assert!(
            indices
                .iter()
                .all(|index| (*index as usize) < vertices.len()),
            "a mesh indexes a vertex beyond the {} it holds",
            vertices.len(),
        );
    }

    fn validate(
        &self,
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
        morphs: &[MorphTarget],
    ) -> Result<(), GeometryError> {
        if let Some(skin) = skin {
            self.skins.check(skin.len() as u64)?;
        }
        if !morphs.is_empty() {
            assert!(
                morphs.len() <= 4,
                "a mesh holds {} morph targets where at most 4 stand",
                morphs.len()
            );
            for target in morphs {
                assert_eq!(
                    target.positions.len(),
                    vertices.len(),
                    "a morph target holds {} positions for {} vertices",
                    target.positions.len(),
                    vertices.len()
                );
                assert_eq!(
                    target.normals.len(),
                    vertices.len(),
                    "a morph target holds {} normals for {} vertices",
                    target.normals.len(),
                    vertices.len()
                );
                assert!(
                    target
                        .positions
                        .iter()
                        .chain(target.normals.iter())
                        .all(|delta| delta.iter().all(|value| value.is_finite())),
                    "a morph target holds a delta of no finite number"
                );
            }
            self.morphs.check(vertices.len() as u64 * 4)?;
        }
        self.vertices.check(vertices.len() as u64)?;
        self.indices.check(indices.len() as u64)?;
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

    fn morph_span(morphs: &[MorphTarget], weights: [f32; 4]) -> f32 {
        let mut span = 0.0f32;
        for (at, target) in morphs.iter().enumerate() {
            let peak = target
                .positions
                .iter()
                .map(|delta| Vec3::from_array(*delta).length())
                .fold(0.0f32, f32::max);
            span += peak * (weights[at].abs() * 2.0).max(1.0);
        }
        span
    }

    fn bounds(vertices: &[Vertex]) -> (Vec3, f32) {
        let points = vertices
            .iter()
            .map(|vertex| Vec3::from_array(vertex.position))
            .collect::<Vec<_>>();
        let center = Aabb::from_points(&points).center();
        let radius = points
            .iter()
            .map(|point| point.distance(center))
            .fold(0.0, f32::max);
        (center, radius)
    }
}

struct Lod {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    skins: Vec<SkinVertexRecord>,
    error: f32,
    clusters: Vec<Cluster>,
    morphs: Vec<MorphTarget>,
}

fn morton_key(point: Vec3, low: Vec3, span: Vec3) -> u64 {
    fn spread(mut value: u64) -> u64 {
        value &= 0x3FF;
        let mut out = 0u64;
        for bit in 0..10 {
            out |= ((value >> bit) & 1) << (bit * 3);
        }
        out
    }
    let quantized = |axis: usize| -> u64 {
        let fraction = ((point.to_array()[axis] - low.to_array()[axis])
            / span.to_array()[axis].max(1e-12))
        .clamp(0.0, 1.0);
        (fraction * 1023.0) as u64
    };
    spread(quantized(0)) | (spread(quantized(1)) << 1) | (spread(quantized(2)) << 2)
}

fn partition(
    vertices: &[Vertex],
    indices: &[u32],
    skin: Option<&[SkinVertexRecord]>,
) -> (Vec<u32>, Vec<Cluster>) {
    let triangles = indices.len() / 3;
    if triangles == 0 {
        return (Vec::new(), Vec::new());
    }
    let points: Vec<Vec3> = vertices
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position))
        .collect();
    let low = points
        .iter()
        .fold(Vec3::splat(f32::INFINITY), |held, point| held.min(*point));
    let high = points
        .iter()
        .fold(Vec3::splat(f32::NEG_INFINITY), |held, point| {
            held.max(*point)
        });
    let span = high - low;
    let mut order: Vec<u32> = (0..triangles as u32).collect();
    order.sort_by_key(|&triangle| {
        let base = triangle as usize * 3;
        let centroid = (points[indices[base] as usize]
            + points[indices[base + 1] as usize]
            + points[indices[base + 2] as usize])
            * (1.0 / 3.0);
        morton_key(centroid, low, span)
    });
    let mut ordered: Vec<u32> = Vec::with_capacity(indices.len());
    for triangle in &order {
        let base = *triangle as usize * 3;
        ordered.extend_from_slice(&indices[base..base + 3]);
    }
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut first_triangle = 0u32;
    for chunk in order.chunks(CLUSTER_TRIANGLES) {
        let mut members: Vec<u32> = chunk
            .iter()
            .flat_map(|triangle| {
                let base = *triangle as usize * 3;
                [indices[base], indices[base + 1], indices[base + 2]]
            })
            .collect();
        members.sort_unstable();
        members.dedup();
        let mut chunk_low = Vec3::splat(f32::INFINITY);
        let mut chunk_high = Vec3::splat(f32::NEG_INFINITY);
        for member in &members {
            chunk_low = chunk_low.min(points[*member as usize]);
            chunk_high = chunk_high.max(points[*member as usize]);
        }
        let center = (chunk_low + chunk_high) * 0.5;
        let radius = members
            .iter()
            .map(|member| points[*member as usize].distance(center))
            .fold(0.0, f32::max);
        let mut normal_sum = Vec3::ZERO;
        let mut normal_total = 0.0f32;
        for triangle in chunk {
            let base = *triangle as usize * 3;
            let a = points[indices[base] as usize];
            let b = points[indices[base + 1] as usize];
            let c = points[indices[base + 2] as usize];
            let normal = (b - a).cross(c - a);
            normal_sum += normal;
            normal_total += normal.length();
        }
        let (axis, sin) = if normal_total < 1e-12 || normal_sum.length() < 1e-12 {
            (Vec3::Z, 1.0)
        } else {
            let cos = (normal_sum.length() / normal_total).clamp(0.0, 1.0);
            (normal_sum.normalize(), (1.0 - cos * cos).sqrt())
        };
        let (joints, joint_count) = match skin {
            Some(skin) => {
                let mut set: Vec<u32> = Vec::new();
                for member in &members {
                    let held = &skin[*member as usize];
                    for (joint, weight) in [
                        (held.joints.x, held.weights.x),
                        (held.joints.y, held.weights.y),
                        (held.joints.z, held.weights.z),
                        (held.joints.w, held.weights.w),
                    ] {
                        if weight > 0.0 && !set.contains(&joint) {
                            set.push(joint);
                        }
                    }
                }
                set.sort_unstable();
                let mut stored = [0u32; 8];
                for (at, joint) in set.iter().take(8).enumerate() {
                    stored[at] = *joint;
                }
                (stored, set.len().min(9) as u32)
            }
            None => ([0; 8], 0),
        };
        clusters.push(Cluster {
            index_first: first_triangle * 3,
            index_count: chunk.len() as u32 * 3,
            center,
            radius,
            axis,
            sin,
            joints,
            joint_count,
        });
        first_triangle += chunk.len() as u32;
    }
    (ordered, clusters)
}

fn simplify(
    vertices: &[Vertex],
    indices: &[u32],
    center: Vec3,
    radius: f32,
    cells: f32,
    morphs: &[MorphTarget],
    skin: Option<&[SkinVertexRecord]>,
) -> Option<Lod> {
    if radius <= 0.0 || !radius.is_finite() {
        return None;
    }
    if let Some(skins) = skin {
        assert_eq!(
            skins.len(),
            vertices.len(),
            "a mesh of {} vertices holds {} skin weights",
            vertices.len(),
            skins.len()
        );
    }
    let cell = 2.0 * radius / cells;
    if cell <= 0.0 || !cell.is_finite() {
        return None;
    }
    struct Accum {
        position: Vec3,
        normal: Vec3,
        uv: [f32; 2],
        uv1: [f32; 2],
        color: [f32; 4],
        tangent: Vec3,
        tangent_w: f32,
        count: u32,
        morph_positions: Vec<Vec3>,
        morph_normals: Vec<Vec3>,
        morph_tangents: Vec<[f32; 4]>,
        skin: Vec<(u32, f32)>,
    }
    let mut cells: HashMap<(i32, i32, i32), usize> = HashMap::new();
    let mut collapsed: Vec<Accum> = Vec::new();
    let mut remap: Vec<u32> = Vec::with_capacity(vertices.len());
    let mut error = 0.0f32;
    for (source, vertex) in vertices.iter().enumerate() {
        let point = Vec3::from_array(vertex.position);
        let key = (
            ((point.x - center.x) / cell).floor() as i32,
            ((point.y - center.y) / cell).floor() as i32,
            ((point.z - center.z) / cell).floor() as i32,
        );
        let at = *cells.entry(key).or_insert_with(|| {
            collapsed.push(Accum {
                position: Vec3::ZERO,
                normal: Vec3::ZERO,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [0.0; 4],
                tangent: Vec3::ZERO,
                tangent_w: 0.0,
                count: 0,
                morph_positions: vec![Vec3::ZERO; morphs.len()],
                morph_normals: vec![Vec3::ZERO; morphs.len()],
                morph_tangents: vec![[0.0; 4]; morphs.len()],
                skin: Vec::new(),
            });
            collapsed.len() - 1
        });
        let held = &mut collapsed[at];
        held.position += point;
        held.normal += Vec3::from_array(vertex.normal);
        held.uv[0] += vertex.uv[0];
        held.uv[1] += vertex.uv[1];
        held.uv1[0] += vertex.uv1[0];
        held.uv1[1] += vertex.uv1[1];
        for channel in 0..4 {
            held.color[channel] += vertex.color[channel];
        }
        held.tangent += Vec3::new(vertex.tangent[0], vertex.tangent[1], vertex.tangent[2]);
        held.tangent_w += vertex.tangent[3];
        held.count += 1;
        if let Some(skins) = skin {
            let record = &skins[source];
            let joints = [
                record.joints.x,
                record.joints.y,
                record.joints.z,
                record.joints.w,
            ];
            let weights = [
                record.weights.x,
                record.weights.y,
                record.weights.z,
                record.weights.w,
            ];
            for (joint, weight) in joints.into_iter().zip(weights) {
                if weight > 0.0 {
                    match held
                        .skin
                        .iter_mut()
                        .find(|(held_joint, _)| *held_joint == joint)
                    {
                        Some(slot) => slot.1 += weight,
                        None => held.skin.push((joint, weight)),
                    }
                }
            }
        }
        for (target, held_morph) in morphs.iter().enumerate() {
            held.morph_positions[target] += Vec3::from_array(held_morph.positions[source]);
            held.morph_normals[target] += Vec3::from_array(held_morph.normals[source]);
            let delta = held_morph.tangents.get(source).copied().unwrap_or([0.0; 4]);
            for (held_channel, delta_channel) in held.morph_tangents[target].iter_mut().zip(delta) {
                *held_channel += delta_channel;
            }
        }
        remap.push(at as u32);
    }
    let mut simplified: Vec<Vertex> = Vec::with_capacity(collapsed.len());
    for held in &collapsed {
        let count = held.count.max(1) as f32;
        let normal = held.normal / count;
        let normal = if normal.length() > 1e-12 {
            normal.normalize()
        } else {
            Vec3::Y
        };
        let tangent = held.tangent / count;
        let tangent = if tangent.length_squared() > 0.000001 {
            let unit = tangent.normalize();
            [
                unit.x,
                unit.y,
                unit.z,
                if held.tangent_w < 0.0 { -1.0 } else { 1.0 },
            ]
        } else {
            [0.0; 4]
        };
        simplified.push(Vertex {
            position: (held.position / count).to_array(),
            normal: normal.to_array(),
            uv: [held.uv[0] / count, held.uv[1] / count],
            uv1: [held.uv1[0] / count, held.uv1[1] / count],
            color: [
                (held.color[0] / count).clamp(0.0, 1.0),
                (held.color[1] / count).clamp(0.0, 1.0),
                (held.color[2] / count).clamp(0.0, 1.0),
                (held.color[3] / count).clamp(0.0, 1.0),
            ],
            tangent,
        });
    }
    for (vertex, mapped) in vertices.iter().zip(remap.iter()) {
        let point = Vec3::from_array(vertex.position);
        let representative = Vec3::from_array(simplified[*mapped as usize].position);
        error = error.max(point.distance(representative));
    }
    let mut kept: Vec<u32> = Vec::new();
    let mut used = vec![false; simplified.len()];
    for triangle in indices.as_chunks::<3>().0 {
        let mapped = [
            remap[triangle[0] as usize],
            remap[triangle[1] as usize],
            remap[triangle[2] as usize],
        ];
        if mapped[0] == mapped[1] || mapped[1] == mapped[2] || mapped[0] == mapped[2] {
            continue;
        }
        for slot in mapped {
            used[slot as usize] = true;
        }
        kept.extend_from_slice(&mapped);
    }
    if kept.is_empty() || kept.len() >= indices.len() {
        return None;
    }
    let mut compacted: Vec<Vertex> = Vec::new();
    let mut renumbered = vec![u32::MAX; simplified.len()];
    for (slot, vertex) in simplified.iter().enumerate() {
        if used[slot] {
            renumbered[slot] = compacted.len() as u32;
            compacted.push(*vertex);
        }
    }
    let kept: Vec<u32> = kept.iter().map(|slot| renumbered[*slot as usize]).collect();
    let (ordered, clusters) = partition(&compacted, &kept, None);
    let mut simplified_morphs: Vec<MorphTarget> = morphs
        .iter()
        .map(|_| MorphTarget {
            positions: Vec::new(),
            normals: Vec::new(),
            tangents: Vec::new(),
        })
        .collect();
    for slot in 0..collapsed.len() {
        if !used[slot] {
            continue;
        }
        let count = collapsed[slot].count.max(1) as f32;
        for (target_index, simplified) in simplified_morphs.iter_mut().enumerate() {
            simplified
                .positions
                .push((collapsed[slot].morph_positions[target_index] / count).to_array());
            simplified
                .normals
                .push((collapsed[slot].morph_normals[target_index] / count).to_array());
            let averaged = collapsed[slot].morph_tangents[target_index];
            simplified.tangents.push([
                averaged[0] / count,
                averaged[1] / count,
                averaged[2] / count,
                averaged[3] / count,
            ]);
        }
    }
    let skins: Vec<SkinVertexRecord> = if skin.is_some() {
        (0..collapsed.len())
            .filter(|slot| used[*slot])
            .map(|slot| {
                let mut ranked = collapsed[slot].skin.clone();
                ranked.sort_by(|first, second| {
                    second
                        .1
                        .total_cmp(&first.1)
                        .then_with(|| first.0.cmp(&second.0))
                });
                let total: f32 = ranked.iter().take(4).map(|(_, weight)| *weight).sum();
                let mut joints = [0u32; 4];
                let mut weights = [0.0f32; 4];
                if total > 0.0 {
                    for (at, (joint, weight)) in ranked.iter().take(4).enumerate() {
                        joints[at] = *joint;
                        weights[at] = *weight / total;
                    }
                } else {
                    weights[0] = 1.0;
                }
                SkinVertexRecord::new(joints, weights)
            })
            .collect()
    } else {
        Vec::new()
    };
    Some(Lod {
        vertices: compacted,
        indices: ordered,
        skins,
        error,
        clusters,
        morphs: simplified_morphs,
    })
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

fn joint_bound(skin: &[SkinVertexRecord]) -> u32 {
    let mut bound = 0;
    for held in skin {
        let joints = [
            (held.joints.x, held.weights.x),
            (held.joints.y, held.weights.y),
            (held.joints.z, held.weights.z),
            (held.joints.w, held.weights.w),
        ];
        for (joint, weight) in joints {
            if weight > 0.0 {
                bound = bound.max(joint + 1);
            }
        }
    }
    bound
}

const _: () = assert!(
    size_of::<PackedVertexRecord>() == 36 && size_of::<PackedSkinRecord>() == 12,
    "the packed geometry records keep the spans their shaders read",
);

fn mesh_fingerprint(
    vertices: &[Vertex],
    indices: &[u32],
    skin: Option<&[SkinVertexRecord]>,
    morphs: &[MorphTarget],
    weights: [f32; 4],
) -> u64 {
    let mut state = StateHasher::new();
    state.feed_u64(vertices.len() as u64);
    state.feed_bytes(bytemuck::cast_slice(vertices));
    state.feed_u64(indices.len() as u64);
    state.feed_bytes(bytemuck::cast_slice(indices));
    match skin {
        Some(skin) => {
            state.feed_bool(true);
            state.feed_u64(skin.len() as u64);
            state.feed_bytes(bytemuck::cast_slice(skin));
        }
        None => state.feed_bool(false),
    }
    state.feed_u64(morphs.len() as u64);
    for target in morphs {
        state.feed_u64(target.positions.len() as u64);
        state.feed_bytes(bytemuck::cast_slice(&target.positions));
        state.feed_u64(target.normals.len() as u64);
        state.feed_bytes(bytemuck::cast_slice(&target.normals));
        state.feed_u64(target.tangents.len() as u64);
        state.feed_bytes(bytemuck::cast_slice(&target.tangents));
    }
    for weight in weights {
        state.feed_f32(weight);
    }
    state.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cells: u32) -> (Vec<Vertex>, Vec<u32>) {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for y in 0..cells {
            for x in 0..cells {
                let corners = [
                    (x as f32, y as f32),
                    (x as f32, (y + 1) as f32),
                    ((x + 1) as f32, (y + 1) as f32),
                    ((x + 1) as f32, y as f32),
                ];
                let base = vertices.len() as u32;
                for (px, py) in corners {
                    vertices.push(Vertex {
                        position: [px - cells as f32 * 0.5, 0.0, py - cells as f32 * 0.5],
                        normal: [0.0, 1.0, 0.0],
                        uv: [px / cells as f32, py / cells as f32],
                        uv1: [0.0, 0.0],
                        color: [1.0, 1.0, 1.0, 1.0],
                        tangent: [0.0; 4],
                    });
                }
                indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        (vertices, indices)
    }

    fn state_digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn mesh_fingerprint_tracks_every_geometry_input() {
        let (vertices, indices) = grid(2);
        let skin = vec![SkinVertexRecord::new([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]); vertices.len()];
        let morph = || MorphTarget {
            positions: vec![[0.0, 0.0, 0.0]; vertices.len()],
            normals: vec![[0.0, 0.0, 0.0]; vertices.len()],
            tangents: vec![[0.0, 0.0, 0.0, 0.0]; vertices.len()],
        };
        let base = mesh_fingerprint(&vertices, &indices, None, &[], [0.0; 4]);
        assert_eq!(
            base,
            mesh_fingerprint(&vertices, &indices, None, &[], [0.0; 4])
        );
        let mut moved = vertices.clone();
        moved[0].position[0] += 0.25;
        assert_ne!(
            base,
            mesh_fingerprint(&moved, &indices, None, &[], [0.0; 4]),
            "vertices"
        );
        let mut reordered = indices.clone();
        reordered.swap(0, 1);
        assert_ne!(
            base,
            mesh_fingerprint(&vertices, &reordered, None, &[], [0.0; 4]),
            "indices"
        );
        let skinned = mesh_fingerprint(&vertices, &indices, Some(&skin), &[], [0.0; 4]);
        assert_ne!(base, skinned, "skin");
        let mut weight = skin.clone();
        weight[0] = SkinVertexRecord::new([1, 0, 0, 0], [0.5, 0.5, 0.0, 0.0]);
        assert_ne!(
            skinned,
            mesh_fingerprint(&vertices, &indices, Some(&weight), &[], [0.0; 4]),
            "skin weights"
        );
        let mut target = morph();
        let morphed = mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]);
        assert_ne!(base, morphed, "morph target");
        target.positions[0][1] += 0.25;
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]),
            "morph positions"
        );
        target.normals[0][1] += 0.25;
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]),
            "morph normals"
        );
        target.tangents[0][0] += 0.25;
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]),
            "morph tangents"
        );
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target], [1.0, 0.0, 0.0, 0.0]),
            "morph weights"
        );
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

    #[test]
    fn partition_covers_every_triangle_once_in_bounded_clusters() {
        let (vertices, indices) = grid(20);
        let (ordered, clusters) = partition(&vertices, &indices, None);
        assert_eq!(ordered.len(), indices.len());
        let mut sorted_ordered = ordered.clone();
        let mut sorted_plain = indices.clone();
        sorted_ordered.sort_unstable();
        sorted_plain.sort_unstable();
        assert_eq!(sorted_ordered, sorted_plain);
        assert_eq!(clusters.len(), 800_usize.div_ceil(CLUSTER_TRIANGLES));
        let mut covered = 0u32;
        for cluster in &clusters {
            assert!(cluster.index_count as usize <= CLUSTER_TRIANGLES * 3);
            assert_eq!(cluster.index_first, covered);
            assert!(cluster.radius > 0.0);
            assert!((0.0..=1.0).contains(&cluster.sin));
            covered += cluster.index_count;
        }
        assert_eq!(covered as usize, indices.len());
    }

    #[test]
    fn simplification_reduces_and_bounds_its_error() {
        let (vertices, indices) = grid(30);
        let (center, radius) = MeshLibrary::bounds(&vertices);
        let lod = simplify(&vertices, &indices, center, radius, LOD_CELLS, &[], None)
            .expect("a grid simplifies");
        assert!(lod.indices.len() < indices.len());
        assert!(lod.vertices.len() < vertices.len());
        let cell = 2.0 * radius / LOD_CELLS;
        assert!(
            lod.error > 0.0 && lod.error < cell * 1.8,
            "error {}",
            lod.error
        );
        let covered: u32 = lod.clusters.iter().map(|cluster| cluster.index_count).sum();
        assert_eq!(covered as usize, lod.indices.len());
    }

    #[test]
    fn rigid_simplification_chains_without_skins() {
        let (vertices, indices) = grid(30);
        let (center, radius) = MeshLibrary::bounds(&vertices);
        let mut current = (vertices, indices);
        for level in 0..3u32 {
            let cells = LOD_CELLS / (1u32 << level) as f32;
            let held = simplify(&current.0, &current.1, center, radius, cells, &[], None)
                .expect("a rigid level simplifies");
            assert!(held.skins.is_empty(), "a rigid level holds no skin weights");
            current = (held.vertices, held.indices);
        }
        assert!(!current.1.is_empty(), "chained levels keep triangles");
    }

    #[test]
    fn skinned_simplification_keeps_normalized_influences() {
        let (vertices, indices) = grid(30);
        let skins: Vec<SkinVertexRecord> = vertices
            .iter()
            .enumerate()
            .map(|(at, _)| {
                if at % 2 == 0 {
                    SkinVertexRecord::new([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])
                } else {
                    SkinVertexRecord::new([0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0])
                }
            })
            .collect();
        let (center, radius) = MeshLibrary::bounds(&vertices);
        let lod = simplify(
            &vertices,
            &indices,
            center,
            radius,
            LOD_CELLS,
            &[],
            Some(&skins),
        )
        .expect("a skinned grid simplifies");
        assert_eq!(lod.skins.len(), lod.vertices.len());
        for skin in &lod.skins {
            let total = skin.weights.x + skin.weights.y + skin.weights.z + skin.weights.w;
            assert!((total - 1.0).abs() < 1e-5, "weights sum to {total}");
            assert!(skin.joints.x <= 1 && skin.joints.y <= 1);
        }
    }
}

use crate::abi::{PackedSkinRecord, PackedVertexRecord, SkinVertexRecord, Vertex};
use crate::packing;
use crate::span;
use crate::stats::Footprint;
use crate::watermark::Watermark;
use dome_gpu::{BufferUsages, Device, GpuBuffer, Queue, Submission};
use dome_math::{Aabb, Vec3};
use std::collections::VecDeque;
use std::fmt::{self, Display, Formatter};
use std::mem::size_of;

const VERTEX_BYTES: u64 = size_of::<PackedVertexRecord>() as u64;
const SKIN_BYTES: u64 = size_of::<PackedSkinRecord>() as u64;
const INDEX_BYTES: u64 = size_of::<u32>() as u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryError {
    Slice { bytes: u64, limit: u64 },
    Arena { bytes: u64, limit: u64 },
}

impl Display for GeometryError {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Slice { bytes, limit } => write!(
                out,
                "a mesh spans {bytes} bytes of geometry where the device binds {limit}"
            ),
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
    generation: u32,
}

impl Mesh {
    pub(crate) fn index(self) -> u32 {
        self.index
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
}

#[derive(Clone, Copy, Debug)]
struct Block {
    first: u32,
    blocks: u32,
}

#[derive(Clone)]
struct Arena {
    blocks: u32,
    free: Vec<Block>,
}

impl Arena {
    fn new(blocks: u32) -> Self {
        Self {
            blocks,
            free: Vec::new(),
        }
    }

    fn claim(&mut self, blocks: u32) -> Block {
        assert!(blocks > 0, "a claimed span holds no record");
        if let Some(at) = self.free.iter().position(|held| held.blocks >= blocks) {
            let held = self.free.swap_remove(at);
            if held.blocks == blocks {
                return held;
            }
            self.free.push(Block {
                first: held.first + blocks,
                blocks: held.blocks - blocks,
            });
            return Block {
                first: held.first,
                blocks,
            };
        }
        let claimed = Block {
            first: self.blocks,
            blocks,
        };
        self.blocks += blocks;
        claimed
    }

    fn head(&self, blocks: u64) -> Option<u64> {
        if self
            .free
            .iter()
            .any(|held| u64::from(held.blocks) >= blocks)
        {
            return None;
        }
        Some(u64::from(self.blocks) + blocks)
    }

    fn live(&self) -> u32 {
        self.blocks - self.free.iter().map(|held| held.blocks).sum::<u32>()
    }

    fn tail(&self) -> u32 {
        match self.free.last() {
            Some(held) if held.first + held.blocks == self.blocks => held.blocks,
            _ => 0,
        }
    }

    fn trim(&mut self) -> u32 {
        if self.tail() > 0 {
            self.blocks -= self.tail();
            self.free.pop();
        }
        self.blocks
    }

    fn release(&mut self, block: Block) {
        self.free.push(block);
        self.free.sort_unstable_by_key(|held| held.first);
        let mut merged: Vec<Block> = Vec::with_capacity(self.free.len());
        for held in self.free.drain(..) {
            match merged.last_mut() {
                Some(last) if last.first + last.blocks == held.first => last.blocks += held.blocks,
                _ => merged.push(held),
            }
        }
        self.free = merged;
    }
}

struct Slot {
    generation: u32,
    geometry: Option<Geometry>,
}

struct Pending {
    index: u32,
    geometry: Geometry,
    vertices: Vec<PackedVertexRecord>,
    indices: Vec<u32>,
    skin: Option<Vec<PackedSkinRecord>>,
    written_vertices: u32,
    written_indices: u32,
    written_skins: u32,
}

impl Pending {
    fn finished(&self) -> bool {
        self.written_vertices as usize == self.vertices.len()
            && self.written_indices as usize == self.indices.len()
            && self
                .skin
                .as_ref()
                .is_none_or(|skin| self.written_skins as usize == skin.len())
    }
}

struct Pool {
    buffer: GpuBuffer,
    capacity: u32,
    arena: Arena,
    block: u32,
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
        block: u32,
        record: u64,
        usage: BufferUsages,
        max: u32,
    ) -> Self {
        let usage = usage | BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
        let capacity = block;
        Self {
            buffer: GpuBuffer::new(device, label, u64::from(capacity) * record, usage),
            capacity,
            arena: Arena::new(0),
            block,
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

    fn claim(&mut self, records: u32) -> Block {
        self.arena.claim(records.div_ceil(self.block))
    }

    fn release(&mut self, block: Block) {
        self.arena.release(block);
    }

    fn check(&self, records: u64) -> Result<(), GeometryError> {
        let Some(head) = self.arena.head(records.div_ceil(u64::from(self.block))) else {
            return Ok(());
        };
        let held = head * u64::from(self.block);
        if held <= u64::from(self.max) {
            return Ok(());
        }
        Err(GeometryError::Arena {
            bytes: held * self.record,
            limit: u64::from(self.max) * self.record,
        })
    }

    fn fit(&mut self, device: &Device, queue: &Queue) {
        let needed = u64::from(self.arena.blocks) * u64::from(self.block);
        if needed <= u64::from(self.capacity) {
            return;
        }
        let capacity = grown(needed.min(u64::from(u32::MAX)) as u32, self.max);
        if capacity > self.capacity {
            self.resize(device, queue, capacity);
        }
    }

    fn reclaim(&mut self, device: &Device, queue: &Queue) {
        if !self.watermark.due(self.resident(), self.used()) {
            return;
        }
        let capacity = self.arena.trim().max(1) * self.block;
        if capacity < self.capacity {
            self.resize(device, queue, capacity);
        }
    }

    fn resident(&self) -> u64 {
        u64::from(self.capacity) * self.record
    }

    fn used(&self) -> u64 {
        u64::from(self.arena.live()) * u64::from(self.block) * self.record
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
    indices: Pool,
    slice_bytes: u64,
    slots: Vec<Slot>,
    free: Vec<u32>,
    pending: VecDeque<Pending>,
}

impl MeshLibrary {
    pub(crate) fn new(device: &Device) -> Self {
        let stride = Self::stride(device);
        let skin_stride = Self::skin_stride(device);
        let buffer_bytes = device.limits().max_buffer_size;
        let slice_bytes = buffer_bytes.min(device.limits().max_storage_buffer_binding_size);
        Self {
            device: device.clone(),
            vertices: Pool::new(
                device,
                "dome mesh vertices",
                stride,
                VERTEX_BYTES,
                BufferUsages::STORAGE,
                records_of(buffer_bytes, VERTEX_BYTES),
            ),
            skins: Pool::new(
                device,
                "dome skin vertices",
                skin_stride,
                SKIN_BYTES,
                BufferUsages::STORAGE,
                records_of(buffer_bytes, SKIN_BYTES),
            ),
            indices: Pool::new(
                device,
                "dome mesh indices",
                1,
                INDEX_BYTES,
                BufferUsages::INDEX,
                records_of(buffer_bytes, INDEX_BYTES),
            ),
            slice_bytes,
            slots: Vec::new(),
            free: Vec::new(),
            pending: VecDeque::new(),
        }
    }

    pub(crate) fn add(
        &mut self,
        vertices: &[Vertex],
        indices: &[u32],
    ) -> Result<Mesh, GeometryError> {
        self.add_with_skin(vertices, indices, None)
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
        self.add_with_skin(vertices, indices, Some(skin))
    }

    fn add_with_skin(
        &mut self,
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
    ) -> Result<Mesh, GeometryError> {
        Self::shape(vertices, indices);
        self.validate(vertices, indices, skin)?;
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                self.slots.push(Slot {
                    generation: 1,
                    geometry: None,
                });
                self.slots.len() as u32 - 1
            }
        };
        self.cancel(index);
        let generation = self.slots[index as usize].generation;
        self.stage(index, vertices, indices, skin);
        Ok(Mesh { index, generation })
    }

    pub(crate) fn remove(&mut self, mesh: Mesh) {
        self.checked(mesh);
        self.cancel(mesh.index);
        if let Some(geometry) = self.slots[mesh.index as usize].geometry.take() {
            self.return_spans(geometry);
        }
        self.retire(mesh.index);
    }

    pub(crate) fn update(
        &mut self,
        mesh: Mesh,
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
    ) -> Result<(), GeometryError> {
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
        self.validate(vertices, indices, skin)?;
        self.cancel(mesh.index);
        self.stage(mesh.index, vertices, indices, skin);
        Ok(())
    }

    fn checked(&self, mesh: Mesh) -> &Slot {
        self.slots
            .get(mesh.index as usize)
            .filter(|slot| slot.generation == mesh.generation)
            .unwrap_or_else(|| panic!("mesh {} holds no geometry", mesh.index))
    }

    fn retire(&mut self, index: u32) {
        let slot = &mut self.slots[index as usize];
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(index);
    }

    fn stage(
        &mut self,
        index: u32,
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
    ) {
        let vertex_block = self.vertices.claim(vertices.len() as u32);
        let first = vertex_block.first * self.vertices.block;
        let index_block = self.indices.claim(indices.len() as u32);
        let index_first = index_block.first;
        let (skin_first, skin_count) = match skin {
            None => (0, 0),
            Some(skin) => {
                let skin_block = self.skins.claim(skin.len() as u32);
                (skin_block.first * self.skins.block, skin.len() as u32)
            }
        };
        let (center, radius) = Self::bounds(vertices);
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
            },
            vertices: packing::pack_vertices(vertices),
            indices: indices.to_vec(),
            skin: skin.map(packing::pack_skins),
            written_vertices: 0,
            written_indices: 0,
            written_skins: 0,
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
        }
        (added, updated)
    }

    pub(crate) fn reclaim(&mut self, queue: &Queue) {
        if !self.pending.is_empty() {
            return;
        }
        self.vertices.reclaim(&self.device, queue);
        self.skins.reclaim(&self.device, queue);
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
            })
            .sum::<u64>();
        let resident = self.vertices.resident() + self.skins.resident() + self.indices.resident();
        let used = self.vertices.used() + self.skins.used() + self.indices.used();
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
    ) -> Result<(), GeometryError> {
        let vertex_bytes = vertices.len() as u64 * VERTEX_BYTES;
        if vertex_bytes > self.slice_bytes {
            return Err(GeometryError::Slice {
                bytes: vertex_bytes,
                limit: self.slice_bytes,
            });
        }
        if let Some(skin) = skin {
            let skin_bytes = skin.len() as u64 * SKIN_BYTES;
            if skin_bytes > self.slice_bytes {
                return Err(GeometryError::Slice {
                    bytes: skin_bytes,
                    limit: self.slice_bytes,
                });
            }
            self.skins.check(skin.len() as u64)?;
        }
        self.vertices.check(vertices.len() as u64)?;
        self.indices.check(indices.len() as u64)?;
        Ok(())
    }

    fn return_spans(&mut self, geometry: Geometry) {
        let vertex_block = self.vertices.block;
        self.vertices.release(Block {
            first: geometry.first / vertex_block,
            blocks: geometry.count.div_ceil(vertex_block),
        });
        self.indices.release(Block {
            first: geometry.index_first,
            blocks: geometry.index_count,
        });
        if geometry.skin_count > 0 {
            let skin_block = self.skins.block;
            self.skins.release(Block {
                first: geometry.skin_first / skin_block,
                blocks: geometry.skin_count.div_ceil(skin_block),
            });
        }
    }

    pub(crate) fn published(&self, mesh: Mesh) -> bool {
        self.slots
            .get(mesh.index as usize)
            .is_some_and(|slot| slot.generation == mesh.generation && slot.geometry.is_some())
    }

    pub(crate) fn geometry(&self, mesh: Mesh) -> &Geometry {
        self.checked(mesh)
            .geometry
            .as_ref()
            .unwrap_or_else(|| panic!("mesh {} holds no geometry", mesh.index))
    }

    pub(crate) fn vertex_binding(&self, geometry: &Geometry) -> dome_gpu::BufferBinding<'_> {
        self.vertices.buffer().binding(
            u64::from(geometry.first) * VERTEX_BYTES,
            u64::from(geometry.count) * VERTEX_BYTES,
        )
    }

    pub(crate) fn index_binding(&self, geometry: &Geometry) -> dome_gpu::BufferBinding<'_> {
        self.indices.buffer().binding(
            u64::from(geometry.index_first) * INDEX_BYTES,
            u64::from(geometry.index_count) * INDEX_BYTES,
        )
    }

    pub(crate) fn skin_binding(&self, geometry: &Geometry) -> dome_gpu::BufferBinding<'_> {
        if geometry.skin_count == 0 {
            self.skins.buffer().binding(0, SKIN_BYTES)
        } else {
            self.skins.buffer().binding(
                u64::from(geometry.skin_first) * SKIN_BYTES,
                u64::from(geometry.skin_count) * SKIN_BYTES,
            )
        }
    }

    fn stride(device: &Device) -> u32 {
        let alignment = device.binding_alignment().max(4);
        span::blocks(alignment, VERTEX_BYTES)
    }

    fn skin_stride(device: &Device) -> u32 {
        let alignment = device.binding_alignment().max(4);
        span::blocks(alignment, SKIN_BYTES)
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
    size_of::<PackedVertexRecord>() == 24 && size_of::<PackedSkinRecord>() == 12,
    "the packed geometry records keep the spans their shaders read",
);

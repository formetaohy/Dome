use crate::abi::{SkinVertexRecord, VERTEX_FLOATS, Vertex};
use crate::span;
use dome_gpu::{BufferUsages, Device, GpuBuffer, Queue, Submission};
use dome_math::{Aabb, Vec3};
use std::collections::VecDeque;
use std::fmt::{self, Display, Formatter};
use std::mem::size_of;

const VERTEX_BYTES: u64 = VERTEX_FLOATS as u64 * 4;
const SKIN_BYTES: u64 = size_of::<SkinVertexRecord>() as u64;
const INDEX_BYTES: u64 = size_of::<u32>() as u64;
const INITIAL_BLOCKS: u32 = 4;
const SKIN_BLOCKS: u32 = 1;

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
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    skin: Option<Vec<SkinVertexRecord>>,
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

pub(crate) struct MeshLibrary {
    device: Device,
    stride: u32,
    buffer: GpuBuffer,
    capacity: u32,
    vertex_arena: Arena,
    skin_stride: u32,
    skin_buffer: GpuBuffer,
    skin_capacity: u32,
    skin_arena: Arena,
    index_buffer: GpuBuffer,
    index_capacity: u32,
    index_arena: Arena,
    slice_bytes: u64,
    max_vertices: u64,
    max_skins: u64,
    max_indices: u64,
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
            stride,
            buffer: Self::allocate(device, (INITIAL_BLOCKS * stride) as usize),
            capacity: INITIAL_BLOCKS * stride,
            vertex_arena: Arena::new(0),
            skin_stride,
            skin_buffer: Self::allocate_skins(device, (SKIN_BLOCKS * skin_stride) as usize),
            skin_capacity: SKIN_BLOCKS * skin_stride,
            skin_arena: Arena::new(SKIN_BLOCKS),
            index_buffer: Self::allocate_indices(device, (INITIAL_BLOCKS * stride) as usize),
            index_capacity: INITIAL_BLOCKS * stride,
            index_arena: Arena::new(0),
            slice_bytes,
            max_vertices: (buffer_bytes / VERTEX_BYTES).min(u64::from(u32::MAX)),
            max_skins: (buffer_bytes / SKIN_BYTES).min(u64::from(u32::MAX)),
            max_indices: (buffer_bytes / INDEX_BYTES).min(u64::from(u32::MAX)),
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
        self.validate(
            &self.vertex_arena.clone(),
            &self.skin_arena.clone(),
            &self.index_arena.clone(),
            vertices,
            indices,
            skin,
        )?;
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
        self.validate(
            &self.vertex_arena.clone(),
            &self.skin_arena.clone(),
            &self.index_arena.clone(),
            vertices,
            indices,
            skin,
        )?;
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
        let vertex_block = self
            .vertex_arena
            .claim((vertices.len() as u32).div_ceil(self.stride));
        let first = vertex_block.first * self.stride;
        let index_block = self.index_arena.claim(indices.len() as u32);
        let index_first = index_block.first;
        let (skin_first, skin_count) = match skin {
            None => (0, 0),
            Some(skin) => {
                let skin_block = self
                    .skin_arena
                    .claim((skin.len() as u32).div_ceil(self.skin_stride));
                (skin_block.first * self.skin_stride, skin.len() as u32)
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
            vertices: vertices.to_vec(),
            indices: indices.to_vec(),
            skin: skin.map(<[SkinVertexRecord]>::to_vec),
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
        if self.pending.is_empty() {
            return (0, 0);
        }
        self.migrate(queue);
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
                &self.buffer,
                queue,
                &front.vertices,
                &mut front.written_vertices,
                front.geometry.first,
                VERTEX_BYTES,
                &mut budget,
            );
            pour(
                &self.index_buffer,
                queue,
                &front.indices,
                &mut front.written_indices,
                front.geometry.index_first,
                INDEX_BYTES,
                &mut budget,
            );
            if let Some(skin) = front.skin.as_ref() {
                pour(
                    &self.skin_buffer,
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

    fn migrate(&mut self, queue: &Queue) {
        let vertices = self
            .pending
            .iter()
            .map(|held| u64::from(held.geometry.first) + u64::from(held.geometry.count))
            .fold(0, u64::max);
        if vertices > u64::from(self.capacity) {
            let capacity = grown(
                vertices.min(u64::from(u32::MAX)) as u32,
                self.max_vertices.min(u64::from(u32::MAX)) as u32,
            );
            let buffer = Self::allocate(&self.device, capacity as usize);
            let mut migration = Submission::new(&self.device, "dome mesh vertex migration");
            migration.copy(
                &self.buffer,
                0,
                &buffer,
                0,
                u64::from(self.capacity) * VERTEX_BYTES,
            );
            migration
                .submit(queue)
                .unwrap_or_else(|failure| panic!("{failure}"));
            self.buffer = buffer;
            self.capacity = capacity;
        }
        let indices = self
            .pending
            .iter()
            .map(|held| u64::from(held.geometry.index_first) + u64::from(held.geometry.index_count))
            .fold(0, u64::max);
        if indices > u64::from(self.index_capacity) {
            let capacity = grown(
                indices.min(u64::from(u32::MAX)) as u32,
                self.max_indices.min(u64::from(u32::MAX)) as u32,
            );
            let buffer = Self::allocate_indices(&self.device, capacity as usize);
            let mut migration = Submission::new(&self.device, "dome mesh index migration");
            migration.copy(
                &self.index_buffer,
                0,
                &buffer,
                0,
                u64::from(self.index_capacity) * INDEX_BYTES,
            );
            migration
                .submit(queue)
                .unwrap_or_else(|failure| panic!("{failure}"));
            self.index_buffer = buffer;
            self.index_capacity = capacity;
        }
        let skins = self
            .pending
            .iter()
            .map(|held| u64::from(held.geometry.skin_first) + u64::from(held.geometry.skin_count))
            .fold(0, u64::max);
        if skins > u64::from(self.skin_capacity) {
            let capacity = grown(
                skins.min(u64::from(u32::MAX)) as u32,
                self.max_skins.min(u64::from(u32::MAX)) as u32,
            );
            let buffer = Self::allocate_skins(&self.device, capacity as usize);
            let mut migration = Submission::new(&self.device, "dome mesh skin migration");
            migration.copy(
                &self.skin_buffer,
                0,
                &buffer,
                0,
                u64::from(self.skin_capacity) * SKIN_BYTES,
            );
            migration
                .submit(queue)
                .unwrap_or_else(|failure| panic!("{failure}"));
            self.skin_buffer = buffer;
            self.skin_capacity = capacity;
        }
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
        vertex_arena: &Arena,
        skin_arena: &Arena,
        index_arena: &Arena,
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
        }
        arena(
            vertex_arena,
            (vertices.len() as u64).div_ceil(u64::from(self.stride)),
            u64::from(self.stride),
            self.max_vertices,
            VERTEX_BYTES,
        )?;
        if let Some(skin) = skin {
            arena(
                skin_arena,
                (skin.len() as u64).div_ceil(u64::from(self.skin_stride)),
                u64::from(self.skin_stride),
                self.max_skins,
                SKIN_BYTES,
            )?;
        }
        arena(
            index_arena,
            indices.len() as u64,
            1,
            self.max_indices,
            INDEX_BYTES,
        )?;
        Ok(())
    }

    fn return_spans(&mut self, geometry: Geometry) {
        let stride = self.stride;
        let skin_stride = self.skin_stride;
        release_spans(
            &mut self.vertex_arena,
            &mut self.skin_arena,
            &mut self.index_arena,
            geometry,
            stride,
            skin_stride,
        );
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
        self.buffer.binding(
            u64::from(geometry.first) * VERTEX_BYTES,
            u64::from(geometry.count) * VERTEX_BYTES,
        )
    }

    pub(crate) fn index_binding(&self, geometry: &Geometry) -> dome_gpu::BufferBinding<'_> {
        self.index_buffer.binding(
            u64::from(geometry.index_first) * INDEX_BYTES,
            u64::from(geometry.index_count) * INDEX_BYTES,
        )
    }

    pub(crate) fn skin_binding(&self, geometry: &Geometry) -> dome_gpu::BufferBinding<'_> {
        if geometry.skin_count == 0 {
            self.skin_buffer.binding(0, SKIN_BYTES)
        } else {
            self.skin_buffer.binding(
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

    fn allocate(device: &Device, records: usize) -> GpuBuffer {
        GpuBuffer::new(
            device,
            "dome mesh vertices",
            records as u64 * VERTEX_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
        )
    }

    fn allocate_skins(device: &Device, records: usize) -> GpuBuffer {
        GpuBuffer::new(
            device,
            "dome skin vertices",
            records as u64 * SKIN_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
        )
    }

    fn allocate_indices(device: &Device, records: usize) -> GpuBuffer {
        GpuBuffer::new(
            device,
            "dome mesh indices",
            records as u64 * INDEX_BYTES,
            BufferUsages::INDEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
        )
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

fn arena(
    arena: &Arena,
    blocks: u64,
    stride: u64,
    max_records: u64,
    record_bytes: u64,
) -> Result<(), GeometryError> {
    let Some(head) = arena.head(blocks) else {
        return Ok(());
    };
    let records = head * stride;
    if records <= max_records {
        return Ok(());
    }
    Err(GeometryError::Arena {
        bytes: records * record_bytes,
        limit: max_records * record_bytes,
    })
}

fn release_spans(
    vertex_arena: &mut Arena,
    skin_arena: &mut Arena,
    index_arena: &mut Arena,
    geometry: Geometry,
    stride: u32,
    skin_stride: u32,
) {
    vertex_arena.release(Block {
        first: geometry.first / stride,
        blocks: geometry.count.div_ceil(stride),
    });
    index_arena.release(Block {
        first: geometry.index_first,
        blocks: geometry.index_count,
    });
    if geometry.skin_count > 0 {
        skin_arena.release(Block {
            first: geometry.skin_first / skin_stride,
            blocks: geometry.skin_count.div_ceil(skin_stride),
        });
    }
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
    SKIN_BYTES == size_of::<SkinVertexRecord>() as u64,
    "the skin vertex record keeps the layout its shader reads",
);

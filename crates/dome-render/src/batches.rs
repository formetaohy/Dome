use crate::abi::{BatchRecord, Fvec4};
use crate::cook::Cluster;
use crate::frame::Batch;
use crate::mesh::{Geometry, Mesh};
use crate::stats::Footprint;
use crate::watermark::Watermark;
use dome_math::Vec3;
use std::collections::HashMap;
use std::mem::size_of;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Identity {
    pub(crate) blended: bool,
    pub(crate) transmissive: bool,
    pub(crate) reflective: bool,
    pub(crate) page: u32,
    pub(crate) mesh: Mesh,
    pub(crate) two_sided: bool,
    pub(crate) lod: u32,
    pub(crate) cluster: u32,
}

impl Identity {
    fn phase(&self) -> u8 {
        if self.blended {
            3
        } else if self.transmissive {
            2
        } else if self.reflective {
            1
        } else {
            0
        }
    }

    fn order(&self) -> (u8, u32, bool, u32, u32, u32) {
        (
            self.phase(),
            self.page,
            self.two_sided,
            self.mesh.index(),
            self.lod,
            self.cluster,
        )
    }

    fn same_group(&self, other: &Identity) -> bool {
        self.phase() == other.phase()
            && self.page == other.page
            && self.mesh == other.mesh
            && self.two_sided == other.two_sided
            && self.lod == other.lod
    }
}

#[derive(Clone, Copy)]
struct Slot {
    identity: Identity,
    count: u32,
    capacity: u32,
    base: u32,
    index_count: u32,
    index_first: u32,
    base_vertex: u32,
    bounds: (Vec3, f32),
    cone: (Vec3, f32),
    joints: [u32; 8],
    joint_count: u32,
}

const SLOT_BYTES: u64 = size_of::<Option<Slot>>() as u64;
const RECORD_BYTES: u64 = size_of::<BatchRecord>() as u64;
const ROW_BYTES: u64 = size_of::<Batch>() as u64;
const SPAN_BYTES: u64 = size_of::<(u32, u32)>() as u64;

pub(crate) struct Batches {
    slots: Vec<Option<Slot>>,
    ids: HashMap<Identity, u32>,
    free: Vec<u32>,
    spans: Vec<(u32, u32)>,
    end: u32,
    order: Vec<u32>,
    table: Vec<Batch>,
    records: Vec<BatchRecord>,
    record_dirty: Vec<u32>,
    record_runs: Vec<std::ops::Range<u32>>,
    depth: u32,
    dirty: bool,
    settled: bool,
    watermark: Watermark,
}

impl Batches {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            ids: HashMap::new(),
            free: Vec::new(),
            spans: Vec::new(),
            end: 0,
            order: Vec::new(),
            table: Vec::new(),
            records: Vec::new(),
            record_dirty: Vec::new(),
            record_runs: Vec::new(),
            depth: 0,
            dirty: false,
            settled: false,
            watermark: Watermark::new(),
        }
    }

    pub(crate) fn reclaim(&mut self) {
        if !self
            .watermark
            .due(self.footprint().resident, self.footprint().used)
        {
            return;
        }
        self.trim();
    }

    pub(crate) fn footprint(&self) -> Footprint {
        let resident = self.slots.capacity() as u64 * SLOT_BYTES
            + self.records.capacity() as u64 * RECORD_BYTES
            + self.table.capacity() as u64 * ROW_BYTES
            + self.spans.capacity() as u64 * SPAN_BYTES;
        let used = self.slots.len() as u64 * SLOT_BYTES + self.records.len() as u64 * RECORD_BYTES;
        Footprint::of(resident, used)
    }

    fn trim(&mut self) {
        while self.slots.last().is_none() {
            self.slots.pop();
        }
        let slots = self.slots.len() as u32;
        self.free.retain(|id| *id < slots);
        self.ids.retain(|_, id| *id < slots);
        self.records.truncate(self.slots.len());
        self.slots.shrink_to_fit();
        self.records.shrink_to_fit();
        self.table.shrink_to_fit();
        self.order.shrink_to_fit();
        self.record_dirty.shrink_to_fit();
        self.record_runs.shrink_to_fit();
        self.spans.shrink_to_fit();
        self.ids.shrink_to_fit();
        self.free.shrink_to_fit();
    }

    pub(crate) fn ensure(
        &mut self,
        identity: Identity,
        cluster: &Cluster,
        geometry: &Geometry,
    ) -> u32 {
        let level = identity.lod as usize;
        let (index_first, base_vertex) = (
            geometry.lod_index_first[level] + cluster.index_first,
            geometry.lod_first[level],
        );
        if let Some(id) = self.ids.get(&identity).copied() {
            let slot = self.slots[id as usize]
                .as_mut()
                .expect("a named batch holds the slot it names");
            if slot.index_count != cluster.index_count
                || slot.index_first != index_first
                || slot.base_vertex != base_vertex
                || slot.bounds != (cluster.center, cluster.radius)
                || slot.cone != (cluster.axis, cluster.sin)
                || slot.joints != cluster.joints
                || slot.joint_count != cluster.joint_count
            {
                slot.index_count = cluster.index_count;
                slot.index_first = index_first;
                slot.base_vertex = base_vertex;
                slot.bounds = (cluster.center, cluster.radius);
                slot.cone = (cluster.axis, cluster.sin);
                slot.joints = cluster.joints;
                slot.joint_count = cluster.joint_count;
                self.dirty = true;
            }
            return id;
        }
        let id = match self.free.pop() {
            Some(id) => id,
            None => {
                self.slots.push(None);
                self.slots.len() as u32 - 1
            }
        };
        self.ids.insert(identity, id);
        self.slots[id as usize] = Some(Slot {
            identity,
            count: 0,
            capacity: 0,
            base: 0,
            index_count: cluster.index_count,
            index_first,
            base_vertex,
            bounds: (cluster.center, cluster.radius),
            cone: (cluster.axis, cluster.sin),
            joints: cluster.joints,
            joint_count: cluster.joint_count,
        });
        self.dirty = true;
        id
    }

    pub(crate) fn adjust(&mut self, identity: Identity, delta: i32) {
        let id = *self.ids.get(&identity).unwrap_or_else(|| {
            panic!(
                "a batch of mesh {} in material page {} is adjusted before it is ensured",
                identity.mesh.index(),
                identity.page
            )
        });
        let slot = self.slots[id as usize]
            .as_mut()
            .expect("a named batch holds the slot it names");
        let held = i64::from(slot.count) + i64::from(delta);
        assert!(
            held >= 0,
            "the batch of mesh {} in material page {} loses more instances than it holds",
            identity.mesh.index(),
            identity.page
        );
        slot.count = held as u32;
        self.dirty = true;
    }

    pub(crate) fn settle(&mut self, blocks: u32) -> bool {
        assert!(
            blocks > 0,
            "a batch reserves a span of at least one block of slots",
        );
        if !self.dirty && self.settled {
            return false;
        }
        self.retire_empty();
        let mut named: Vec<(Identity, u32)> = self
            .ids
            .iter()
            .map(|(identity, id)| (*identity, *id))
            .collect();
        named.sort_unstable_by_key(|(identity, _)| identity.order());
        self.order.clear();
        self.order.extend(named.into_iter().map(|(_, id)| id));
        for at in 0..self.order.len() {
            self.fit(self.order[at], blocks);
        }
        self.record_dirty.clear();
        for (position, id) in self.order.iter().enumerate() {
            let slot = self.slots[*id as usize]
                .as_ref()
                .expect("an ordered batch holds the slot it orders");
            let next = self
                .order
                .get(position + 1)
                .copied()
                .filter(|following| {
                    self.slots[*following as usize]
                        .as_ref()
                        .expect("an ordered batch holds the slot it orders")
                        .identity
                        .same_group(&slot.identity)
                })
                .unwrap_or(*id);
            let held = BatchRecord {
                index_count: slot.index_count,
                base: slot.base,
                first_index: slot.index_first,
                base_vertex: slot.base_vertex,
                position: position as u32,
                next,
                pad0: 0,
                pad1: 0,
                bounds: Fvec4 {
                    x: slot.bounds.0.x,
                    y: slot.bounds.0.y,
                    z: slot.bounds.0.z,
                    w: slot.bounds.1,
                },
                cone: Fvec4 {
                    x: slot.cone.0.x,
                    y: slot.cone.0.y,
                    z: slot.cone.0.z,
                    w: if slot.identity.two_sided {
                        2.0
                    } else {
                        slot.cone.1
                    },
                },
                skin_joints_lo: crate::abi::Uvec4 {
                    x: slot.joints[0],
                    y: slot.joints[1],
                    z: slot.joints[2],
                    w: slot.joints[3],
                },
                skin_joints_hi: crate::abi::Uvec4 {
                    x: slot.joints[4],
                    y: slot.joints[5],
                    z: slot.joints[6],
                    w: slot.joints[7],
                },
                skin_count: slot.joint_count,
                pad2: 0,
                pad3: 0,
                pad4: 0,
            };
            if self.records.len() <= *id as usize {
                self.records.resize(
                    *id as usize + 1,
                    BatchRecord {
                        index_count: 0,
                        base: 0,
                        first_index: 0,
                        base_vertex: 0,
                        position: 0,
                        next: 0,
                        pad0: 0,
                        pad1: 0,
                        bounds: Fvec4 {
                            x: 0.0,
                            y: 0.0,
                            z: 0.0,
                            w: 0.0,
                        },
                        cone: Fvec4 {
                            x: 0.0,
                            y: 0.0,
                            z: 0.0,
                            w: 0.0,
                        },
                        skin_joints_lo: crate::abi::Uvec4 {
                            x: 0,
                            y: 0,
                            z: 0,
                            w: 0,
                        },
                        skin_joints_hi: crate::abi::Uvec4 {
                            x: 0,
                            y: 0,
                            z: 0,
                            w: 0,
                        },
                        skin_count: 0,
                        pad2: 0,
                        pad3: 0,
                        pad4: 0,
                    },
                );
            }
            if self.records[*id as usize] != held {
                self.records[*id as usize] = held;
                self.record_dirty.push(*id);
            }
        }
        self.record_dirty.sort_unstable();
        self.record_dirty.dedup();
        self.record_runs.clear();
        crate::runs::of(&self.record_dirty, &mut self.record_runs);
        self.table.clear();
        self.depth = 0;
        for (position, id) in self.order.iter().enumerate() {
            let slot = self.slots[*id as usize]
                .as_ref()
                .expect("an ordered batch holds the slot it orders");
            self.table.push(Batch {
                id: *id,
                mesh: slot.identity.mesh,
                blended: slot.identity.blended,
                transmissive: slot.identity.transmissive,
                reflective: slot.identity.reflective,
                two_sided: slot.identity.two_sided,
                page: slot.identity.page,
            });
            if slot.identity.phase() <= 1 {
                self.depth = position as u32 + 1;
            }
        }
        self.dirty = false;
        self.settled = true;
        true
    }

    pub(crate) fn table(&self) -> &[Batch] {
        &self.table
    }

    pub(crate) fn records(&self) -> &[BatchRecord] {
        &self.records
    }

    pub(crate) fn record_runs(&self) -> &[std::ops::Range<u32>] {
        &self.record_runs
    }

    pub(crate) fn slots(&self) -> u32 {
        self.end
    }

    pub(crate) fn depth(&self) -> u32 {
        self.depth
    }

    fn fit(&mut self, id: u32, blocks: u32) {
        let (capacity, base, count) = {
            let slot = self.slots[id as usize]
                .as_ref()
                .expect("a fitted batch holds the slot it fits");
            (slot.capacity, slot.base, slot.count)
        };
        let needed = count.next_multiple_of(blocks);
        if needed > capacity {
            let grown = capacity
                .saturating_mul(2)
                .max(needed)
                .next_multiple_of(blocks);
            let claimed = claim_span(&mut self.spans, &mut self.end, grown);
            release_span(&mut self.spans, base, capacity);
            let slot = self.slots[id as usize]
                .as_mut()
                .expect("a fitted batch holds the slot it fits");
            slot.capacity = grown;
            slot.base = claimed;
        }
        self.slots[id as usize]
            .as_mut()
            .expect("a fitted batch holds the slot it fits")
            .count = count;
    }

    fn retire_empty(&mut self) {
        let mut dead: Vec<u32> = Vec::new();
        for (id, slot) in self.slots.iter().enumerate() {
            if slot.as_ref().is_some_and(|held| held.count == 0) {
                dead.push(id as u32);
            }
        }
        for id in dead {
            let held = self.slots[id as usize]
                .take()
                .expect("a retired batch holds the slot it retires");
            self.ids.remove(&held.identity);
            release_span(&mut self.spans, held.base, held.capacity);
            self.free.push(id);
        }
    }
}

fn claim_span(spans: &mut Vec<(u32, u32)>, end: &mut u32, capacity: u32) -> u32 {
    if let Some(at) = spans.iter().position(|(_, held)| *held >= capacity) {
        let (base, held) = spans[at];
        if held == capacity {
            spans.swap_remove(at);
        } else {
            spans[at] = (base + capacity, held - capacity);
        }
        return base;
    }
    let base = *end;
    *end = base
        .checked_add(capacity)
        .expect("a batch span outruns the slots a frame holds");
    base
}

fn release_span(spans: &mut Vec<(u32, u32)>, base: u32, capacity: u32) {
    if capacity == 0 {
        return;
    }
    spans.push((base, capacity));
    spans.sort_unstable_by_key(|(base, _)| *base);
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(spans.len());
    for (base, capacity) in spans.drain(..) {
        match merged.last_mut() {
            Some((last, held)) if *last + *held == base => *held += capacity,
            _ => merged.push((base, capacity)),
        }
    }
    *spans = merged;
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_math::Vec3;

    fn geometry(index_first: u32) -> Geometry {
        Geometry {
            first: 0,
            count: 3,
            index_first,
            index_count: 36,
            skin_first: 0,
            skin_count: 0,
            joint_bound: 0,
            center: Vec3::ZERO,
            radius: 1.0,
            lod_first: [0; 4],
            lod_count: [0; 4],
            lod_index_first: [index_first, 0, 0, 0],
            lod_index_count: [0; 4],
            lod_error: [0.0; 4],
            lod_clusters: [1, 0, 0, 0],
            lod_skin_first: [0; 4],
            morph_firsts: [0; 4],
            morph_count: 0,
            morph_weights: [0.0; 4],
        }
    }

    fn identity(mesh: u32, blended: bool) -> Identity {
        Identity {
            blended,
            transmissive: false,
            reflective: false,
            page: 0,
            mesh: Mesh::independent(mesh),
            two_sided: false,
            lod: 0,
            cluster: 0,
        }
    }

    fn cluster(index_first: u32) -> Cluster {
        Cluster {
            index_first,
            index_count: 36,
            center: Vec3::ZERO,
            radius: 1.0,
            axis: Vec3::Z,
            sin: 0.5,
            joints: [0; 8],
            joint_count: 0,
        }
    }

    #[test]
    fn settle_orders_counts_and_retires() {
        let mut batches = Batches::new();
        let opaque = identity(2, false);
        let blended = identity(1, true);
        batches.ensure(opaque, &cluster(0), &geometry(10));
        batches.adjust(opaque, 2);
        batches.ensure(blended, &cluster(0), &geometry(20));
        batches.adjust(blended, 1);
        assert!(batches.settle(4));
        assert_eq!(batches.table().len(), 2);
        assert_eq!(batches.table()[0].mesh, opaque.mesh);
        assert!(!batches.table()[0].blended);
        assert!(batches.table()[1].blended);
        assert_eq!(batches.depth(), 1);
        assert_eq!(batches.slots(), 8);
        assert!(!batches.settle(4));
        batches.adjust(opaque, -2);
        assert!(batches.settle(4));
        assert_eq!(batches.table().len(), 1);
        assert!(batches.table()[0].blended);
        assert_eq!(batches.depth(), 0);
    }

    #[test]
    fn transmissive_batches_sort_between_opaque_and_blended() {
        let mut batches = Batches::new();
        let blended = identity(1, true);
        let glass = Identity {
            transmissive: true,
            ..identity(2, false)
        };
        let opaque = identity(3, false);
        for held in [blended, glass, opaque] {
            batches.ensure(held, &cluster(0), &geometry(10));
            batches.adjust(held, 1);
        }
        assert!(batches.settle(1));
        let table = batches.table();
        assert_eq!(table[0].mesh, opaque.mesh);
        assert!(!table[0].transmissive && !table[0].blended);
        assert_eq!(table[1].mesh, glass.mesh);
        assert!(table[1].transmissive && !table[1].blended);
        assert_eq!(table[2].mesh, blended.mesh);
        assert!(table[2].blended);
        assert_eq!(batches.depth(), 1);
    }

    #[test]
    fn reflective_batches_share_the_scene_phase() {
        let mut batches = Batches::new();
        let blended = identity(1, true);
        let glass = Identity {
            transmissive: true,
            ..identity(2, false)
        };
        let mirror = Identity {
            reflective: true,
            ..identity(5, false)
        };
        let opaque = identity(3, false);
        for held in [blended, glass, mirror, opaque] {
            batches.ensure(held, &cluster(0), &geometry(10));
            batches.adjust(held, 1);
        }
        assert!(batches.settle(1));
        let table = batches.table();
        assert_eq!(table[0].mesh, opaque.mesh);
        assert_eq!(table[1].mesh, mirror.mesh);
        assert!(table[1].reflective && !table[1].transmissive);
        assert_eq!(table[2].mesh, glass.mesh);
        assert!(table[2].transmissive && !table[2].reflective);
        assert_eq!(table[3].mesh, blended.mesh);
        assert_eq!(batches.depth(), 2);
    }

    #[test]
    fn geometry_change_marks_settle() {
        let mut batches = Batches::new();
        let held = identity(1, false);
        batches.ensure(held, &cluster(0), &geometry(10));
        batches.adjust(held, 1);
        assert!(batches.settle(1));
        batches.ensure(held, &cluster(0), &geometry(10));
        assert!(!batches.settle(1));
        batches.ensure(held, &cluster(0), &geometry(30));
        assert!(batches.settle(1));
        let id = batches.table()[0].id as usize;
        assert_eq!(batches.records()[id].first_index, 30);
    }

    #[test]
    fn cluster_batches_chain_within_their_group() {
        let mut batches = Batches::new();
        let first = identity(1, false);
        let second = Identity {
            cluster: 1,
            ..identity(1, false)
        };
        let other = identity(2, false);
        batches.ensure(first, &cluster(0), &geometry(10));
        batches.adjust(first, 1);
        batches.ensure(second, &cluster(36), &geometry(10));
        batches.adjust(second, 1);
        batches.ensure(other, &cluster(0), &geometry(20));
        batches.adjust(other, 1);
        assert!(batches.settle(1));
        let first_id = batches.table()[0].id as usize;
        let second_id = batches.table()[1].id as usize;
        let other_id = batches.table()[2].id as usize;
        assert_eq!(batches.records()[first_id].next as usize, second_id);
        assert_eq!(batches.records()[second_id].next as usize, second_id);
        assert_eq!(batches.records()[other_id].next as usize, other_id);
        assert_eq!(batches.records()[first_id].cone.w, 0.5);
    }
}

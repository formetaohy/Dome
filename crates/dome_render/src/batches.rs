use crate::abi::BatchRecord;
use crate::frame::Batch;
use crate::mesh::{Geometry, Mesh};
use crate::stats::Footprint;
use crate::watermark::Watermark;
use std::collections::HashMap;
use std::mem::size_of;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Identity {
    pub(crate) blended: bool,
    pub(crate) page: u32,
    pub(crate) mesh: Mesh,
    pub(crate) two_sided: bool,
}

impl Identity {
    fn order(&self) -> (bool, u32, bool, u32) {
        (self.blended, self.page, self.two_sided, self.mesh.index())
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

    pub(crate) fn ensure(&mut self, identity: Identity, geometry: &Geometry) -> u32 {
        if let Some(id) = self.ids.get(&identity).copied() {
            let slot = self.slots[id as usize]
                .as_mut()
                .expect("a named batch holds the slot it names");
            if slot.index_count != geometry.index_count
                || slot.index_first != geometry.index_first
                || slot.base_vertex != geometry.first
            {
                slot.index_count = geometry.index_count;
                slot.index_first = geometry.index_first;
                slot.base_vertex = geometry.first;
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
            index_count: geometry.index_count,
            index_first: geometry.index_first,
            base_vertex: geometry.first,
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
            let held = BatchRecord {
                index_count: slot.index_count,
                base: slot.base,
                first_index: slot.index_first,
                base_vertex: slot.base_vertex,
                position: position as u32,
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
                two_sided: slot.identity.two_sided,
                page: slot.identity.page,
            });
            if !slot.identity.blended {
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
        }
    }

    fn identity(mesh: u32, blended: bool) -> Identity {
        Identity {
            blended,
            page: 0,
            mesh: Mesh::independent(mesh),
            two_sided: false,
        }
    }

    #[test]
    fn settle_orders_counts_and_retires() {
        let mut batches = Batches::new();
        let opaque = identity(2, false);
        let blended = identity(1, true);
        batches.ensure(opaque, &geometry(10));
        batches.adjust(opaque, 2);
        batches.ensure(blended, &geometry(20));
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
    fn geometry_change_marks_settle() {
        let mut batches = Batches::new();
        let held = identity(1, false);
        batches.ensure(held, &geometry(10));
        batches.adjust(held, 1);
        assert!(batches.settle(1));
        batches.ensure(held, &geometry(10));
        assert!(!batches.settle(1));
        batches.ensure(held, &geometry(30));
        assert!(batches.settle(1));
        let id = batches.table()[0].id as usize;
        assert_eq!(batches.records()[id].first_index, 30);
    }
}

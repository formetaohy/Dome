use crate::abi::BatchRecord;
use crate::frame::Batch;
use crate::mesh::{Geometry, Mesh};
use crate::stats::Footprint;
use crate::watermark::Watermark;
use std::collections::HashMap;
use std::mem::size_of;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Identity {
    blended: bool,
    page: u32,
    mesh: Mesh,
    two_sided: bool,
}

impl Identity {
    fn order(&self) -> (bool, u32, bool, u32) {
        (self.blended, self.page, self.two_sided, self.mesh.index())
    }
}

#[derive(Default)]
struct PageBatches {
    stamps: Vec<u64>,
    counts: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Slot {
    identity: Identity,
    epoch: u64,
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
const PAGE_BYTES: u64 = size_of::<PageBatches>() as u64;

pub(crate) struct Batches {
    epoch: u64,
    pages: Vec<PageBatches>,
    touched: Vec<Identity>,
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
    claimed: Vec<(Mesh, Geometry)>,
    mesh_stamps: Vec<u64>,
    mesh_slots: HashMap<Mesh, Vec<u32>>,
    depth: u32,
    watermark: Watermark,
}

impl Batches {
    pub(crate) fn new() -> Self {
        Self {
            epoch: 1,
            pages: Vec::new(),
            touched: Vec::new(),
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
            claimed: Vec::new(),
            mesh_stamps: Vec::new(),
            mesh_slots: HashMap::new(),
            depth: 0,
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
            + self.spans.capacity() as u64 * SPAN_BYTES
            + self.mesh_stamps.capacity() as u64 * size_of::<u64>() as u64
            + self.pages.capacity() as u64 * PAGE_BYTES;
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
        self.mesh_slots.retain(|_, held| !held.is_empty());
        let meshes = self
            .mesh_slots
            .keys()
            .map(|mesh| mesh.index() as usize + 1)
            .max()
            .unwrap_or(0);
        self.mesh_stamps.truncate(meshes);
        for page in &mut self.pages {
            page.stamps.truncate(meshes * 4);
            page.counts.truncate(meshes * 4);
            page.stamps.shrink_to_fit();
            page.counts.shrink_to_fit();
        }
        let pages = self
            .slots
            .iter()
            .flatten()
            .map(|slot| slot.identity.page as usize + 1)
            .max()
            .unwrap_or(1);
        self.pages.truncate(pages);
        self.pages.shrink_to_fit();
        self.slots.shrink_to_fit();
        self.records.shrink_to_fit();
        self.table.shrink_to_fit();
        self.order.shrink_to_fit();
        self.touched.shrink_to_fit();
        self.claimed.shrink_to_fit();
        self.record_dirty.shrink_to_fit();
        self.record_runs.shrink_to_fit();
        self.spans.shrink_to_fit();
        self.ids.shrink_to_fit();
        self.free.shrink_to_fit();
        self.mesh_slots.shrink_to_fit();
    }

    pub(crate) fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.touched.clear();
        self.claimed.clear();
        self.record_dirty.clear();
        self.record_runs.clear();
    }

    pub(crate) fn claim(
        &mut self,
        mesh: Mesh,
        blended: bool,
        two_sided: bool,
        page: u32,
        geometry: &Geometry,
    ) {
        let absent = self.epoch.wrapping_sub(1);
        let epoch = self.epoch;
        let at = Self::slot(mesh, blended, two_sided);
        let touched = &mut self.touched;
        self.pages
            .resize_with(page as usize + 1, PageBatches::default);
        let held = &mut self.pages[page as usize];
        if held.stamps.len() <= at {
            held.stamps.resize(at + 1, absent);
            held.counts.resize(at + 1, 0);
        }
        if held.stamps[at] != epoch {
            held.stamps[at] = epoch;
            held.counts[at] = 0;
            touched.push(Identity {
                blended,
                page,
                mesh,
                two_sided,
            });
        }
        held.counts[at] += 1;
        let held = mesh.index() as usize;
        self.mesh_stamps
            .resize(self.mesh_stamps.len().max(held + 1), absent);
        if self.mesh_stamps[held] != epoch {
            self.mesh_stamps[held] = epoch;
            self.claimed.push((mesh, *geometry));
        }
    }

    pub(crate) fn settle(&mut self, blocks: u32) {
        assert!(
            blocks > 0,
            "a batch reserves a span of at least one block of slots",
        );
        self.touched.sort_unstable_by_key(Identity::order);
        self.touched.dedup();
        self.order.clear();
        let epoch = self.epoch;
        for identity in &self.touched {
            let Some(id) = self.ids.get(identity).copied() else {
                continue;
            };
            self.slots[id as usize]
                .as_mut()
                .expect("a named batch holds the slot it names")
                .epoch = epoch;
        }
        self.retire(epoch);
        for at in 0..self.touched.len() {
            let identity = self.touched[at];
            let id = match self.ids.get(&identity).copied() {
                Some(id) => id,
                None => self.spawn(identity, epoch),
            };
            self.order.push(id);
        }
        for (mesh, geometry) in self.claimed.drain(..) {
            for id in self.mesh_slots.get(&mesh).into_iter().flatten() {
                if let Some(slot) = self.slots[*id as usize].as_mut() {
                    slot.index_count = geometry.index_count;
                    slot.index_first = geometry.index_first;
                    slot.base_vertex = geometry.first;
                }
            }
        }
        for at in 0..self.order.len() {
            self.fit(self.order[at], blocks);
        }
        for at in 0..self.order.len() {
            let id = self.order[at];
            let slot = self.slots[id as usize]
                .as_ref()
                .expect("a fitted batch holds the slot it fits");
            let held = BatchRecord {
                index_count: slot.index_count,
                base: slot.base,
                first_index: slot.index_first,
                base_vertex: slot.base_vertex,
                position: at as u32,
            };
            if self.records.len() <= id as usize {
                self.records.resize(
                    id as usize + 1,
                    BatchRecord {
                        index_count: 0,
                        base: 0,
                        first_index: 0,
                        base_vertex: 0,
                        position: 0,
                    },
                );
            }
            if self.records[id as usize] != held {
                self.records[id as usize] = held;
                self.record_dirty.push(id);
            }
        }
        self.record_dirty.sort_unstable();
        self.record_dirty.dedup();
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

    #[track_caller]
    pub(crate) fn batch_of(&self, mesh: Mesh, blended: bool, two_sided: bool, page: u32) -> u32 {
        let identity = Identity {
            blended,
            page,
            mesh,
            two_sided,
        };
        *self.ids.get(&identity).unwrap_or_else(|| {
            panic!(
                "an instance of mesh {} in material page {page} names a batch its collection holds",
                mesh.index(),
            )
        })
    }

    fn spawn(&mut self, identity: Identity, epoch: u64) -> u32 {
        let id = match self.free.pop() {
            Some(id) => id,
            None => {
                self.slots.push(None);
                self.slots.len() as u32 - 1
            }
        };
        self.ids.insert(identity, id);
        self.mesh_slots.entry(identity.mesh).or_default().push(id);
        self.slots[id as usize] = Some(Slot {
            identity,
            epoch,
            count: 0,
            capacity: 0,
            base: 0,
            index_count: 0,
            index_first: 0,
            base_vertex: 0,
        });
        id
    }

    fn fit(&mut self, id: u32, blocks: u32) {
        let (identity, capacity, base) = {
            let slot = self.slots[id as usize]
                .as_ref()
                .expect("a fitted batch holds the slot it fits");
            (slot.identity, slot.capacity, slot.base)
        };
        let held = &self.pages[identity.page as usize];
        let count = held.counts[Self::slot(identity.mesh, identity.blended, identity.two_sided)];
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

    fn retire(&mut self, epoch: u64) {
        let Batches {
            slots,
            ids,
            free,
            spans,
            mesh_slots,
            ..
        } = self;
        for (id, slot) in slots.iter_mut().enumerate() {
            let Some(held) = slot else {
                continue;
            };
            if held.epoch == epoch {
                continue;
            }
            ids.remove(&held.identity);
            release_span(spans, held.base, held.capacity);
            if let Some(named) = mesh_slots.get_mut(&held.identity.mesh)
                && let Some(at) = named.iter().position(|slot| *slot == id as u32)
            {
                named.swap_remove(at);
            }
            *slot = None;
            free.push(id as u32);
        }
    }

    fn slot(mesh: Mesh, blended: bool, two_sided: bool) -> usize {
        (mesh.index() as usize * 2 + usize::from(blended)) * 2 + usize::from(two_sided)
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

use crate::entity::Entity;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{ops, slice};

const VACANT: u32 = u32::MAX;
const WORD: usize = u64::BITS as usize;
const HISTORY: usize = 1024;

#[derive(Default)]
struct Events {
    entries: Vec<(u64, Entity)>,
    head: usize,
    evicted: u64,
}

impl Events {
    fn push(&mut self, stamp: u64, entity: Entity) {
        self.entries.push((stamp, entity));
        if self.entries.len() - self.head > HISTORY {
            self.evicted = self.entries[self.head].0;
            self.head += 1;
            if self.head >= HISTORY {
                self.entries.drain(..self.head);
                self.head = 0;
            }
        }
    }

    fn retained(&self, since: u64) -> Option<&[(u64, Entity)]> {
        if newer(self.evicted, since) {
            return None;
        }
        let entries = &self.entries[self.head..];
        let start = entries.partition_point(|(stamp, _)| !newer(*stamp, since));
        Some(&entries[start..])
    }

    fn tail(&self) -> &[(u64, Entity)] {
        &self.entries[self.head..]
    }
}

struct History {
    events: UnsafeCell<Events>,
}

unsafe impl Sync for History {}

impl Default for History {
    fn default() -> Self {
        Self {
            events: UnsafeCell::new(Events::default()),
        }
    }
}

impl History {
    fn push(&self, stamp: u64, entity: Entity) {
        unsafe { (*self.events.get()).push(stamp, entity) };
    }

    fn retained(&self, since: u64) -> Option<&[(u64, Entity)]> {
        unsafe { (*self.events.get()).retained(since) }
    }

    fn tail(&self) -> &[(u64, Entity)] {
        unsafe { (*self.events.get()).tail() }
    }
}

#[derive(Default)]
struct Marks {
    words: Vec<AtomicU64>,
    written: AtomicBool,
}

impl Marks {
    fn fit(&mut self, len: usize) {
        self.words
            .resize_with(len.div_ceil(WORD), || AtomicU64::new(0));
    }

    fn mark(&self, dense: usize) {
        let word = self
            .words
            .get(dense / WORD)
            .expect("a marked slot lies inside the word its column holds");
        word.fetch_or(bit(dense), Ordering::Relaxed);
        self.written.store(true, Ordering::Relaxed);
    }

    fn take(&self, dense: usize) -> bool {
        self.words
            .get(dense / WORD)
            .is_some_and(|word| word.fetch_and(!bit(dense), Ordering::Relaxed) & bit(dense) != 0)
    }

    fn swap_remove(&mut self, dense: usize, last: usize) {
        let held = self.take(last);
        self.words.truncate(last.div_ceil(WORD));
        if dense == last {
            return;
        }
        let word = self
            .words
            .get(dense / WORD)
            .expect("a swapped slot lies inside the word its column holds");
        if held {
            word.fetch_or(bit(dense), Ordering::Relaxed);
        } else {
            word.fetch_and(!bit(dense), Ordering::Relaxed);
        }
    }

    fn drain(&mut self, entities: &[Entity], out: &mut Vec<Entity>) {
        if !self.written.swap(false, Ordering::Relaxed) {
            return;
        }
        for (word, held) in self.words.iter_mut().enumerate() {
            let mut rest = *held.get_mut();
            if rest == 0 {
                continue;
            }
            *held.get_mut() = 0;
            while rest != 0 {
                let dense = word * WORD + rest.trailing_zeros() as usize;
                rest &= rest - 1;
                if let Some(entity) = entities.get(dense) {
                    out.push(*entity);
                }
            }
        }
    }
}

pub struct Column<T> {
    sparse: Vec<u32>,
    entities: Vec<Entity>,
    values: Vec<T>,
    marks: Marks,
    generation: AtomicU64,
    membership: AtomicU64,
    changed: Vec<AtomicU64>,
    added: Vec<AtomicU64>,
    changed_events: History,
    added_events: History,
    removed_events: History,
}

impl<T> Column<T> {
    pub fn new() -> Self {
        Self {
            sparse: Vec::new(),
            entities: Vec::new(),
            values: Vec::new(),
            marks: Marks::default(),
            generation: AtomicU64::new(0),
            membership: AtomicU64::new(0),
            changed: Vec::new(),
            added: Vec::new(),
            changed_events: History::default(),
            added_events: History::default(),
            removed_events: History::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn membership(&self) -> u64 {
        self.membership.load(Ordering::Acquire)
    }

    fn next_generation(&self) -> u64 {
        let next = self
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        if next == 0 {
            self.generation
                .fetch_add(1, Ordering::AcqRel)
                .wrapping_add(1)
        } else {
            next
        }
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn contains(&self, entity: Entity) -> bool {
        self.dense(entity).is_some()
    }

    pub fn get(&self, entity: Entity) -> Option<&T> {
        self.values.get(self.dense(entity)?)
    }

    pub fn get_mut(&mut self, entity: Entity) -> Option<Mut<'_, T>> {
        let dense = self.dense(entity)?;
        let Self {
            values,
            marks,
            generation,
            changed,
            changed_events,
            ..
        } = self;
        Some(Mut {
            value: values.get_mut(dense)?,
            entity,
            marks,
            generation,
            changed: changed.get(dense)?,
            changed_events,
            dense,
        })
    }

    pub fn insert(&mut self, entity: Entity, value: T) -> Option<T> {
        let stamp = self.next_generation();
        if let Some(index) = self.dense(entity) {
            self.changed[index].store(stamp, Ordering::Release);
            self.changed_events.push(stamp, entity);
            return Some(std::mem::replace(&mut self.values[index], value));
        }
        let dense = self.entities.len();
        let slot = entity.index() as usize;
        if self.sparse.len() <= slot {
            self.sparse.resize(slot + 1, VACANT);
        }
        self.sparse[slot] = dense as u32;
        self.entities.push(entity);
        self.values.push(value);
        self.changed.push(AtomicU64::new(stamp));
        self.added.push(AtomicU64::new(stamp));
        self.changed_events.push(stamp, entity);
        self.added_events.push(stamp, entity);
        self.marks.fit(self.values.len());
        self.membership.fetch_add(1, Ordering::AcqRel);
        None
    }

    pub fn remove(&mut self, entity: Entity) -> Option<T> {
        let dense = self.dense(entity)?;
        let stamp = self.next_generation();
        self.removed_events.push(stamp, entity);
        self.sparse[entity.index() as usize] = VACANT;
        self.entities.swap_remove(dense);
        let removed = self.values.swap_remove(dense);
        self.changed.swap_remove(dense);
        self.added.swap_remove(dense);
        let moved = self.values.len();
        if let Some(last) = self.entities.get(dense) {
            self.sparse[last.index() as usize] = dense as u32;
        }
        self.marks.swap_remove(dense, moved);
        self.membership.fetch_add(1, Ordering::AcqRel);
        Some(removed)
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities.iter().copied()
    }

    pub(crate) fn entity_at(&self, dense: usize) -> Option<Entity> {
        self.entities.get(dense).copied()
    }

    pub(crate) fn value_at(&self, dense: usize) -> Option<&T> {
        self.values.get(dense)
    }

    pub(crate) fn dense_index(&self, entity: Entity) -> Option<usize> {
        self.dense(entity)
    }

    pub(crate) fn get_mut_at(&mut self, dense: usize) -> Option<Mut<'_, T>> {
        let entity = *self.entities.get(dense)?;
        let Self {
            values,
            marks,
            generation,
            changed,
            changed_events,
            ..
        } = self;
        Some(Mut {
            value: values.get_mut(dense)?,
            entity,
            marks,
            generation,
            changed: changed.get(dense)?,
            changed_events,
            dense,
        })
    }

    pub fn iter(&self) -> Iter<'_, T> {
        Iter {
            entities: self.entities.iter().copied(),
            values: self.values.iter(),
        }
    }

    pub fn iter_mut(&mut self) -> IterMut<'_, T> {
        let Self {
            entities,
            values,
            marks,
            generation,
            changed,
            changed_events,
            ..
        } = self;
        IterMut {
            entities,
            values: values.iter_mut(),
            changed: changed.iter(),
            marks,
            generation,
            changed_events,
            at: 0,
        }
    }

    pub fn changed_since(&self, since: u64) -> Changed<'_, T> {
        let source = match self.changed_events.retained(since) {
            Some(events) => Source::Log {
                entities: &self.entities,
                values: &self.values,
                stamps: &self.changed,
                sparse: &self.sparse,
                events,
                since,
                at: 0,
            },
            None => Source::Scan {
                entities: &self.entities,
                values: &self.values,
                stamps: &self.changed,
                since,
                at: 0,
            },
        };
        Changed { source }
    }

    pub fn added_since(&self, since: u64) -> Added<'_, T> {
        let source = match self.added_events.retained(since) {
            Some(events) => Source::Log {
                entities: &self.entities,
                values: &self.values,
                stamps: &self.added,
                sparse: &self.sparse,
                events,
                since,
                at: 0,
            },
            None => Source::Scan {
                entities: &self.entities,
                values: &self.values,
                stamps: &self.added,
                since,
                at: 0,
            },
        };
        Added { source }
    }

    pub fn removed_since(&self, since: u64) -> Removed<'_> {
        match self.removed_events.retained(since) {
            Some(events) => Removed {
                events,
                since,
                at: 0,
                truncated: false,
            },
            None => Removed {
                events: self.removed_events.tail(),
                since,
                at: 0,
                truncated: true,
            },
        }
    }

    pub(crate) fn drain_marks(&mut self, out: &mut Vec<Entity>) {
        self.marks.drain(&self.entities, out);
    }

    pub(crate) fn marked_entities(&self) -> Vec<Entity> {
        let mut marked = Vec::new();
        for (word, held) in self.marks.words.iter().enumerate() {
            let mut rest = held.load(Ordering::Relaxed);
            while rest != 0 {
                let dense = word * WORD + rest.trailing_zeros() as usize;
                rest &= rest - 1;
                if let Some(entity) = self.entities.get(dense) {
                    marked.push(*entity);
                }
            }
        }
        marked.sort_unstable();
        marked
    }

    fn dense(&self, entity: Entity) -> Option<usize> {
        let dense = *self.sparse.get(entity.index() as usize)?;
        if dense == VACANT {
            return None;
        }
        let dense = dense as usize;
        (self.entities.get(dense) == Some(&entity)).then_some(dense)
    }
}

fn bit(dense: usize) -> u64 {
    1 << (dense % WORD)
}

impl<T> Default for Column<T> {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Mut<'a, T> {
    value: &'a mut T,
    entity: Entity,
    marks: &'a Marks,
    generation: &'a AtomicU64,
    changed: &'a AtomicU64,
    changed_events: &'a History,
    dense: usize,
}

impl<'a, T> Mut<'a, T> {
    pub fn into_inner(self) -> &'a mut T {
        self.marked();
        self.value
    }

    fn marked(&self) {
        let mut next = self
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        if next == 0 {
            next = self
                .generation
                .fetch_add(1, Ordering::AcqRel)
                .wrapping_add(1);
        }
        self.changed.store(next, Ordering::Release);
        self.changed_events.push(next, self.entity);
        self.marks.mark(self.dense);
    }
}

impl<T> ops::Deref for Mut<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
    }
}

impl<T> ops::DerefMut for Mut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.marked();
        self.value
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Mut<'_, T> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.value.fmt(out)
    }
}

pub struct Iter<'a, T> {
    entities: std::iter::Copied<slice::Iter<'a, Entity>>,
    values: slice::Iter<'a, T>,
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = (Entity, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        let entity = self.entities.next()?;
        let value = self.values.next()?;
        Some((entity, value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.values.size_hint()
    }
}

impl<T> ExactSizeIterator for Iter<'_, T> {}

pub struct IterMut<'a, T> {
    entities: &'a [Entity],
    values: slice::IterMut<'a, T>,
    changed: slice::Iter<'a, AtomicU64>,
    marks: &'a Marks,
    generation: &'a AtomicU64,
    changed_events: &'a History,
    at: usize,
}

impl<'a, T> Iterator for IterMut<'a, T> {
    type Item = (Entity, Mut<'a, T>);

    fn next(&mut self) -> Option<Self::Item> {
        let entity = *self.entities.get(self.at)?;
        let value = self.values.next()?;
        let changed = self.changed.next()?;
        let dense = self.at;
        self.at += 1;
        Some((
            entity,
            Mut {
                value,
                entity,
                marks: self.marks,
                generation: self.generation,
                changed,
                changed_events: self.changed_events,
                dense,
            },
        ))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.values.size_hint()
    }
}

impl<T> ExactSizeIterator for IterMut<'_, T> {}

enum Source<'a, T> {
    Scan {
        entities: &'a [Entity],
        values: &'a [T],
        stamps: &'a [AtomicU64],
        since: u64,
        at: usize,
    },
    Log {
        entities: &'a [Entity],
        values: &'a [T],
        stamps: &'a [AtomicU64],
        sparse: &'a [u32],
        events: &'a [(u64, Entity)],
        since: u64,
        at: usize,
    },
}

impl<'a, T> Source<'a, T> {
    fn next(&mut self) -> Option<(Entity, &'a T)> {
        match self {
            Self::Scan {
                entities,
                values,
                stamps,
                since,
                at,
            } => {
                while *at < values.len() {
                    let index = *at;
                    *at += 1;
                    if newer(stamps[index].load(Ordering::Acquire), *since) {
                        return Some((entities[index], &values[index]));
                    }
                }
                None
            }
            Self::Log {
                entities,
                values,
                stamps,
                sparse,
                events,
                since,
                at,
            } => {
                while *at < events.len() {
                    let (stamp, entity) = events[*at];
                    *at += 1;
                    if !newer(stamp, *since) {
                        continue;
                    }
                    let Some(dense) = sparse.get(entity.index() as usize).copied() else {
                        continue;
                    };
                    if dense == VACANT {
                        continue;
                    }
                    let dense = dense as usize;
                    if entities.get(dense) != Some(&entity) {
                        continue;
                    }
                    if stamps[dense].load(Ordering::Acquire) != stamp {
                        continue;
                    }
                    return Some((entity, &values[dense]));
                }
                None
            }
        }
    }

    fn upper(&self) -> usize {
        match self {
            Self::Scan { values, at, .. } => values.len() - *at,
            Self::Log { events, at, .. } => events.len() - *at,
        }
    }
}

pub struct Changed<'a, T> {
    source: Source<'a, T>,
}

impl<'a, T> Changed<'a, T> {
    pub(crate) fn empty(since: u64) -> Self {
        Self {
            source: Source::Scan {
                entities: &[],
                values: &[],
                stamps: &[],
                since,
                at: 0,
            },
        }
    }
}

impl<'a, T> Iterator for Changed<'a, T> {
    type Item = (Entity, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        self.source.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.source.upper()))
    }
}

pub struct Added<'a, T> {
    source: Source<'a, T>,
}

impl<'a, T> Added<'a, T> {
    pub(crate) fn empty(since: u64) -> Self {
        Self {
            source: Source::Scan {
                entities: &[],
                values: &[],
                stamps: &[],
                since,
                at: 0,
            },
        }
    }
}

impl<'a, T> Iterator for Added<'a, T> {
    type Item = (Entity, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        self.source.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.source.upper()))
    }
}

pub struct Removed<'a> {
    events: &'a [(u64, Entity)],
    since: u64,
    at: usize,
    truncated: bool,
}

impl Removed<'_> {
    pub(crate) fn empty() -> Self {
        Self {
            events: &[],
            since: 0,
            at: 0,
            truncated: false,
        }
    }

    pub fn complete(&self) -> bool {
        !self.truncated
    }
}

impl<'a> Iterator for Removed<'a> {
    type Item = Entity;

    fn next(&mut self) -> Option<Self::Item> {
        while self.at < self.events.len() {
            let (stamp, entity) = self.events[self.at];
            self.at += 1;
            if newer(stamp, self.since) {
                return Some(entity);
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.events.len() - self.at))
    }
}

fn newer(stamp: u64, since: u64) -> bool {
    let delta = stamp.wrapping_sub(since);
    delta != 0 && delta <= (u64::MAX >> 1)
}

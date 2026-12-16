use crate::entity::Entity;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{ops, slice};

const VACANT: u32 = u32::MAX;
const WORD: usize = u64::BITS as usize;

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
    changed: Vec<AtomicU64>,
    added: Vec<AtomicU64>,
}

impl<T> Column<T> {
    pub fn new() -> Self {
        Self {
            sparse: Vec::new(),
            entities: Vec::new(),
            values: Vec::new(),
            marks: Marks::default(),
            generation: AtomicU64::new(0),
            changed: Vec::new(),
            added: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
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
            ..
        } = self;
        Some(Mut {
            value: values.get_mut(dense)?,
            marks,
            generation,
            changed: changed.get(dense)?,
            dense,
        })
    }

    pub fn insert(&mut self, entity: Entity, value: T) -> Option<T> {
        let stamp = self.next_generation();
        if let Some(index) = self.dense(entity) {
            self.changed[index].store(stamp, Ordering::Release);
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
        self.marks.fit(self.values.len());
        None
    }

    pub fn remove(&mut self, entity: Entity) -> Option<T> {
        let dense = self.dense(entity)?;
        self.next_generation();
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
        Some(removed)
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities.iter().copied()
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
            ..
        } = self;
        IterMut {
            entities,
            values: values.iter_mut(),
            changed: changed.iter(),
            marks,
            generation,
            at: 0,
        }
    }

    pub fn changed_since(&self, since: u64) -> Changed<'_, T> {
        Changed {
            entities: &self.entities,
            values: &self.values,
            stamps: &self.changed,
            since,
            at: 0,
        }
    }

    pub fn added_since(&self, since: u64) -> Added<'_, T> {
        Added {
            entities: &self.entities,
            values: &self.values,
            stamps: &self.added,
            since,
            at: 0,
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
    marks: &'a Marks,
    generation: &'a AtomicU64,
    changed: &'a AtomicU64,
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
                marks: self.marks,
                generation: self.generation,
                changed,
                dense,
            },
        ))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.values.size_hint()
    }
}

impl<T> ExactSizeIterator for IterMut<'_, T> {}

pub struct Changed<'a, T> {
    entities: &'a [Entity],
    values: &'a [T],
    stamps: &'a [AtomicU64],
    since: u64,
    at: usize,
}

impl<'a, T> Changed<'a, T> {
    pub(crate) fn empty(since: u64) -> Self {
        Self {
            entities: &[],
            values: &[],
            stamps: &[],
            since,
            at: 0,
        }
    }
}

impl<'a, T> Iterator for Changed<'a, T> {
    type Item = (Entity, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        while self.at < self.values.len() {
            let at = self.at;
            self.at += 1;
            if newer(self.stamps[at].load(Ordering::Acquire), self.since) {
                return Some((self.entities[at], &self.values[at]));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.values.len() - self.at))
    }
}

pub struct Added<'a, T> {
    entities: &'a [Entity],
    values: &'a [T],
    stamps: &'a [AtomicU64],
    since: u64,
    at: usize,
}

impl<'a, T> Added<'a, T> {
    pub(crate) fn empty(since: u64) -> Self {
        Self {
            entities: &[],
            values: &[],
            stamps: &[],
            since,
            at: 0,
        }
    }
}

impl<'a, T> Iterator for Added<'a, T> {
    type Item = (Entity, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        while self.at < self.values.len() {
            let at = self.at;
            self.at += 1;
            if newer(self.stamps[at].load(Ordering::Acquire), self.since) {
                return Some((self.entities[at], &self.values[at]));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.values.len() - self.at))
    }
}

fn newer(stamp: u64, since: u64) -> bool {
    let delta = stamp.wrapping_sub(since);
    delta != 0 && delta <= (u64::MAX >> 1)
}

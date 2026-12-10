use crate::entity::Entity;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{ops, slice};

const VACANT: u32 = u32::MAX;
const WORD: usize = u64::BITS as usize;

pub struct Column<T> {
    sparse: Vec<u32>,
    entities: Vec<Entity>,
    values: Vec<T>,
    marks: Vec<AtomicU64>,
    written: AtomicBool,
    generation: u64,
}

impl<T> Column<T> {
    pub fn new() -> Self {
        Self {
            sparse: Vec::new(),
            entities: Vec::new(),
            values: Vec::new(),
            marks: Vec::new(),
            written: AtomicBool::new(false),
            generation: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn generation(&self) -> u64 {
        self.generation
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
            written,
            ..
        } = self;
        Some(Mut {
            value: values.get_mut(dense)?,
            mark: marks.get(dense / WORD)?,
            written,
            bit: bit(dense),
        })
    }

    pub fn insert(&mut self, entity: Entity, value: T) -> Option<T> {
        self.generation = self.generation.wrapping_add(1);
        if let Some(index) = self.dense(entity) {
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
        self.marks
            .resize_with(self.values.len().div_ceil(WORD), || AtomicU64::new(0));
        None
    }

    pub fn remove(&mut self, entity: Entity) -> Option<T> {
        let dense = self.dense(entity)?;
        self.generation = self.generation.wrapping_add(1);
        self.sparse[entity.index() as usize] = VACANT;
        self.entities.swap_remove(dense);
        let removed = self.values.swap_remove(dense);
        let moved = self.values.len();
        if let Some(last) = self.entities.get(dense) {
            self.sparse[last.index() as usize] = dense as u32;
        }
        if dense < moved && self.marked(moved) {
            self.marks[dense / WORD].fetch_or(bit(dense), Ordering::Relaxed);
        }
        self.marks.truncate(moved.div_ceil(WORD));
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
            written,
            ..
        } = self;
        IterMut {
            entities,
            values: values.iter_mut(),
            marks,
            written,
            at: 0,
        }
    }

    pub(crate) fn drain_marks(&mut self, out: &mut Vec<Entity>) {
        if !self.written.swap(false, Ordering::Relaxed) {
            return;
        }
        for (word, held) in self.marks.iter_mut().enumerate() {
            let mut rest = *held.get_mut();
            if rest == 0 {
                continue;
            }
            *held.get_mut() = 0;
            while rest != 0 {
                let dense = word * WORD + rest.trailing_zeros() as usize;
                rest &= rest - 1;
                if let Some(entity) = self.entities.get(dense) {
                    out.push(*entity);
                }
            }
        }
    }

    fn marked(&self, dense: usize) -> bool {
        self.marks
            .get(dense / WORD)
            .is_some_and(|held| held.load(Ordering::Relaxed) & bit(dense) != 0)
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
    mark: &'a AtomicU64,
    written: &'a AtomicBool,
    bit: u64,
}

impl<'a, T> Mut<'a, T> {
    pub fn into_inner(self) -> &'a mut T {
        self.marked();
        self.value
    }

    fn marked(&self) {
        self.mark.fetch_or(self.bit, Ordering::Relaxed);
        self.written.store(true, Ordering::Relaxed);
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
    marks: &'a [AtomicU64],
    written: &'a AtomicBool,
    at: usize,
}

impl<'a, T> Iterator for IterMut<'a, T> {
    type Item = (Entity, Mut<'a, T>);

    fn next(&mut self) -> Option<Self::Item> {
        let entity = *self.entities.get(self.at)?;
        let value = self.values.next()?;
        let mark = self.marks.get(self.at / WORD)?;
        let bit = bit(self.at);
        self.at += 1;
        Some((
            entity,
            Mut {
                value,
                mark,
                written: self.written,
                bit,
            },
        ))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.values.size_hint()
    }
}

impl<T> ExactSizeIterator for IterMut<'_, T> {}

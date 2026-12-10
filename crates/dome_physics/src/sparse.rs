const ABSENT: u32 = u32::MAX;

#[derive(Default)]
pub(crate) struct Sparse {
    dense: Vec<u32>,
    slots: Vec<u32>,
}

impl Sparse {
    pub(crate) fn insert(&mut self, value: u32) -> bool {
        let at = value as usize;
        if self.slots.len() <= at {
            self.slots.resize(at + 1, ABSENT);
        }
        if self.slots[at] != ABSENT {
            return false;
        }
        self.slots[at] = self.dense.len() as u32;
        self.dense.push(value);
        true
    }

    pub(crate) fn remove(&mut self, value: u32) -> bool {
        let Some(slot) = self.slots.get_mut(value as usize) else {
            return false;
        };
        let at = *slot;
        if at == ABSENT {
            return false;
        }
        *slot = ABSENT;
        self.dense.swap_remove(at as usize);
        if let Some(moved) = self.dense.get(at as usize) {
            self.slots[*moved as usize] = at;
        }
        true
    }

    pub(crate) fn contains(&self, value: u32) -> bool {
        self.slots
            .get(value as usize)
            .is_some_and(|held| *held != ABSENT)
    }

    pub(crate) fn clear(&mut self) {
        for value in self.dense.drain(..) {
            self.slots[value as usize] = ABSENT;
        }
    }

    pub(crate) fn at(&self, index: usize) -> u32 {
        self.dense[index]
    }

    pub(crate) fn len(&self) -> usize {
        self.dense.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.dense.iter().copied()
    }
}

use dome_ecs::Entity;
use std::collections::HashMap;

pub(crate) struct PointSlot {
    held: HashMap<Entity, u32>,
    taken: Vec<Option<Entity>>,
    free: Vec<u32>,
    adopted: Vec<u32>,
}

impl PointSlot {
    pub(crate) fn new(capacity: u32) -> Self {
        Self {
            held: HashMap::new(),
            taken: vec![None; capacity as usize],
            free: (0..capacity).rev().collect(),
            adopted: Vec::new(),
        }
    }

    pub(crate) fn capacity(&self) -> u32 {
        self.taken.len() as u32
    }

    pub(crate) fn adopted(&self) -> &[u32] {
        &self.adopted
    }

    pub(crate) fn adopt(&mut self, visible: &[Entity]) -> Vec<Option<u32>> {
        self.adopted.clear();
        for (slot, held) in self.taken.iter_mut().enumerate() {
            let Some(entity) = *held else {
                continue;
            };
            if visible.contains(&entity) {
                continue;
            }
            *held = None;
            self.held.remove(&entity);
            self.free.push(slot as u32);
        }
        visible
            .iter()
            .map(|entity| match self.held.get(entity).copied() {
                Some(slot) => Some(slot),
                None => self.free.pop().inspect(|slot| {
                    self.held.insert(*entity, *slot);
                    self.taken[*slot as usize] = Some(*entity);
                    self.adopted.push(*slot);
                }),
            })
            .collect()
    }
}

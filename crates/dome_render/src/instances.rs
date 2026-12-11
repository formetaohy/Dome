use crate::abi::InstanceRecord;
use crate::material::Material;
use crate::mesh::Mesh;
use crate::palette::{Skinning, Stamp};
use dome_ecs::Entity;
use dome_math::{Mat4, Transform, Vec3};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Source {
    pub(crate) transform: Transform,
    pub(crate) model: Mat4,
    pub(crate) mirrored: bool,
    pub(crate) mesh: Mesh,
    pub(crate) material: Material,
    pub(crate) tint: Vec3,
    pub(crate) blended: bool,
    pub(crate) two_sided: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Key {
    pub(crate) source: Source,
    pub(crate) bounds: (Vec3, f32),
    pub(crate) batch: u32,
    pub(crate) skinning: Skinning,
    pub(crate) pose: Option<Stamp>,
    pub(crate) vertex: u32,
    pub(crate) skin: u32,
}

pub(crate) struct Slot {
    pub(crate) entity: Entity,
    pub(crate) epoch: u64,
    pub(crate) staged: Option<Source>,
    pub(crate) skinning: Skinning,
    pub(crate) pose: Option<Stamp>,
    pub(crate) bounds: Option<(Vec3, f32)>,
    pub(crate) key: Option<Key>,
    pub(crate) previous: Option<Mat4>,
    pub(crate) sampled: Option<Mat4>,
    pub(crate) record: Option<InstanceRecord>,
}

impl Slot {
    pub(crate) fn source(&self) -> Source {
        self.staged
            .expect("a claimed slot stages the instance its entity holds")
    }
}

pub(crate) struct Instances {
    slots: Vec<Slot>,
    lookup: HashMap<Entity, u32>,
    epoch: u64,
    dirty: Vec<u32>,
    moved: Vec<u32>,
    removed: Vec<Entity>,
    removed_bounds: Vec<(Vec3, f32)>,
}

impl Instances {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            lookup: HashMap::new(),
            epoch: 0,
            dirty: Vec::new(),
            moved: Vec::new(),
            removed: Vec::new(),
            removed_bounds: Vec::new(),
        }
    }

    pub(crate) fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.dirty.clear();
        self.removed.clear();
        self.removed_bounds.clear();
    }

    pub(crate) fn claim(&mut self, entity: Entity) {
        let epoch = self.epoch;
        match self.lookup.get(&entity) {
            Some(index) => {
                let slot = &mut self.slots[*index as usize];
                slot.epoch = epoch;
                slot.staged = None;
            }
            None => {
                let index = self.slots.len() as u32;
                self.slots.push(Slot {
                    entity,
                    epoch,
                    staged: None,
                    skinning: crate::palette::NONE,
                    pose: None,
                    bounds: None,
                    key: None,
                    previous: None,
                    sampled: None,
                    record: None,
                });
                self.lookup.insert(entity, index);
            }
        }
    }

    pub(crate) fn settle(&mut self) {
        self.moved.clear();
        let mut index = 0;
        while index < self.slots.len() {
            if self.slots[index].epoch == self.epoch {
                index += 1;
                continue;
            }
            let removed = self.slots.swap_remove(index);
            self.lookup.remove(&removed.entity);
            if let Some(record) = removed.record {
                self.removed_bounds.push((
                    Vec3::new(record.bounds.x, record.bounds.y, record.bounds.z),
                    record.bounds.w,
                ));
            }
            self.removed.push(removed.entity);
            if let Some(held) = self.slots.get(index) {
                self.lookup.insert(held.entity, index as u32);
                self.moved.push(index as u32);
            }
        }
        let len = self.slots.len() as u32;
        self.dirty
            .extend(self.moved.iter().copied().filter(|held| *held < len));
    }

    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn slots(&self) -> &[Slot] {
        &self.slots
    }

    #[track_caller]
    pub(crate) fn at(&self, index: usize) -> &Slot {
        assert!(
            index < self.slots.len(),
            "slot {index} of {}",
            self.slots.len()
        );
        &self.slots[index]
    }

    pub(crate) fn at_mut(&mut self, index: usize) -> &mut Slot {
        &mut self.slots[index]
    }

    pub(crate) fn slot_of(&self, entity: Entity) -> Option<u32> {
        self.lookup.get(&entity).copied()
    }

    pub(crate) fn dirty(&self) -> &[u32] {
        &self.dirty
    }

    pub(crate) fn removed(&self) -> &[Entity] {
        &self.removed
    }

    pub(crate) fn removed_bounds(&self) -> &[(Vec3, f32)] {
        &self.removed_bounds
    }

    pub(crate) fn mark(&mut self, index: usize) {
        self.dirty.push(index as u32);
    }
}

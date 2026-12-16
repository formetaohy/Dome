use crate::abi::InstanceRecord;
use crate::batches::Identity;
use crate::material::Material;
use crate::mesh::Mesh;
use crate::palette::{Skinning, Stamp};
use dome_ecs::Entity;
use dome_math::{Mat4, Vec3};

const VACANT: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Source {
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
    pub(crate) lod_batches: [u32; 4],
    pub(crate) skinning: Skinning,
    pub(crate) pose: Option<Stamp>,
    pub(crate) vertex: u32,
    pub(crate) skin: u32,
    pub(crate) morph_weights: [f32; 4],
}

pub(crate) struct Slot {
    pub(crate) entity: Entity,
    pub(crate) key: Option<Key>,
    pub(crate) batch_identity: Option<Identity>,
    pub(crate) batch: u32,
    pub(crate) lod_batches: [u32; 4],
    pub(crate) lod_counts: [u32; 4],
    pub(crate) skinning: Skinning,
    pub(crate) pose: Option<Stamp>,
    pub(crate) bounds: Option<(Vec3, f32)>,
    pub(crate) previous: Option<Mat4>,
    pub(crate) sampled: Option<Mat4>,
    pub(crate) record: Option<InstanceRecord>,
}

pub(crate) struct Instances {
    dense: Vec<Slot>,
    sparse: Vec<u32>,
    spheres: Vec<(Vec3, f32)>,
    dirty: std::collections::BTreeSet<u32>,
    removed: Vec<Entity>,
    removed_bounds: Vec<(Vec3, f32)>,
    structure: bool,
    bounds_changed: bool,
}

impl Instances {
    pub(crate) fn new() -> Self {
        Self {
            dense: Vec::new(),
            sparse: Vec::new(),
            spheres: Vec::new(),
            dirty: std::collections::BTreeSet::new(),
            removed: Vec::new(),
            removed_bounds: Vec::new(),
            structure: false,
            bounds_changed: false,
        }
    }

    pub(crate) fn begin(&mut self) {
        self.dirty.clear();
        self.removed.clear();
        self.removed_bounds.clear();
        self.structure = false;
        self.bounds_changed = false;
    }

    pub(crate) fn insert(&mut self, entity: Entity) -> usize {
        assert!(
            self.slot_of(entity).is_none(),
            "an instance slot of entity {} is inserted twice",
            entity.index()
        );
        let at = entity.index() as usize;
        if self.sparse.len() <= at {
            self.sparse.resize(at + 1, VACANT);
        }
        let dense = self.dense.len();
        self.sparse[at] = dense as u32;
        self.dense.push(Slot {
            entity,
            key: None,
            batch_identity: None,
            batch: 0,
            lod_batches: [0; 4],
            lod_counts: [0; 4],
            skinning: crate::palette::NONE,
            pose: None,
            bounds: None,
            previous: None,
            sampled: None,
            record: None,
        });
        self.spheres.push((Vec3::ZERO, 0.0));
        self.structure = true;
        dense
    }

    pub(crate) fn remove(&mut self, entity: Entity) -> Option<Slot> {
        let dense = self.slot_of(entity)?;
        let at = dense as usize;
        self.sparse[entity.index() as usize] = VACANT;
        if let Some(record) = self.dense[at].record {
            self.removed_bounds.push((
                Vec3::new(record.bounds.x, record.bounds.y, record.bounds.z),
                record.bounds.w,
            ));
        }
        self.removed.push(entity);
        let last = self.dense.len() - 1;
        let removed = self.dense.swap_remove(at);
        self.spheres.swap_remove(at);
        if at != last {
            let moved = self.dense[at].entity;
            self.sparse[moved.index() as usize] = dense;
            self.dirty.insert(dense);
        }
        self.structure = true;
        Some(removed)
    }

    pub(crate) fn len(&self) -> usize {
        self.dense.len()
    }

    pub(crate) fn slots(&self) -> &[Slot] {
        &self.dense
    }

    #[track_caller]
    pub(crate) fn at(&self, index: usize) -> &Slot {
        assert!(
            index < self.dense.len(),
            "slot {index} of {}",
            self.dense.len()
        );
        &self.dense[index]
    }

    pub(crate) fn at_mut(&mut self, index: usize) -> &mut Slot {
        &mut self.dense[index]
    }

    pub(crate) fn slot_of(&self, entity: Entity) -> Option<u32> {
        let dense = *self.sparse.get(entity.index() as usize)?;
        if dense == VACANT {
            return None;
        }
        (self.dense.get(dense as usize).map(|slot| slot.entity) == Some(entity)).then_some(dense)
    }

    pub(crate) fn dirty(&self) -> &std::collections::BTreeSet<u32> {
        &self.dirty
    }

    pub(crate) fn removed(&self) -> &[Entity] {
        &self.removed
    }

    pub(crate) fn removed_bounds(&self) -> &[(Vec3, f32)] {
        &self.removed_bounds
    }

    pub(crate) fn spheres(&self) -> &[(Vec3, f32)] {
        &self.spheres
    }

    pub(crate) fn structure_changed(&self) -> bool {
        self.structure
    }

    pub(crate) fn bounds_changed(&self) -> bool {
        self.bounds_changed
    }

    pub(crate) fn mark(&mut self, index: usize) {
        self.dirty.insert(index as u32);
    }

    pub(crate) fn set_sphere(&mut self, index: usize, bounds: (Vec3, f32)) {
        if self.spheres[index] != bounds {
            self.spheres[index] = bounds;
            self.bounds_changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::World;

    fn entities(count: usize) -> Vec<Entity> {
        let mut world = World::new();
        (0..count).map(|_| world.spawn()).collect()
    }

    #[test]
    fn sparse_slots_survive_removal_and_swap() {
        let [a, b, c] = entities(3).try_into().expect("three entities");
        let mut instances = Instances::new();
        instances.begin();
        assert_eq!(instances.insert(a), 0);
        assert_eq!(instances.insert(b), 1);
        assert_eq!(instances.insert(c), 2);
        instances.set_sphere(2, (Vec3::new(3.0, 0.0, 0.0), 1.5));
        assert!(instances.structure_changed() && instances.bounds_changed());
        instances.begin();
        assert!(!instances.structure_changed() && !instances.bounds_changed());
        let removed = instances.remove(b).expect("b held a slot");
        assert_eq!(removed.entity, b);
        assert_eq!(instances.slot_of(b), None);
        assert_eq!(instances.slot_of(c), Some(1));
        assert_eq!(instances.slot_of(a), Some(0));
        assert_eq!(instances.spheres()[1], (Vec3::new(3.0, 0.0, 0.0), 1.5));
        assert_eq!(instances.removed(), &[b]);
        assert!(instances.dirty().contains(&1));
        assert!(instances.remove(b).is_none());
    }

    #[test]
    fn dirty_marks_are_sorted_and_unique() {
        let mut instances = Instances::new();
        instances.mark(4);
        instances.mark(1);
        instances.mark(4);
        instances.mark(2);
        let collected: Vec<u32> = instances.dirty().iter().copied().collect();
        assert_eq!(collected, [1, 2, 4]);
        instances.begin();
        assert!(instances.dirty().is_empty());
    }

    #[test]
    fn a_removed_entity_can_be_inserted_again() {
        let [a, b] = entities(2).try_into().expect("two entities");
        let mut instances = Instances::new();
        instances.insert(a);
        instances.remove(a);
        assert_eq!(instances.slot_of(a), None);
        assert_eq!(instances.insert(b), 0);
        assert_eq!(instances.slot_of(b), Some(0));
    }
}

use crate::component::Component;
use crate::hierarchy::{
    EffectiveHidden, Hidden, LocalTransform, Parent, PreviousTransform, WorldTransform,
};
use crate::resource::Resource;
use crate::world::World;
use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet};

fn factory<T: Component>(world: &mut World) {
    world.ensure_column::<T>();
}

#[derive(Clone, Debug, Default)]
pub struct Access {
    exclusive: bool,
    component_reads: BTreeSet<TypeId>,
    component_writes: BTreeSet<TypeId>,
    resource_reads: BTreeSet<TypeId>,
    resource_writes: BTreeSet<TypeId>,
    factories: BTreeMap<TypeId, fn(&mut World)>,
    write_world: bool,
}

impl PartialEq for Access {
    fn eq(&self, other: &Self) -> bool {
        self.exclusive == other.exclusive
            && self.component_reads == other.component_reads
            && self.component_writes == other.component_writes
            && self.resource_reads == other.resource_reads
            && self.resource_writes == other.resource_writes
            && self.write_world == other.write_world
    }
}

impl Eq for Access {}

impl Access {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn exclusive() -> Self {
        Self {
            exclusive: true,
            ..Self::default()
        }
    }

    pub fn read_component<T: Component>(mut self) -> Self {
        self.component_reads.insert(TypeId::of::<T>());
        self
    }

    pub fn write_component<T: Component>(mut self) -> Self {
        let key = TypeId::of::<T>();
        self.component_writes.insert(key);
        self.factories.insert(key, factory::<T>);
        self
    }

    pub fn declare_component_write<T: Component>(mut self) -> Self {
        self.component_writes.insert(TypeId::of::<T>());
        self
    }

    pub fn read_resource<T: Resource>(mut self) -> Self {
        self.resource_reads.insert(TypeId::of::<T>());
        self
    }

    pub fn write_resource<T: Resource>(mut self) -> Self {
        self.resource_writes.insert(TypeId::of::<T>());
        self
    }

    pub fn write_world(mut self) -> Self {
        self.write_world = true;
        self
    }

    pub fn merge(mut self, other: &Self) -> Self {
        self.exclusive |= other.exclusive;
        self.component_reads.extend(&other.component_reads);
        self.component_writes.extend(&other.component_writes);
        self.resource_reads.extend(&other.resource_reads);
        self.resource_writes.extend(&other.resource_writes);
        self.factories.extend(
            other
                .factories
                .iter()
                .map(|(key, factory)| (*key, *factory)),
        );
        self.write_world |= other.write_world;
        self
    }

    pub fn covers(&self, other: &Self) -> bool {
        if self.exclusive {
            return true;
        }
        if other.exclusive {
            return false;
        }
        if other.write_world && !self.write_world {
            return false;
        }
        other
            .component_reads
            .iter()
            .all(|key| self.allows_read_component(*key))
            && other
                .component_writes
                .iter()
                .all(|key| self.allows_write_component(*key))
            && other
                .resource_reads
                .iter()
                .all(|key| self.allows_read_resource(*key))
            && other
                .resource_writes
                .iter()
                .all(|key| self.allows_write_resource(*key))
    }

    pub fn is_exclusive(&self) -> bool {
        self.exclusive
    }

    pub(crate) fn allows_write_world(&self) -> bool {
        self.exclusive || self.write_world
    }

    pub(crate) fn allows_propagate(&self) -> bool {
        self.allows_write_world()
            && self.allows_read_component(TypeId::of::<LocalTransform>())
            && self.allows_read_component(TypeId::of::<Parent>())
            && self.allows_read_component(TypeId::of::<Hidden>())
            && self.allows_write_component(TypeId::of::<WorldTransform>())
            && self.allows_write_component(TypeId::of::<EffectiveHidden>())
            && self.allows_write_component(TypeId::of::<PreviousTransform>())
    }

    pub(crate) fn factories(&self) -> impl Iterator<Item = fn(&mut World)> + '_ {
        self.factories.values().copied()
    }

    pub(crate) fn allows_read_component(&self, key: TypeId) -> bool {
        self.exclusive
            || self.component_reads.contains(&key)
            || self.component_writes.contains(&key)
    }

    pub(crate) fn allows_write_component(&self, key: TypeId) -> bool {
        self.exclusive || self.component_writes.contains(&key)
    }

    pub(crate) fn allows_read_resource(&self, key: TypeId) -> bool {
        self.exclusive || self.resource_reads.contains(&key) || self.resource_writes.contains(&key)
    }

    pub(crate) fn allows_write_resource(&self, key: TypeId) -> bool {
        self.exclusive || self.resource_writes.contains(&key)
    }

    pub fn conflicts(&self, other: &Self) -> bool {
        if self.exclusive || other.exclusive {
            return true;
        }
        if self.write_world && other.write_world {
            return true;
        }
        overlaps(&self.component_writes, &other.component_reads)
            || overlaps(&self.component_writes, &other.component_writes)
            || overlaps(&other.component_writes, &self.component_reads)
            || overlaps(&self.resource_writes, &other.resource_reads)
            || overlaps(&self.resource_writes, &other.resource_writes)
            || overlaps(&other.resource_writes, &self.resource_reads)
    }
}

fn overlaps(left: &BTreeSet<TypeId>, right: &BTreeSet<TypeId>) -> bool {
    left.iter().any(|key| right.contains(key))
}

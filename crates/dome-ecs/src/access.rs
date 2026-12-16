use crate::component::Component;
use crate::resource::Resource;
use std::any::TypeId;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    exclusive: bool,
    component_reads: BTreeSet<TypeId>,
    component_writes: BTreeSet<TypeId>,
    resource_reads: BTreeSet<TypeId>,
    resource_writes: BTreeSet<TypeId>,
}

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

    pub fn is_exclusive(&self) -> bool {
        self.exclusive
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

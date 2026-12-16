use crate::access::Access;
use crate::column::{Added, Changed, Column, Mut};
use crate::component::Component;
use crate::entity::Entity;
use crate::query::ChangeCursor;
use crate::resource::Resource;
use crate::world::World;
use std::any::TypeId;

pub struct WorldView {
    world: *mut World,
    access: Access,
}

impl WorldView {
    pub(crate) fn new(world: *mut World, access: Access) -> Self {
        Self { world, access }
    }

    fn world(&self) -> &World {
        unsafe { &*self.world }
    }

    fn require_read_component<T: Component>(&self) {
        assert!(
            self.access.allows_read_component(TypeId::of::<T>()),
            "a parallel system reads the component column {} without declaring it",
            std::any::type_name::<T>(),
        );
    }

    fn require_write_component<T: Component>(&self) {
        assert!(
            self.access.allows_write_component(TypeId::of::<T>()),
            "a parallel system writes the component column {} without declaring it",
            std::any::type_name::<T>(),
        );
    }

    fn require_read_resource<T: Resource>(&self) {
        assert!(
            self.access.allows_read_resource(TypeId::of::<T>()),
            "a parallel system reads the resource {} without declaring it",
            std::any::type_name::<T>(),
        );
    }

    fn require_write_resource<T: Resource>(&self) {
        assert!(
            self.access.allows_write_resource(TypeId::of::<T>()),
            "a parallel system writes the resource {} without declaring it",
            std::any::type_name::<T>(),
        );
    }

    pub fn len(&self) -> usize {
        self.world().len()
    }

    pub fn is_empty(&self) -> bool {
        self.world().is_empty()
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.world().entities()
    }

    pub fn is_alive(&self, entity: Entity) -> bool {
        self.world().is_alive(entity)
    }

    pub fn contains<T: Component>(&self, entity: Entity) -> bool {
        self.require_read_component::<T>();
        self.world().contains::<T>(entity)
    }

    pub fn count<T: Component>(&self) -> usize {
        self.require_read_component::<T>();
        self.world().count::<T>()
    }

    pub fn generation<T: Component>(&self) -> u64 {
        self.require_read_component::<T>();
        self.world().generation::<T>()
    }

    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        self.require_read_component::<T>();
        self.world().get::<T>(entity)
    }

    pub fn column<T: Component>(&self) -> Option<&Column<T>> {
        self.require_read_component::<T>();
        self.world().column::<T>()
    }

    pub fn iter<T: Component>(&self) -> impl Iterator<Item = (Entity, &T)> + '_ {
        self.require_read_component::<T>();
        self.world().iter::<T>()
    }

    pub fn for_each_pair<A: Component, B: Component>(&self, mut each: impl FnMut(Entity, &A, &B)) {
        self.require_read_component::<A>();
        self.require_read_component::<B>();
        let (Some(first), Some(second)) = self.world().columns::<(A, B)>() else {
            return;
        };
        for (entity, first) in first.iter() {
            if let Some(second) = second.get(entity) {
                each(entity, first, second);
            }
        }
    }

    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<Mut<'_, T>> {
        self.require_write_component::<T>();
        let world = self.world();
        let ptr = unsafe { world.shared_column_ptr::<T>() }?;
        let column = unsafe { &mut *ptr };
        column.get_mut(entity)
    }

    pub fn iter_mut<T: Component>(&mut self) -> impl Iterator<Item = (Entity, Mut<'_, T>)> + '_ {
        self.require_write_component::<T>();
        let world = self.world();
        let ptr = unsafe { world.shared_column_ptr::<T>() };
        let column = ptr.map(|ptr| unsafe { &mut *ptr });
        column.into_iter().flat_map(Column::iter_mut)
    }

    pub fn for_each_pair_mut<A: Component, B: Component>(
        &mut self,
        mut each: impl FnMut(Entity, Mut<'_, A>, Mut<'_, B>),
    ) {
        self.require_write_component::<A>();
        self.require_write_component::<B>();
        assert_ne!(
            TypeId::of::<A>(),
            TypeId::of::<B>(),
            "a parallel system borrows one component column twice",
        );
        let world = self.world();
        let first = unsafe { world.shared_column_ptr::<A>() };
        let second = unsafe { world.shared_column_ptr::<B>() };
        let (Some(first), Some(second)) = (first, second) else {
            return;
        };
        let first = unsafe { &mut *first };
        let second = unsafe { &mut *second };
        for (entity, first) in first.iter_mut() {
            let Some(second) = second.get_mut(entity) else {
                continue;
            };
            each(entity, first, second);
        }
    }

    pub fn resource<T: Resource>(&self) -> Option<&T> {
        self.require_read_resource::<T>();
        self.world().resource::<T>()
    }

    pub fn contains_resource<T: Resource>(&self) -> bool {
        self.require_read_resource::<T>();
        self.world().contains_resource::<T>()
    }

    pub fn resource_mut<T: Resource>(&mut self) -> Option<&mut T> {
        self.require_write_resource::<T>();
        let world = self.world();
        let ptr = unsafe { world.shared_resource_ptr::<T>()? };
        Some(unsafe { &mut *ptr })
    }

    pub fn changed<T: Component>(&self, cursor: &mut ChangeCursor) -> Changed<'_, T> {
        self.require_read_component::<T>();
        self.world().changed(cursor)
    }

    pub fn added<T: Component>(&self, cursor: &mut ChangeCursor) -> Added<'_, T> {
        self.require_read_component::<T>();
        self.world().added(cursor)
    }

    pub fn changed_since<T: Component>(&self, since: u64) -> Changed<'_, T> {
        self.require_read_component::<T>();
        self.world().changed_since(since)
    }

    pub fn added_since<T: Component>(&self, since: u64) -> Added<'_, T> {
        self.require_read_component::<T>();
        self.world().added_since(since)
    }
}

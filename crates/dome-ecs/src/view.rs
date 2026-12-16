use crate::access::Access;
use crate::column::{Added, Changed, Column, Mut, Removed};
use crate::command::{CommandBuffer, Commands};
use crate::component::Component;
use crate::entity::Entity;
use crate::query::{ChangeCursor, Marker};
use crate::resource::Resource;
use crate::world::World;
use std::any::TypeId;

pub struct WorldView {
    world: *mut World,
    access: Access,
    commands: *mut CommandBuffer,
}

impl WorldView {
    pub(crate) fn new(world: *mut World, access: Access, commands: *mut CommandBuffer) -> Self {
        Self {
            world,
            access,
            commands,
        }
    }

    pub fn commands(&mut self) -> Commands<'_> {
        Commands::new(unsafe { &mut *self.commands }, self.access.clone())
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

    fn require_write_world(&self) {
        assert!(
            self.access.allows_write_world(),
            "a parallel system writes the world journal or hierarchy without declaring write_world",
        );
    }

    fn require_propagate(&self) {
        assert!(
            self.access.allows_propagate(),
            "a parallel system propagates the hierarchy without declaring the hierarchy writes and write_world",
        );
    }

    fn column_ptr<T: Component>(&self) -> Option<*mut Column<T>> {
        unsafe { World::view_column_ptr::<T>(self.world) }
    }

    fn resource_ptr<T: Resource>(&self) -> Option<*mut T> {
        unsafe { World::view_resource_ptr::<T>(self.world) }
    }

    pub fn len(&self) -> usize {
        unsafe { (*self.world).entities.len() }
    }

    pub fn is_empty(&self) -> bool {
        unsafe { (*self.world).entities.is_empty() }
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        unsafe { (*self.world).entities.iter() }
    }

    pub fn is_alive(&self, entity: Entity) -> bool {
        unsafe { (*self.world).entities.is_alive(entity) }
    }

    pub fn despawn_generation(&self) -> u64 {
        unsafe { (*self.world).despawn_generation() }
    }

    pub fn contains<T: Component>(&self, entity: Entity) -> bool {
        self.require_read_component::<T>();
        let alive = unsafe { (*self.world).entities.is_alive(entity) };
        alive
            && self
                .column_ptr::<T>()
                .is_some_and(|column| unsafe { (*column).contains(entity) })
    }

    pub fn count<T: Component>(&self) -> usize {
        self.require_read_component::<T>();
        self.column_ptr::<T>()
            .map_or(0, |column| unsafe { (*column).len() })
    }

    pub fn generation<T: Component>(&self) -> u64 {
        self.require_read_component::<T>();
        self.column_ptr::<T>()
            .map_or(0, |column| unsafe { (*column).generation() })
    }

    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        self.require_read_component::<T>();
        let column = self.column_ptr::<T>()?;
        unsafe { (*column).get(entity) }
    }

    pub fn column<T: Component>(&self) -> Option<&Column<T>> {
        self.require_read_component::<T>();
        let column = self.column_ptr::<T>()?;
        Some(unsafe { &*column })
    }

    pub fn iter<T: Component>(&self) -> impl Iterator<Item = (Entity, &T)> + '_ {
        self.require_read_component::<T>();
        self.column::<T>().into_iter().flat_map(Column::iter)
    }

    pub fn for_each_pair<A: Component, B: Component>(&self, mut each: impl FnMut(Entity, &A, &B)) {
        self.require_read_component::<A>();
        self.require_read_component::<B>();
        let slots = unsafe { (*self.world).pair_entities::<A, B>() };
        let Some(slots) = slots else {
            return;
        };
        let (Some(first), Some(second)) = (self.column::<A>(), self.column::<B>()) else {
            return;
        };
        for &(a, b) in slots.iter() {
            let (Some(entity), Some(first_value), Some(second_value)) = (
                first.entity_at(a as usize),
                first.value_at(a as usize),
                second.value_at(b as usize),
            ) else {
                continue;
            };
            each(entity, first_value, second_value);
        }
    }

    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<Mut<'_, T>> {
        self.require_write_component::<T>();
        let column = self.column_ptr::<T>()?;
        let column = unsafe { &mut *column };
        column.get_mut(entity)
    }

    pub fn iter_mut<T: Component>(&mut self) -> impl Iterator<Item = (Entity, Mut<'_, T>)> + '_ {
        self.require_write_component::<T>();
        let column = self.column_ptr::<T>().map(|column| unsafe { &mut *column });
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
        let slots = unsafe { (*self.world).pair_entities::<A, B>() };
        let Some(slots) = slots else {
            return;
        };
        let first = self.column_ptr::<A>();
        let second = self.column_ptr::<B>();
        let (Some(first), Some(second)) = (first, second) else {
            return;
        };
        let first = unsafe { &mut *first };
        let second = unsafe { &mut *second };
        for &(a, b) in slots.iter() {
            let Some(entity) = first.entity_at(a as usize) else {
                continue;
            };
            let (Some(first_value), Some(second_value)) =
                (first.get_mut_at(a as usize), second.get_mut_at(b as usize))
            else {
                continue;
            };
            each(entity, first_value, second_value);
        }
    }

    pub fn for_each_mut<T: Component>(
        &mut self,
        mut each: impl FnMut(Entity, &mut T, &mut WorldView),
    ) {
        self.require_write_component::<T>();
        let Some(column) = self.column_ptr::<T>() else {
            return;
        };
        let len = unsafe { (*column).len() };
        let membership = unsafe { (*column).membership() };
        for at in 0..len {
            let Some(column) = self.column_ptr::<T>() else {
                break;
            };
            let column = unsafe { &mut *column };
            assert_eq!(
                column.membership(),
                membership,
                "for_each_mut visits a column whose membership stays fixed",
            );
            let Some(entity) = column.entity_at(at) else {
                break;
            };
            let Some(value) = column.get_mut_at(at) else {
                continue;
            };
            each(entity, value.into_inner(), self);
            let after = self
                .column_ptr::<T>()
                .expect("a visited column stays attached to its world");
            assert_eq!(
                unsafe { (*after).membership() },
                membership,
                "for_each_mut visits a column whose membership stays fixed",
            );
        }
    }

    pub fn insert<T: Component>(&mut self, entity: Entity, value: T) -> Option<T> {
        self.require_write_component::<T>();
        self.require_write_world();
        unsafe { World::view_insert(self.world, entity, value, self.access.is_exclusive()) }
    }

    pub fn remove<T: Component>(&mut self, entity: Entity) -> Option<T> {
        self.require_write_component::<T>();
        self.require_write_world();
        unsafe { World::view_remove::<T>(self.world, entity) }
    }

    pub fn resource<T: Resource>(&self) -> Option<&T> {
        self.require_read_resource::<T>();
        let ptr = self.resource_ptr::<T>()?;
        Some(unsafe { &*ptr })
    }

    pub fn contains_resource<T: Resource>(&self) -> bool {
        self.require_read_resource::<T>();
        unsafe { (*self.world).resources.contains_key(&TypeId::of::<T>()) }
    }

    pub fn resource_mut<T: Resource>(&mut self) -> Option<&mut T> {
        self.require_write_resource::<T>();
        let ptr = self.resource_ptr::<T>()?;
        Some(unsafe { &mut *ptr })
    }

    pub fn with_resource_mut<T: Resource, R>(
        &mut self,
        run: impl FnOnce(&mut T, &mut WorldView) -> R,
    ) -> Option<R> {
        self.require_write_resource::<T>();
        let ptr = self.resource_ptr::<T>()?;
        let mut view = WorldView::new(self.world, self.access.clone(), self.commands);
        Some(run(unsafe { &mut *ptr }, &mut view))
    }

    pub fn changed<T: Component>(&self, cursor: &mut ChangeCursor) -> Changed<'_, T> {
        self.require_read_component::<T>();
        let current = self.generation::<T>();
        let since = cursor.advance((TypeId::of::<T>(), Marker::Changed), current);
        self.column::<T>().map_or_else(
            || Changed::empty(since),
            |column| column.changed_since(since),
        )
    }

    pub fn added<T: Component>(&self, cursor: &mut ChangeCursor) -> Added<'_, T> {
        self.require_read_component::<T>();
        let current = self.generation::<T>();
        let since = cursor.advance((TypeId::of::<T>(), Marker::Added), current);
        self.column::<T>()
            .map_or_else(|| Added::empty(since), |column| column.added_since(since))
    }

    pub fn removed<T: Component>(&self, cursor: &mut ChangeCursor) -> Removed<'_> {
        self.require_read_component::<T>();
        let current = self.generation::<T>();
        let since = cursor.advance((TypeId::of::<T>(), Marker::Removed), current);
        self.column::<T>()
            .map_or_else(Removed::empty, |column| column.removed_since(since))
    }

    pub fn changed_since<T: Component>(&self, since: u64) -> Changed<'_, T> {
        self.require_read_component::<T>();
        self.column::<T>().map_or_else(
            || Changed::empty(since),
            |column| column.changed_since(since),
        )
    }

    pub fn added_since<T: Component>(&self, since: u64) -> Added<'_, T> {
        self.require_read_component::<T>();
        self.column::<T>()
            .map_or_else(|| Added::empty(since), |column| column.added_since(since))
    }

    pub fn removed_since<T: Component>(&self, since: u64) -> Removed<'_> {
        self.require_read_component::<T>();
        self.column::<T>()
            .map_or_else(Removed::empty, |column| column.removed_since(since))
    }

    pub fn children(&self, entity: Entity) -> &[Entity] {
        unsafe { (*self.world).tree.children(entity) }
    }

    pub fn propagate_step(&mut self) {
        self.require_propagate();
        let world = unsafe { &mut *self.world };
        crate::propagate_step(world);
    }

    pub fn propagate_from(&mut self, entity: Entity) {
        self.require_propagate();
        let world = unsafe { &mut *self.world };
        crate::propagate_from(world, entity);
    }
}

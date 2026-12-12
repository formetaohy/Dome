use crate::column::{Column, Mut};
use crate::component::Component;

use crate::entity::{Entity, EntityAllocator};
use crate::hierarchy::{
    Hidden, LocalTransform, Parent, PreviousTransform, Propagation, Tree, WorldTransform,
};
use crate::resource::Resource;
use std::any::{Any, TypeId};
use std::collections::HashMap;

trait ErasedColumn: Send + Sync {
    fn remove_entity(&mut self, entity: Entity);
    fn drain_marks(&mut self, out: &mut Vec<Entity>);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
}

impl<T: Component> ErasedColumn for Column<T> {
    fn remove_entity(&mut self, entity: Entity) {
        self.remove(entity);
    }

    fn drain_marks(&mut self, out: &mut Vec<Entity>) {
        self.drain_marks(out);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[derive(Default)]
pub struct World {
    entities: EntityAllocator,
    columns: Vec<Box<dyn ErasedColumn>>,
    types: Vec<TypeId>,
    index: HashMap<TypeId, usize>,
    resources: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    dead: Vec<Entity>,
    despawn_generation: u64,
    pub(crate) propagation: Propagation,
    pub(crate) tree: Tree,
    journal: Vec<Entity>,
    journal_slots: Vec<Option<(u64, u64)>>,
    journal_epoch: u64,
    written: Vec<Entity>,
    written_transforms: Vec<Entity>,
}

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn(&mut self) -> Entity {
        let entity = self.entities.allocate();
        self.note(entity);
        entity
    }

    pub fn despawn(&mut self, entity: Entity) -> bool {
        if !self.entities.is_alive(entity) {
            return false;
        }
        let mut held = std::mem::take(&mut self.dead);
        held.push(entity);
        let mut at = 0;
        while at < held.len() {
            let children = self.tree.children(held[at]);
            held.extend_from_slice(children);
            at += 1;
        }
        let parent = self.get::<Parent>(entity).map(Parent::entity);
        if let Some(parent) = parent {
            self.tree.detach(entity, parent);
        }
        for dead in &held {
            self.tree.release(*dead);
            for column in &mut self.columns {
                column.remove_entity(*dead);
            }
            self.note(*dead);
            self.entities.release(*dead);
        }
        held.clear();
        self.dead = held;
        self.despawn_generation = self.despawn_generation.wrapping_add(1);
        true
    }

    pub fn despawn_generation(&self) -> u64 {
        self.despawn_generation
    }

    pub fn mutations(&mut self, target: &mut Vec<Entity>) {
        self.flush_marks();
        target.clear();
        std::mem::swap(&mut self.journal, target);
        self.journal_epoch = self.journal_epoch.wrapping_add(1);
    }

    pub(crate) fn flush_marks(&mut self) {
        let mut written = std::mem::take(&mut self.written);
        let mut transformed = std::mem::take(&mut self.written_transforms);
        for (at, column) in self.columns.iter_mut().enumerate() {
            if self.types[at] == TypeId::of::<LocalTransform>() {
                column.drain_marks(&mut transformed);
            } else {
                column.drain_marks(&mut written);
            }
        }
        for entity in written.drain(..) {
            self.note(entity);
        }
        for entity in transformed.drain(..) {
            self.propagation.mark(entity);
            self.note(entity);
        }
        self.written = written;
        self.written_transforms = transformed;
    }

    fn note(&mut self, entity: Entity) {
        let index = entity.index() as usize;
        if self.journal_slots.len() <= index {
            self.journal_slots.resize(index + 1, None);
        }
        let stamp = Some((entity.generation(), self.journal_epoch));
        if self.journal_slots[index] == stamp {
            return;
        }
        self.journal_slots[index] = stamp;
        self.journal.push(entity);
    }

    pub fn is_alive(&self, entity: Entity) -> bool {
        self.entities.is_alive(entity)
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities.iter()
    }

    pub fn insert<T: Component>(&mut self, entity: Entity, value: T) -> Option<T> {
        assert!(
            self.entities.is_alive(entity),
            "a component belongs to a live entity"
        );
        assert!(
            !Self::holds_parent::<T>(),
            "the parent of entity {} belongs to set_parent",
            entity.index(),
        );
        if Self::moves_hierarchy::<T>() || Self::hides_subtree::<T>() {
            self.propagation.mark(entity);
        }
        self.note(entity);
        self.column_or_insert::<T>().insert(entity, value)
    }

    pub fn remove<T: Component>(&mut self, entity: Entity) -> Option<T> {
        assert!(
            !Self::holds_parent::<T>(),
            "the parent of entity {} belongs to clear_parent",
            entity.index(),
        );
        assert!(
            !Self::moves_hierarchy::<T>(),
            "the local transform of entity {} belongs to the hierarchy",
            entity.index(),
        );
        if self.contains::<T>(entity) {
            if Self::hides_subtree::<T>() {
                self.propagation.mark(entity);
            }
            self.note(entity);
        }
        let index = *self.index.get(&TypeId::of::<T>())?;
        self.columns[index]
            .as_any_mut()
            .downcast_mut::<Column<T>>()?
            .remove(entity)
    }

    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        self.column::<T>()?.get(entity)
    }

    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<Mut<'_, T>> {
        assert!(
            !Self::holds_parent::<T>(),
            "the parent of entity {} belongs to the hierarchy index",
            entity.index(),
        );
        let index = *self.index.get(&TypeId::of::<T>())?;
        self.columns[index]
            .as_any_mut()
            .downcast_mut::<Column<T>>()?
            .get_mut(entity)
    }

    pub fn contains<T: Component>(&self, entity: Entity) -> bool {
        self.column::<T>()
            .is_some_and(|column| column.contains(entity))
    }

    pub fn count<T: Component>(&self) -> usize {
        self.column::<T>().map_or(0, Column::len)
    }

    pub fn generation<T: Component>(&self) -> u64 {
        self.column::<T>().map_or(0, Column::generation)
    }

    pub fn column<T: Component>(&self) -> Option<&Column<T>> {
        let index = *self.index.get(&TypeId::of::<T>())?;
        self.columns[index].as_any().downcast_ref()
    }

    pub(crate) fn column_mut<T: Component>(&mut self) -> Option<&mut Column<T>> {
        assert!(
            !Self::holds_parent::<T>(),
            "the parent column belongs to the hierarchy index",
        );
        let index = *self.index.get(&TypeId::of::<T>())?;
        self.columns[index].as_any_mut().downcast_mut::<Column<T>>()
    }

    pub fn detach_column<T: Component>(&mut self) -> Option<Column<T>> {
        assert!(
            !Self::holds_parent::<T>() && !Self::moves_hierarchy::<T>(),
            "a hierarchy column never leaves the world it indexes",
        );
        let key = TypeId::of::<T>();
        let at = self.index.remove(&key)?;
        let column = self.columns.swap_remove(at);
        self.types.swap_remove(at);
        if at < self.columns.len() {
            self.index.insert(self.types[at], at);
        }
        Some(
            *column
                .into_any()
                .downcast::<Column<T>>()
                .expect("a column keeps the component type it was created for"),
        )
    }

    pub fn attach_column<T: Component>(&mut self, column: Column<T>) {
        assert!(
            !Self::holds_parent::<T>() && !Self::moves_hierarchy::<T>(),
            "a hierarchy column never leaves the world it indexes",
        );
        let key = TypeId::of::<T>();
        assert!(
            !self.index.contains_key(&key),
            "a detached column attaches to the world it left once",
        );
        self.index.insert(key, self.columns.len());
        self.types.push(key);
        self.columns.push(Box::new(column));
    }

    pub(crate) fn reposition(&mut self, entity: Entity) {
        self.propagation.mark(entity);
    }

    pub(crate) fn publish_previous(&mut self) {
        let Some(local) = self.index.get(&TypeId::of::<LocalTransform>()).copied() else {
            return;
        };
        let Some(current) = self.index.get(&TypeId::of::<WorldTransform>()).copied() else {
            return;
        };
        let previous = match self.index.get(&TypeId::of::<PreviousTransform>()).copied() {
            Some(index) => index,
            None => {
                let index = self.columns.len();
                self.columns
                    .push(Box::new(Column::<PreviousTransform>::new()));
                self.types.push(TypeId::of::<PreviousTransform>());
                self.index.insert(TypeId::of::<PreviousTransform>(), index);
                index
            }
        };
        let mut order = [local, current, previous];
        order.sort_unstable();
        let [first, second, third] = order;
        let (head, tail) = self.columns.split_at_mut(second);
        let (second_column, rear) = tail.split_at_mut(1);
        let held = [
            &mut head[first],
            &mut second_column[0],
            &mut rear[third - second - 1],
        ];
        let mut locals: Option<&Column<LocalTransform>> = None;
        let mut transforms: Option<&Column<WorldTransform>> = None;
        let mut published: Option<&mut Column<PreviousTransform>> = None;
        for (at, column) in order.into_iter().zip(held) {
            if at == local {
                locals = column.as_any().downcast_ref::<Column<LocalTransform>>();
            } else if at == current {
                transforms = column.as_any().downcast_ref::<Column<WorldTransform>>();
            } else {
                published = column
                    .as_any_mut()
                    .downcast_mut::<Column<PreviousTransform>>();
            }
        }
        let (Some(locals), Some(transforms), Some(published)) = (locals, transforms, published)
        else {
            return;
        };
        for (entity, _) in locals.iter() {
            if let Some(held) = transforms.get(entity)
                && published.get(entity) != Some(&PreviousTransform(held.0))
            {
                published.insert(entity, PreviousTransform(held.0));
            }
        }
    }

    pub(crate) fn store<T: Component>(&mut self, entity: Entity, value: T) -> Option<T> {
        if Self::hides_subtree::<T>() {
            self.propagation.mark(entity);
        }
        self.note(entity);
        self.column_or_insert::<T>().insert(entity, value)
    }

    pub(crate) fn drop_component<T: Component>(&mut self, entity: Entity) -> Option<T> {
        if self.contains::<T>(entity) {
            if Self::hides_subtree::<T>() {
                self.propagation.mark(entity);
            }
            self.note(entity);
        }
        let index = *self.index.get(&TypeId::of::<T>())?;
        self.columns[index]
            .as_any_mut()
            .downcast_mut::<Column<T>>()?
            .remove(entity)
    }

    fn moves_hierarchy<T: Component>() -> bool {
        TypeId::of::<T>() == TypeId::of::<LocalTransform>()
    }

    fn hides_subtree<T: Component>() -> bool {
        TypeId::of::<T>() == TypeId::of::<Hidden>()
    }

    fn holds_parent<T: Component>() -> bool {
        TypeId::of::<T>() == TypeId::of::<Parent>()
    }

    pub fn iter<T: Component>(&self) -> impl Iterator<Item = (Entity, &T)> + '_ {
        self.column::<T>().into_iter().flat_map(Column::iter)
    }

    pub fn insert_resource<T: Resource>(&mut self, resource: T) -> Option<T> {
        self.resources
            .insert(TypeId::of::<T>(), Box::new(resource))
            .map(|held| {
                *held
                    .downcast::<T>()
                    .expect("a resource keeps the type it was inserted with")
            })
    }

    pub fn remove_resource<T: Resource>(&mut self) -> Option<T> {
        self.resources.remove(&TypeId::of::<T>()).map(|held| {
            *held
                .downcast::<T>()
                .expect("a resource keeps the type it was inserted with")
        })
    }

    pub fn resource<T: Resource>(&self) -> Option<&T> {
        self.resources.get(&TypeId::of::<T>()).map(|held| {
            held.downcast_ref::<T>()
                .expect("a resource keeps the type it was inserted with")
        })
    }

    pub fn resource_mut<T: Resource>(&mut self) -> Option<&mut T> {
        self.resources.get_mut(&TypeId::of::<T>()).map(|held| {
            held.downcast_mut::<T>()
                .expect("a resource keeps the type it was inserted with")
        })
    }

    pub fn contains_resource<T: Resource>(&self) -> bool {
        self.resources.contains_key(&TypeId::of::<T>())
    }

    pub fn iter_mut<T: Component>(&mut self) -> impl Iterator<Item = (Entity, Mut<'_, T>)> + '_ {
        self.column_mut::<T>()
            .into_iter()
            .flat_map(Column::iter_mut)
    }

    pub fn for_each_pair<A: Component, B: Component>(&self, mut each: impl FnMut(Entity, &A, &B)) {
        let Some(first) = self.column::<A>() else {
            return;
        };
        let Some(second) = self.column::<B>() else {
            return;
        };
        for (entity, first) in first.iter() {
            if let Some(second) = second.get(entity) {
                each(entity, first, second);
            }
        }
    }

    pub fn for_each_pair_mut<A: Component, B: Component>(
        &mut self,
        mut each: impl FnMut(Entity, Mut<'_, A>, Mut<'_, B>),
    ) {
        assert!(
            !Self::holds_parent::<A>() && !Self::holds_parent::<B>(),
            "a mutable pair holds no parent column",
        );
        let Some((first, second)) = self.columns_mut::<A, B>() else {
            return;
        };
        for (entity, first) in first.iter_mut() {
            let Some(second) = second.get_mut(entity) else {
                continue;
            };
            each(entity, first, second);
        }
    }

    fn column_or_insert<T: Component>(&mut self) -> &mut Column<T> {
        let key = TypeId::of::<T>();
        let index = if let Some(index) = self.index.get(&key).copied() {
            index
        } else {
            let index = self.columns.len();
            self.columns.push(Box::new(Column::<T>::new()));
            self.types.push(key);
            self.index.insert(key, index);
            index
        };
        self.columns[index]
            .as_any_mut()
            .downcast_mut()
            .expect("a column keeps the component type it was created for")
    }

    fn columns_mut<A: Component, B: Component>(
        &mut self,
    ) -> Option<(&mut Column<A>, &mut Column<B>)> {
        let left = *self.index.get(&TypeId::of::<A>())?;
        let right = *self.index.get(&TypeId::of::<B>())?;
        assert!(
            left != right,
            "a system mutably borrows one component column twice"
        );
        let (low, high) = if left < right {
            (left, right)
        } else {
            (right, left)
        };
        let (head, tail) = self.columns.split_at_mut(high);
        let (low_column, high_column) = (&mut head[low], &mut tail[0]);
        let (first, second) = if left < right {
            (
                low_column.as_any_mut().downcast_mut::<Column<A>>()?,
                high_column.as_any_mut().downcast_mut::<Column<B>>()?,
            )
        } else {
            (
                high_column.as_any_mut().downcast_mut::<Column<A>>()?,
                low_column.as_any_mut().downcast_mut::<Column<B>>()?,
            )
        };
        Some((first, second))
    }
}

impl std::fmt::Debug for World {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("World")
            .field("entities", &self.entities.len())
            .field("columns", &self.columns.len())
            .field("resources", &self.resources.len())
            .finish()
    }
}

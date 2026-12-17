use crate::access::Access;
use crate::column::{Column, Mut};
use crate::command::CommandBuffer;
use crate::component::Component;
use crate::dynamic::{Dynamic, Layout};
use crate::view::WorldView;

use crate::entity::{Entity, EntityAllocator};
use crate::hierarchy::{
    EffectiveHidden, Hidden, LocalTransform, Parent, PreviousTransform, Propagation, Tree,
    WorldTransform,
};
use crate::resource::Resource;
use crate::state::StateHasher;
use std::any::{Any, TypeId};
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(crate) trait ErasedColumn: Send + Sync {
    fn remove_entity(&mut self, entity: Entity);
    fn drain_marks(&mut self, out: &mut Vec<Entity>);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
    fn len(&self) -> usize;
    fn name(&self) -> &'static str;
    fn feed_state(&self, state: &mut StateHasher);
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

    fn len(&self) -> usize {
        Column::len(self)
    }

    fn name(&self) -> &'static str {
        std::any::type_name::<T>()
    }

    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.len() as u64);
        let mut entries = self.iter().collect::<Vec<_>>();
        entries.sort_unstable_by_key(|(entity, _)| *entity);
        for (entity, value) in entries {
            state.feed_entity(entity);
            value.feed_state(state);
        }
        let marked = self.marked_entities();
        state.feed_u64(marked.len() as u64);
        for entity in marked {
            state.feed_entity(entity);
        }
    }
}

pub(crate) struct Resident {
    name: &'static str,
    pub(crate) value: Box<dyn Any + Send + Sync>,
    feed: fn(&dyn Any, &mut StateHasher),
}

pub(crate) struct ColumnCell(pub(crate) UnsafeCell<Box<dyn ErasedColumn>>);
unsafe impl Send for ColumnCell {}
unsafe impl Sync for ColumnCell {}

pub(crate) struct ResidentCell(pub(crate) UnsafeCell<Resident>);
unsafe impl Send for ResidentCell {}
unsafe impl Sync for ResidentCell {}

fn feed_resource<T: Resource>(value: &dyn Any, state: &mut StateHasher) {
    value
        .downcast_ref::<T>()
        .expect("a resource keeps the type it was inserted with")
        .feed_state(state);
}

struct PairEntry {
    first: u64,
    second: u64,
    slots: Arc<Vec<(u32, u32)>>,
}

#[derive(Default)]
pub(crate) struct QueryCache {
    pairs: Mutex<HashMap<(TypeId, TypeId), PairEntry>>,
}

impl QueryCache {
    fn clear(&self) {
        self.pairs.lock().unwrap().clear();
    }

    pub(crate) fn pair<A: Component, B: Component>(
        &self,
        first: &Column<A>,
        second: &Column<B>,
    ) -> Arc<Vec<(u32, u32)>> {
        let key = (TypeId::of::<A>(), TypeId::of::<B>());
        let versions = (first.membership(), second.membership());
        let mut pairs = self.pairs.lock().unwrap();
        if let Some(entry) = pairs.get(&key)
            && entry.first == versions.0
            && entry.second == versions.1
        {
            return Arc::clone(&entry.slots);
        }
        let slots = Arc::new(
            first
                .iter()
                .enumerate()
                .filter_map(|(dense, (entity, _))| {
                    second
                        .dense_index(entity)
                        .map(|other| (dense as u32, other as u32))
                })
                .collect::<Vec<_>>(),
        );
        pairs.insert(
            key,
            PairEntry {
                first: versions.0,
                second: versions.1,
                slots: Arc::clone(&slots),
            },
        );
        slots
    }
}

#[derive(Default)]
pub struct World {
    pub(crate) entities: EntityAllocator,
    pub(crate) columns: Vec<ColumnCell>,
    pub(crate) types: Vec<TypeId>,
    pub(crate) index: HashMap<TypeId, usize>,
    pub(crate) resources: HashMap<TypeId, ResidentCell>,
    dynamic: Dynamic,
    pub(crate) queries: QueryCache,
    dead: Vec<Entity>,
    despawn_generation: u64,
    pub(crate) propagation: Propagation,
    pub(crate) tree: Tree,
    journal: Vec<Entity>,
    journal_slots: Vec<Option<(u64, u64)>>,
    journal_epoch: u64,
    journal_readers: Vec<usize>,
    reset_hooks: Vec<fn(&mut World)>,
    written: Vec<Entity>,
}

pub trait Columns<'a> {
    type Output;

    fn resolve(world: &'a World) -> Self::Output;
}

pub trait ColumnsMut<'a> {
    type Output;

    fn resolve(world: &'a mut World) -> Self::Output;
}

impl<'a, A: Component, B: Component> Columns<'a> for (A, B) {
    type Output = (Option<&'a Column<A>>, Option<&'a Column<B>>);

    fn resolve(world: &'a World) -> Self::Output {
        (world.column::<A>(), world.column::<B>())
    }
}

impl<'a, A: Component, B: Component, C: Component> Columns<'a> for (A, B, C) {
    type Output = (
        Option<&'a Column<A>>,
        Option<&'a Column<B>>,
        Option<&'a Column<C>>,
    );

    fn resolve(world: &'a World) -> Self::Output {
        (
            world.column::<A>(),
            world.column::<B>(),
            world.column::<C>(),
        )
    }
}

impl<'a, A: Component, B: Component, C: Component, D: Component> Columns<'a> for (A, B, C, D) {
    type Output = (
        Option<&'a Column<A>>,
        Option<&'a Column<B>>,
        Option<&'a Column<C>>,
        Option<&'a Column<D>>,
    );

    fn resolve(world: &'a World) -> Self::Output {
        (
            world.column::<A>(),
            world.column::<B>(),
            world.column::<C>(),
            world.column::<D>(),
        )
    }
}

impl<'a, A: Component, B: Component, C: Component, D: Component, E: Component> Columns<'a>
    for (A, B, C, D, E)
{
    type Output = (
        Option<&'a Column<A>>,
        Option<&'a Column<B>>,
        Option<&'a Column<C>>,
        Option<&'a Column<D>>,
        Option<&'a Column<E>>,
    );

    fn resolve(world: &'a World) -> Self::Output {
        (
            world.column::<A>(),
            world.column::<B>(),
            world.column::<C>(),
            world.column::<D>(),
            world.column::<E>(),
        )
    }
}

fn resolve_columns_mut<'a, const N: usize>(
    world: &'a mut World,
    wanted: [TypeId; N],
) -> [Option<&'a mut (dyn ErasedColumn + 'a)>; N] {
    for at in 0..N {
        assert!(
            !wanted[..at].contains(&wanted[at]),
            "a system mutably borrows one component column twice"
        );
    }
    let mut resolved: [Option<&'a mut (dyn ErasedColumn + 'a)>; N] = std::array::from_fn(|_| None);
    let World { columns, index, .. } = world;
    let base = columns.as_mut_ptr();
    for col_at in 0..columns.len() {
        for at in 0..N {
            if index.get(&wanted[at]) == Some(&col_at) {
                let column = unsafe { &mut *base.add(col_at) };
                let erased: &'a mut dyn ErasedColumn = &mut **column.0.get_mut();
                resolved[at] = Some(erased);
            }
        }
    }
    resolved
}

impl<'a, A: Component, B: Component> ColumnsMut<'a> for (A, B) {
    type Output = (Option<&'a mut Column<A>>, Option<&'a mut Column<B>>);

    fn resolve(world: &'a mut World) -> Self::Output {
        let [first, second] = resolve_columns_mut(world, [TypeId::of::<A>(), TypeId::of::<B>()]);
        (
            first.and_then(|column| column.as_any_mut().downcast_mut::<Column<A>>()),
            second.and_then(|column| column.as_any_mut().downcast_mut::<Column<B>>()),
        )
    }
}

impl<'a, A: Component, B: Component, C: Component> ColumnsMut<'a> for (A, B, C) {
    type Output = (
        Option<&'a mut Column<A>>,
        Option<&'a mut Column<B>>,
        Option<&'a mut Column<C>>,
    );

    fn resolve(world: &'a mut World) -> Self::Output {
        let [first, second, third] = resolve_columns_mut(
            world,
            [TypeId::of::<A>(), TypeId::of::<B>(), TypeId::of::<C>()],
        );
        (
            first.and_then(|column| column.as_any_mut().downcast_mut::<Column<A>>()),
            second.and_then(|column| column.as_any_mut().downcast_mut::<Column<B>>()),
            third.and_then(|column| column.as_any_mut().downcast_mut::<Column<C>>()),
        )
    }
}

impl World {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_view<R>(&mut self, access: Access, run: impl FnOnce(&mut WorldView) -> R) -> R {
        self.with_view_applied(access, run).0
    }

    pub fn with_view_applied<R>(
        &mut self,
        access: Access,
        run: impl FnOnce(&mut WorldView) -> R,
    ) -> (R, crate::command::Applied) {
        let mut commands = crate::command::CommandBuffer::new();
        let result = {
            let mut view = WorldView::new(
                self as *mut World,
                access,
                &mut commands as *mut CommandBuffer,
            );
            run(&mut view)
        };
        let applied = commands.apply(self);
        (result, applied)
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
                column.0.get_mut().remove_entity(*dead);
            }
            self.dynamic.remove_entity(*dead);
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

    pub fn journal_reader(&mut self) -> usize {
        self.flush_marks();
        self.journal_readers.push(self.journal.len());
        self.journal_readers.len() - 1
    }

    pub fn mutations_since(&mut self, reader: usize, target: &mut Vec<Entity>) {
        self.flush_marks();
        let at = *self.journal_readers.get(reader).unwrap_or_else(|| {
            panic!("journal reader {reader} belongs to no reader this world opened")
        });
        target.clear();
        target.extend_from_slice(&self.journal[at..]);
        self.journal_readers[reader] = self.journal.len();
        if self
            .journal_readers
            .iter()
            .all(|held| *held == self.journal.len())
        {
            self.journal.clear();
            self.journal_readers.fill(0);
            self.journal_epoch = self.journal_epoch.wrapping_add(1);
        }
    }

    pub(crate) fn flush_marks(&mut self) {
        let mut written = std::mem::take(&mut self.written);
        for column in &mut self.columns {
            column.0.get_mut().drain_marks(&mut written);
        }
        for entity in written.drain(..) {
            self.note(entity);
        }
        self.written = written;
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
        if Self::records_change::<T>() {
            self.propagation.note_changed(entity);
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
            if Self::records_change::<T>() {
                self.propagation.note_changed(entity);
            }
            self.note(entity);
        }
        let index = *self.index.get(&TypeId::of::<T>())?;
        self.columns[index]
            .0
            .get_mut()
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
            .0
            .get_mut()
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
        let cell = self.columns.get(index)?;
        let erased: &dyn ErasedColumn = unsafe { &**cell.0.get() };
        erased.as_any().downcast_ref()
    }

    pub fn columns<'a, T: Columns<'a>>(&'a self) -> T::Output {
        T::resolve(self)
    }

    pub fn columns_mut<'a, T: ColumnsMut<'a>>(&'a mut self) -> T::Output {
        T::resolve(self)
    }

    pub(crate) fn column_mut<T: Component>(&mut self) -> Option<&mut Column<T>> {
        assert!(
            !Self::holds_parent::<T>(),
            "the parent column belongs to the hierarchy index",
        );
        let index = *self.index.get(&TypeId::of::<T>())?;
        self.columns[index]
            .0
            .get_mut()
            .as_any_mut()
            .downcast_mut::<Column<T>>()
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
        self.queries.clear();
        Some(
            *column
                .0
                .into_inner()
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
        self.columns
            .push(ColumnCell(UnsafeCell::new(Box::new(column))));
        self.queries.clear();
    }

    pub(crate) fn reposition(&mut self, entity: Entity) {
        self.propagation.mark(entity);
    }

    pub(crate) fn ensure_column<T: Component>(&mut self) {
        let _ = self.column_or_insert::<T>();
    }

    pub(crate) unsafe fn view_column_ptr<T: Component>(
        world: *mut World,
    ) -> Option<*mut Column<T>> {
        let index = unsafe { (*world).index.get(&TypeId::of::<T>()).copied()? };
        let columns = unsafe { &(*world).columns };
        let cell = columns.get(index)?;
        let boxed: &mut Box<dyn ErasedColumn> = unsafe { &mut *cell.0.get() };
        boxed
            .as_any_mut()
            .downcast_mut::<Column<T>>()
            .map(|column| column as *mut Column<T>)
    }

    pub(crate) unsafe fn view_resource_ptr<T: Resource>(world: *mut World) -> Option<*mut T> {
        let resources = unsafe { &(*world).resources };
        let held = resources.get(&TypeId::of::<T>())?;
        let resident: &mut Resident = unsafe { &mut *held.0.get() };
        resident
            .value
            .downcast_mut::<T>()
            .map(|value| value as *mut T)
    }

    pub(crate) unsafe fn view_insert<T: Component>(
        world: *mut World,
        entity: Entity,
        value: T,
        create: bool,
    ) -> Option<T> {
        assert!(
            unsafe { (*world).entities.is_alive(entity) },
            "a component belongs to a live entity"
        );
        assert!(
            !World::holds_parent::<T>(),
            "the parent of entity {} belongs to set_parent",
            entity.index(),
        );
        if World::moves_hierarchy::<T>() || World::hides_subtree::<T>() {
            unsafe { (*world).propagation.mark(entity) };
        }
        if World::records_change::<T>() {
            unsafe { (*world).propagation.note_changed(entity) };
        }
        unsafe { (*world).note(entity) };
        let column = match unsafe { World::view_column_ptr::<T>(world) } {
            Some(column) => column,
            None if create => {
                unsafe { (*world).column_or_insert::<T>() };
                unsafe { World::view_column_ptr::<T>(world) }
                    .expect("a created column keeps its component type")
            }
            None => panic!(
                "a shared system inserts the component column {} its batch did not prepare",
                std::any::type_name::<T>(),
            ),
        };
        unsafe { (*column).insert(entity, value) }
    }

    pub(crate) unsafe fn view_remove<T: Component>(world: *mut World, entity: Entity) -> Option<T> {
        assert!(
            !World::holds_parent::<T>(),
            "the parent of entity {} belongs to clear_parent",
            entity.index(),
        );
        assert!(
            !World::moves_hierarchy::<T>(),
            "the local transform of entity {} belongs to the hierarchy",
            entity.index(),
        );
        let contains = unsafe { World::view_column_ptr::<T>(world) }
            .is_some_and(|column| unsafe { (*column).contains(entity) });
        if contains {
            if World::hides_subtree::<T>() {
                unsafe { (*world).propagation.mark(entity) };
            }
            if World::records_change::<T>() {
                unsafe { (*world).propagation.note_changed(entity) };
            }
            unsafe { (*world).note(entity) };
        }
        let column = unsafe { World::view_column_ptr::<T>(world) }?;
        unsafe { (*column).remove(entity) }
    }

    pub(crate) fn publish_previous(&mut self, changed: &[Entity]) {
        if changed.is_empty() {
            return;
        }
        self.column_or_insert::<PreviousTransform>();
        let (Some(transforms), Some(published)) =
            self.columns_mut::<(WorldTransform, PreviousTransform)>()
        else {
            return;
        };
        for &entity in changed {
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
            .0
            .get_mut()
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

    fn records_change<T: Component>() -> bool {
        TypeId::of::<T>() == TypeId::of::<WorldTransform>()
            || TypeId::of::<T>() == TypeId::of::<EffectiveHidden>()
    }

    fn holds_parent<T: Component>() -> bool {
        TypeId::of::<T>() == TypeId::of::<Parent>()
    }

    pub fn iter<T: Component>(&self) -> impl Iterator<Item = (Entity, &T)> + '_ {
        self.column::<T>().into_iter().flat_map(Column::iter)
    }

    pub fn insert_resource<T: Resource>(&mut self, resource: T) -> Option<T> {
        let key = TypeId::of::<T>();
        let resident = Resident {
            name: std::any::type_name::<T>(),
            value: Box::new(resource),
            feed: feed_resource::<T>,
        };
        match self.resources.get_mut(&key) {
            Some(cell) => {
                let held = std::mem::replace(cell.0.get_mut(), resident);
                Some(
                    *held
                        .value
                        .downcast::<T>()
                        .expect("a resource keeps the type it was inserted with"),
                )
            }
            None => {
                self.resources
                    .insert(key, ResidentCell(UnsafeCell::new(resident)));
                None
            }
        }
    }

    pub fn remove_resource<T: Resource>(&mut self) -> Option<T> {
        self.resources.remove(&TypeId::of::<T>()).map(|held| {
            *held
                .0
                .into_inner()
                .value
                .downcast::<T>()
                .expect("a resource keeps the type it was inserted with")
        })
    }

    pub fn resource<T: Resource>(&self) -> Option<&T> {
        self.resources.get(&TypeId::of::<T>()).map(|held| {
            let resident: &Resident = unsafe { &*held.0.get() };
            resident
                .value
                .downcast_ref::<T>()
                .expect("a resource keeps the type it was inserted with")
        })
    }

    pub fn resource_mut<T: Resource>(&mut self) -> Option<&mut T> {
        self.resources.get_mut(&TypeId::of::<T>()).map(|held| {
            held.0
                .get_mut()
                .value
                .downcast_mut::<T>()
                .expect("a resource keeps the type it was inserted with")
        })
    }

    pub fn feed_state(&self, state: &mut StateHasher) {
        self.entities.feed_state(state);
        state.feed_u64(self.despawn_generation());
        self.tree.feed_state(state);
        self.propagation.feed_state(self, state);
        let mut columns = self
            .columns
            .iter()
            .enumerate()
            .map(|(at, column)| {
                let erased: &dyn ErasedColumn = unsafe { &**column.0.get() };
                (erased, at)
            })
            .filter(|(column, _)| column.len() > 0)
            .map(|(column, at)| (column.name(), at))
            .collect::<Vec<_>>();
        columns.sort_by_key(|(name, _)| *name);
        for (name, at) in columns {
            state.feed_text(name);
            let erased: &dyn ErasedColumn = unsafe { &**self.columns[at].0.get() };
            erased.feed_state(state);
        }
        self.dynamic.feed_state(state);
        state.feed_u64(self.journal.len() as u64);
        for entity in &self.journal {
            state.feed_entity(*entity);
        }
        state.feed_u64(self.journal_readers.len() as u64);
        for &at in &self.journal_readers {
            state.feed_u64(at as u64);
        }
        let mut resources = self
            .resources
            .values()
            .map(|held| {
                let resident: &Resident = unsafe { &*held.0.get() };
                (resident.name, resident)
            })
            .collect::<Vec<_>>();
        resources.sort_by_key(|(name, _)| *name);
        for (name, held) in resources {
            state.feed_text(name);
            (held.feed)(held.value.as_ref(), state);
        }
    }

    pub fn add_reset_hook(&mut self, hook: fn(&mut World)) {
        if !self.reset_hooks.contains(&hook) {
            self.reset_hooks.push(hook);
        }
    }

    pub fn run_reset_hooks(&mut self) {
        let hooks = self.reset_hooks.clone();
        for hook in hooks {
            hook(self);
        }
    }

    pub fn reset_dynamic(&mut self, layout: &[Layout]) -> Dynamic {
        self.dynamic.reset(layout)
    }

    pub fn restore_dynamic(&mut self, held: Dynamic, layout: &[Layout]) {
        self.dynamic.restore(held, layout);
    }

    pub fn replace_dynamic(&mut self, next: Dynamic) -> Dynamic {
        std::mem::replace(&mut self.dynamic, next)
    }

    pub fn dynamic(&self) -> &Dynamic {
        &self.dynamic
    }

    pub fn dynamic_mut(&mut self) -> &mut Dynamic {
        &mut self.dynamic
    }

    pub fn contains_resource<T: Resource>(&self) -> bool {
        self.resources.contains_key(&TypeId::of::<T>())
    }

    pub fn iter_mut<T: Component>(&mut self) -> impl Iterator<Item = (Entity, Mut<'_, T>)> + '_ {
        self.column_mut::<T>()
            .into_iter()
            .flat_map(Column::iter_mut)
    }

    pub(crate) fn pair_entities<A: Component, B: Component>(&self) -> Option<Arc<Vec<(u32, u32)>>> {
        let (Some(first), Some(second)) = self.columns::<(A, B)>() else {
            return None;
        };
        Some(self.queries.pair::<A, B>(first, second))
    }

    pub fn for_each_pair<A: Component, B: Component>(&self, mut each: impl FnMut(Entity, &A, &B)) {
        let Some(slots) = self.pair_entities::<A, B>() else {
            return;
        };
        let (Some(first), Some(second)) = self.columns::<(A, B)>() else {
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

    pub fn for_each_pair_mut<A: Component, B: Component>(
        &mut self,
        mut each: impl FnMut(Entity, Mut<'_, A>, Mut<'_, B>),
    ) {
        assert!(
            !Self::holds_parent::<A>() && !Self::holds_parent::<B>(),
            "a mutable pair holds no parent column",
        );
        assert_ne!(
            TypeId::of::<A>(),
            TypeId::of::<B>(),
            "a mutable pair borrows one component column twice",
        );
        let Some(slots) = self.pair_entities::<A, B>() else {
            return;
        };
        let (Some(first), Some(second)) = self.columns_mut::<(A, B)>() else {
            return;
        };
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

    fn column_or_insert<T: Component>(&mut self) -> &mut Column<T> {
        let key = TypeId::of::<T>();
        let index = if let Some(index) = self.index.get(&key).copied() {
            index
        } else {
            let index = self.columns.len();
            self.columns
                .push(ColumnCell(UnsafeCell::new(Box::new(Column::<T>::new()))));
            self.types.push(key);
            self.index.insert(key, index);
            index
        };
        self.columns[index]
            .0
            .get_mut()
            .as_any_mut()
            .downcast_mut()
            .expect("a column keeps the component type it was created for")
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hierarchy::{LocalTransform, WorldTransform, set_parent};
    use crate::state::State;
    use dome_math::{Mat4, Transform, Vec3};

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn allocator_free_order_reaches_the_digest() {
        let mut first = World::new();
        let a = first.spawn();
        let b = first.spawn();
        let c = first.spawn();
        first.despawn(a);
        first.despawn(b);
        let mut second = World::new();
        let a = second.spawn();
        let b = second.spawn();
        let c2 = second.spawn();
        second.despawn(b);
        second.despawn(a);
        assert_eq!(first.entities().collect::<Vec<_>>(), [c]);
        assert_eq!(second.entities().collect::<Vec<_>>(), [c2]);
        assert_ne!(digest(&first), digest(&second));
    }

    #[test]
    fn destruction_generation_reaches_the_digest() {
        let world = World::new();
        let before = digest(&world);
        let mut changed = World::new();
        changed.despawn_generation = 1;
        assert_ne!(before, digest(&changed));
    }

    #[test]
    fn hierarchy_child_order_reaches_the_digest() {
        let mut first = World::new();
        let root = first.spawn();
        let one = first.spawn();
        let two = first.spawn();
        for entity in [root, one, two] {
            first.insert(entity, LocalTransform(Transform::IDENTITY));
        }
        set_parent(&mut first, one, root);
        set_parent(&mut first, two, root);
        let mut second = World::new();
        let root = second.spawn();
        let one = second.spawn();
        let two = second.spawn();
        for entity in [root, one, two] {
            second.insert(entity, LocalTransform(Transform::IDENTITY));
        }
        set_parent(&mut second, two, root);
        set_parent(&mut second, one, root);
        assert_ne!(digest(&first), digest(&second));
    }

    #[test]
    fn hierarchy_children_order_matches_tree_queries() {
        let mut first = World::new();
        let root = first.spawn();
        let one = first.spawn();
        let two = first.spawn();
        for entity in [root, one, two] {
            first.insert(entity, LocalTransform(Transform::IDENTITY));
        }
        set_parent(&mut first, one, root);
        set_parent(&mut first, two, root);
        let mut second = World::new();
        let root = second.spawn();
        let one = second.spawn();
        let two = second.spawn();
        for entity in [root, one, two] {
            second.insert(entity, LocalTransform(Transform::IDENTITY));
        }
        set_parent(&mut second, two, root);
        set_parent(&mut second, one, root);
        assert_ne!(
            crate::children(&first, root),
            crate::children(&second, root)
        );
    }

    #[test]
    fn journal_readers_reach_the_digest() {
        let mut bare = World::new();
        bare.spawn();
        let mut observed = World::new();
        observed.spawn();
        let reader = observed.journal_reader();
        assert_ne!(digest(&bare), digest(&observed));
        observed.spawn();
        let before = digest(&observed);
        let mut seen = Vec::new();
        observed.mutations_since(reader, &mut seen);
        assert_eq!(seen.len(), 1);
        assert_ne!(digest(&observed), before);
    }

    #[test]
    fn pending_column_writes_reach_the_digest() {
        let mut first = World::new();
        let entity = first.spawn();
        first.insert(entity, LocalTransform(Transform::IDENTITY));
        let mut second = World::new();
        let entity = second.spawn();
        second.insert(entity, LocalTransform(Transform::IDENTITY));
        assert_eq!(digest(&first), digest(&second));
        let _ = first
            .get_mut::<LocalTransform>(entity)
            .unwrap()
            .into_inner();
        assert_ne!(digest(&first), digest(&second));
    }

    #[test]
    fn journal_readers_consume_independently() {
        let mut world = World::new();
        let first = world.journal_reader();
        let second = world.journal_reader();
        let a = world.spawn();
        let b = world.spawn();
        let mut seen = Vec::new();
        world.mutations_since(first, &mut seen);
        assert_eq!(seen, vec![a, b]);
        world.mutations_since(first, &mut seen);
        assert!(seen.is_empty());
        world.mutations_since(second, &mut seen);
        assert_eq!(seen, vec![a, b]);
        let c = world.spawn();
        world.mutations_since(second, &mut seen);
        assert_eq!(seen, vec![c]);
        world.mutations_since(first, &mut seen);
        assert_eq!(seen, vec![c]);
        world.mutations_since(first, &mut seen);
        assert!(seen.is_empty());
    }

    #[test]
    fn a_late_reader_starts_at_the_present() {
        let mut world = World::new();
        let a = world.spawn();
        let reader = world.journal_reader();
        let mut seen = Vec::new();
        world.mutations_since(reader, &mut seen);
        assert!(seen.is_empty());
        let b = world.spawn();
        world.mutations_since(reader, &mut seen);
        assert_eq!(seen, vec![b]);
        assert_ne!(a, b);
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct PairTag(u32);

    impl State for PairTag {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct PairOther(u32);

    impl State for PairOther {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    #[test]
    fn pair_queries_cache_their_intersection_until_membership_changes() {
        let mut world = World::new();
        let mut entities = Vec::new();
        for at in 0..64u32 {
            let entity = world.spawn();
            world.insert(entity, PairTag(at));
            if at % 2 == 0 {
                world.insert(entity, PairOther(at));
            }
            entities.push(entity);
        }
        let mut seen = Vec::new();
        world.for_each_pair::<PairTag, PairOther>(|entity, tag, other| {
            assert_eq!(tag.0, other.0);
            seen.push(entity);
        });
        assert_eq!(seen.len(), 32);
        let key = (TypeId::of::<PairTag>(), TypeId::of::<PairOther>());
        let cached = {
            let pairs = world.queries.pairs.lock().unwrap();
            Arc::as_ptr(&pairs[&key].slots)
        };
        *world.get_mut::<PairTag>(entities[0]).unwrap().into_inner() = PairTag(99);
        seen.clear();
        world.for_each_pair::<PairTag, PairOther>(|entity, tag, _| {
            if entity == entities[0] {
                assert_eq!(tag.0, 99);
            }
            seen.push(entity);
        });
        assert_eq!(seen.len(), 32);
        let reused = {
            let pairs = world.queries.pairs.lock().unwrap();
            Arc::as_ptr(&pairs[&key].slots)
        };
        assert_eq!(cached, reused, "value edits keep the cached intersection");
        world.remove::<PairOther>(entities[2]);
        seen.clear();
        world.for_each_pair::<PairTag, PairOther>(|entity, _, _| seen.push(entity));
        assert_eq!(seen.len(), 31);
        assert!(!seen.contains(&entities[2]));
        let rebuilt = {
            let pairs = world.queries.pairs.lock().unwrap();
            Arc::as_ptr(&pairs[&key].slots)
        };
        assert_ne!(cached, rebuilt, "membership edits rebuild the cache");
        world.for_each_pair_mut::<PairTag, PairOther>(|_, mut tag, mut other| {
            tag.0 += 1;
            other.0 += 2;
        });
        assert_eq!(world.get::<PairTag>(entities[0]).unwrap().0, 100);
        assert_eq!(world.get::<PairOther>(entities[0]).unwrap().0, 2);
        assert_eq!(world.get::<PairTag>(entities[2]).unwrap().0, 2);
        assert!(world.get::<PairOther>(entities[2]).is_none());
        let after_edit = {
            let pairs = world.queries.pairs.lock().unwrap();
            Arc::as_ptr(&pairs[&key].slots)
        };
        assert_eq!(rebuilt, after_edit);
    }

    #[test]
    fn columns_resolve_in_one_entry() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(
            entity,
            LocalTransform(Transform::from_translation(Vec3::new(1.0, 0.0, 0.0))),
        );
        world.insert(entity, WorldTransform(Mat4::IDENTITY));
        let (locals, worlds, missing) = world.columns::<(LocalTransform, WorldTransform, Hidden)>();
        assert_eq!(
            locals
                .and_then(|column| column.get(entity))
                .map(|held| held.0.translation.x),
            Some(1.0)
        );
        assert!(worlds.is_some_and(|column| column.contains(entity)));
        assert!(missing.is_none());
        let (locals, worlds) = world.columns_mut::<(LocalTransform, WorldTransform)>();
        let locals = locals.expect("locals resolve");
        let worlds = worlds.expect("worlds resolve");
        assert!(locals.contains(entity) && worlds.contains(entity));
    }
}

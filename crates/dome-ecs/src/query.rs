use crate::column::{Added, Changed, Removed};
use crate::component::Component;
use crate::world::World;
use std::any::TypeId;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Marker {
    Changed,
    Added,
    Removed,
}

#[derive(Default)]
pub struct ChangeCursor {
    seen: HashMap<(TypeId, Marker), u64>,
}

impl ChangeCursor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.seen.clear();
    }

    pub(crate) fn advance(&mut self, key: (TypeId, Marker), current: u64) -> u64 {
        self.seen.insert(key, current).unwrap_or(0)
    }
}

impl World {
    pub fn changed<T: Component>(&self, cursor: &mut ChangeCursor) -> Changed<'_, T> {
        let current = self.generation::<T>();
        let since = cursor.advance((TypeId::of::<T>(), Marker::Changed), current);
        self.column::<T>()
            .map_or_else(|| Changed::empty(since), |held| held.changed_since(since))
    }

    pub fn added<T: Component>(&self, cursor: &mut ChangeCursor) -> Added<'_, T> {
        let current = self.generation::<T>();
        let since = cursor.advance((TypeId::of::<T>(), Marker::Added), current);
        self.column::<T>()
            .map_or_else(|| Added::empty(since), |held| held.added_since(since))
    }

    pub fn removed<T: Component>(&self, cursor: &mut ChangeCursor) -> Removed<'_> {
        let current = self.generation::<T>();
        let since = cursor.advance((TypeId::of::<T>(), Marker::Removed), current);
        self.column::<T>()
            .map_or_else(Removed::empty, |held| held.removed_since(since))
    }

    pub fn changed_since<T: Component>(&self, since: u64) -> Changed<'_, T> {
        self.column::<T>()
            .map_or_else(|| Changed::empty(since), |held| held.changed_since(since))
    }

    pub fn added_since<T: Component>(&self, since: u64) -> Added<'_, T> {
        self.column::<T>()
            .map_or_else(|| Added::empty(since), |held| held.added_since(since))
    }

    pub fn removed_since<T: Component>(&self, since: u64) -> Removed<'_> {
        self.column::<T>()
            .map_or_else(Removed::empty, |held| held.removed_since(since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entity;
    use crate::state::{State, StateHasher};
    use crate::world::World as HeldWorld;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Value(u32);

    impl State for Value {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    fn entities(world: &HeldWorld, cursor: &mut ChangeCursor) -> Vec<(u32, u32)> {
        let mut seen = world
            .changed::<Value>(cursor)
            .map(|(entity, value)| (entity.index(), value.0))
            .collect::<Vec<_>>();
        seen.sort_unstable();
        seen
    }

    fn additions(world: &HeldWorld, cursor: &mut ChangeCursor) -> Vec<(u32, u32)> {
        let mut seen = world
            .added::<Value>(cursor)
            .map(|(entity, value)| (entity.index(), value.0))
            .collect::<Vec<_>>();
        seen.sort_unstable();
        seen
    }

    #[test]
    fn changed_and_added_clear_when_a_cursor_reads() {
        let mut world = HeldWorld::new();
        let first = world.spawn();
        let second = world.spawn();
        world.insert(first, Value(1));
        world.insert(second, Value(2));
        let mut cursor = ChangeCursor::new();
        assert_eq!(entities(&world, &mut cursor), [(0, 1), (1, 2)]);
        assert_eq!(additions(&world, &mut cursor), [(0, 1), (1, 2)]);
        assert!(entities(&world, &mut cursor).is_empty());
        assert!(additions(&world, &mut cursor).is_empty());
        *world.get_mut::<Value>(first).unwrap() = Value(3);
        assert_eq!(entities(&world, &mut cursor), [(0, 3)]);
        assert!(additions(&world, &mut cursor).is_empty());
        assert!(entities(&world, &mut cursor).is_empty());
    }

    #[test]
    fn overwriting_marks_changed_while_reinserting_marks_added() {
        let mut world = HeldWorld::new();
        let entity = world.spawn();
        world.insert(entity, Value(1));
        let mut cursor = ChangeCursor::new();
        entities(&world, &mut cursor);
        additions(&world, &mut cursor);
        world.insert(entity, Value(2));
        assert_eq!(entities(&world, &mut cursor), [(0, 2)]);
        assert!(additions(&world, &mut cursor).is_empty());
        world.remove::<Value>(entity);
        assert!(entities(&world, &mut cursor).is_empty());
        world.insert(entity, Value(4));
        assert_eq!(entities(&world, &mut cursor), [(0, 4)]);
        assert_eq!(additions(&world, &mut cursor), [(0, 4)]);
    }

    #[test]
    fn independent_cursors_and_reset_keep_their_own_history() {
        let mut world = HeldWorld::new();
        let first = world.spawn();
        world.insert(first, Value(1));
        let mut left = ChangeCursor::new();
        let mut right = ChangeCursor::new();
        assert_eq!(entities(&world, &mut left).len(), 1);
        assert_eq!(entities(&world, &mut right).len(), 1);
        let second = world.spawn();
        world.insert(second, Value(2));
        assert_eq!(entities(&world, &mut left), [(1, 2)]);
        assert_eq!(entities(&world, &mut right), [(1, 2)]);
        left.clear();
        assert_eq!(entities(&world, &mut left).len(), 2);
        right.clear();
        assert_eq!(additions(&world, &mut right).len(), 2);
    }

    #[test]
    fn generation_moves_on_insert_change_and_remove() {
        let mut world = HeldWorld::new();
        let entity = world.spawn();
        let initial = world.generation::<Value>();
        world.insert(entity, Value(1));
        let inserted = world.generation::<Value>();
        assert!(inserted > initial);
        *world.get_mut::<Value>(entity).unwrap() = Value(2);
        let changed = world.generation::<Value>();
        assert!(changed > inserted);
        world.remove::<Value>(entity);
        assert!(world.generation::<Value>() > changed);
    }

    #[test]
    fn iter_mut_marks_every_written_slot() {
        let mut world = HeldWorld::new();
        let first = world.spawn();
        let second = world.spawn();
        world.insert(first, Value(1));
        world.insert(second, Value(2));
        let mut cursor = ChangeCursor::new();
        entities(&world, &mut cursor);
        for (_, mut value) in world.iter_mut::<Value>() {
            value.0 += 1;
        }
        assert_eq!(entities(&world, &mut cursor), [(0, 2), (1, 3)]);
    }

    #[test]
    fn reading_a_mutable_handle_without_writing_leaves_the_cursor_clean() {
        let mut world = HeldWorld::new();
        let entity = world.spawn();
        world.insert(entity, Value(1));
        let mut cursor = ChangeCursor::new();
        entities(&world, &mut cursor);
        assert_eq!(world.get_mut::<Value>(entity).unwrap().0, 1);
        assert!(entities(&world, &mut cursor).is_empty());
        let _ = world.get_mut::<Value>(entity).unwrap().into_inner();
        assert_eq!(entities(&world, &mut cursor), [(0, 1)]);
    }

    #[test]
    fn removed_tracks_removals_and_large_columns_query_through_their_index() {
        let mut world = HeldWorld::new();
        let mut entities = Vec::new();
        for at in 0..2048u32 {
            let entity = world.spawn();
            world.insert(entity, Value(at));
            entities.push(entity);
        }
        let mut cursor = ChangeCursor::new();
        assert_eq!(entities_count(&world, &mut cursor, &entities), 2048);
        let first = entities[17];
        let second = entities[1500];
        *world.get_mut::<Value>(first).unwrap() = Value(7);
        *world.get_mut::<Value>(second).unwrap() = Value(8);
        let changed = world
            .changed::<Value>(&mut cursor)
            .map(|(entity, value)| (entity, value.0))
            .collect::<Vec<_>>();
        assert_eq!(changed.len(), 2);
        assert!(changed.contains(&(first, 7)));
        assert!(changed.contains(&(second, 8)));
        assert_eq!(world.removed::<Value>(&mut cursor).count(), 0);
        world.remove::<Value>(first);
        world.remove::<Value>(second);
        let removed = world.removed::<Value>(&mut cursor);
        assert!(removed.complete());
        let mut seen = removed.collect::<Vec<_>>();
        seen.sort_unstable();
        let mut expected = vec![first, second];
        expected.sort_unstable();
        assert_eq!(seen, expected);
        assert_eq!(world.removed::<Value>(&mut cursor).count(), 0);
    }

    fn entities_count(world: &HeldWorld, cursor: &mut ChangeCursor, all: &[Entity]) -> usize {
        let changed = world.changed::<Value>(cursor).count();
        let added = world.added::<Value>(cursor).count();
        assert_eq!(changed, all.len());
        assert_eq!(added, all.len());
        assert_eq!(world.changed::<Value>(cursor).count(), 0);
        assert_eq!(world.added::<Value>(cursor).count(), 0);
        changed
    }

    #[test]
    fn long_history_overflows_fall_back_to_an_exact_scan() {
        let mut world = HeldWorld::new();
        let mut entities = Vec::new();
        for at in 0..3000u32 {
            let entity = world.spawn();
            world.insert(entity, Value(at));
            entities.push(entity);
        }
        let before = world.generation::<Value>();
        for entity in entities.iter().take(2500).copied() {
            *world.get_mut::<Value>(entity).unwrap() = Value(9);
        }
        let changed = world.changed_since::<Value>(before).count();
        assert_eq!(changed, 2500);
        for entity in entities.iter().take(2500).copied() {
            world.remove::<Value>(entity);
        }
        let removed = world.removed_since::<Value>(before);
        assert!(!removed.complete());
    }

    #[test]
    fn since_queries_read_stamps_without_advancing_a_cursor() {
        let mut world = HeldWorld::new();
        let entity = world.spawn();
        let before = world.generation::<Value>();
        world.insert(entity, Value(1));
        let after = world.generation::<Value>();
        assert_eq!(world.changed_since::<Value>(before).count(), 1);
        assert_eq!(world.added_since::<Value>(before).count(), 1);
        assert_eq!(world.changed_since::<Value>(after).count(), 0);
    }
}

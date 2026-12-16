use dome_ecs::Entity;
use dome_ecs::{State, StateHasher};
use dome_math::Transform;

pub(crate) const NONE: u32 = u32::MAX;

pub(crate) struct Node {
    pub entity: Entity,
    pub local: Transform,
    pub relative: Transform,
    pub parent: u32,
    pub part: u32,
}

impl Node {
    pub(crate) fn new(entity: Entity, local: Transform, relative: Transform, parent: u32) -> Self {
        Self {
            entity,
            local,
            relative,
            parent,
            part: NONE,
        }
    }
}

impl State for Node {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.entity);
        self.local.feed_state(state);
        self.relative.feed_state(state);
        state.feed_u32(self.parent);
        state.feed_u32(self.part);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::digest_state;
    use dome_math::Vec3;

    fn sample() -> Node {
        let mut world = dome_ecs::World::new();
        let entity = world.spawn();
        let _second = world.spawn();
        let mut node = Node::new(entity, Transform::IDENTITY, Transform::IDENTITY, NONE);
        node.part = 1;
        node
    }

    fn assert_field(name: &str, mutate: impl FnOnce(&mut Node)) {
        let base = sample();
        let before = digest_state(&base);
        let mut held = sample();
        mutate(&mut held);
        assert_ne!(before, digest_state(&held), "{name}");
    }

    #[test]
    fn every_node_field_reaches_the_digest() {
        let mut world = dome_ecs::World::new();
        let _first = world.spawn();
        let second = world.spawn();
        assert_field("entity", |node| node.entity = second);
        assert_field("local", |node| {
            node.local = Transform::from_translation(Vec3::X)
        });
        assert_field("relative", |node| {
            node.relative = Transform::from_translation(Vec3::X)
        });
        assert_field("parent", |node| node.parent = 2);
        assert_field("part", |node| node.part = 2);
    }
}

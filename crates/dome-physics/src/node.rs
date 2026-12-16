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

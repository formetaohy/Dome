use crate::contact::Manifold;
use dome_ecs::Entity;
use dome_ecs::{State, StateHasher};

#[derive(Default)]
pub struct Scratch {
    pub(crate) manifold: Vec<Manifold>,
    pub(crate) triangle: Vec<u32>,
    pub(crate) candidate: Vec<Entity>,
    pub(crate) hit: Vec<(Entity, f32)>,
    pub(crate) asleep: Vec<bool>,
    pub(crate) woken: Vec<usize>,
    pub(crate) pairs: Vec<(usize, usize)>,
}

impl State for Scratch {
    fn feed_state(&self, state: &mut StateHasher) {
        self.manifold.feed_state(state);
        self.triangle.as_slice().feed_state(state);
        self.candidate.feed_state(state);
        self.hit.feed_state(state);
        self.asleep.feed_state(state);
        self.woken.as_slice().feed_state(state);
        self.pairs.feed_state(state);
    }
}

#[cfg(test)]
impl Scratch {
    pub(crate) fn perturb(&mut self, entity: Entity) {
        self.candidate.push(entity);
    }
}

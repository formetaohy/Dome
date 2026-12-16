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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contact::Manifold;
    use crate::state::{digest_state, sample_entity};
    use arrayvec::ArrayVec;

    #[test]
    fn every_scratch_cache_field_reaches_the_digest() {
        let before = digest_state(&Scratch::default());
        let mut held = Scratch::default();
        held.manifold.push(Manifold {
            normal: dome_math::Vec3::Y,
            part: 0,
            points: ArrayVec::new(),
        });
        assert_ne!(before, digest_state(&held), "manifold");
        let mut held = Scratch::default();
        held.triangle.push(0);
        assert_ne!(before, digest_state(&held), "triangle");
        let mut held = Scratch::default();
        held.candidate.push(sample_entity());
        assert_ne!(before, digest_state(&held), "candidate");
        let mut held = Scratch::default();
        held.hit.push((sample_entity(), 1.0));
        assert_ne!(before, digest_state(&held), "hit");
        let mut held = Scratch::default();
        held.asleep.push(true);
        assert_ne!(before, digest_state(&held), "asleep");
        let mut held = Scratch::default();
        held.woken.push(1);
        assert_ne!(before, digest_state(&held), "woken");
        let mut held = Scratch::default();
        held.pairs.push((0, 1));
        assert_ne!(before, digest_state(&held), "pairs");
    }
}

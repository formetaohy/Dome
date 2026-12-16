use dome_ecs::Entity;
use dome_ecs::{State, StateHasher};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Stamp {
    generation: u64,
    epoch: u64,
}

#[derive(Default)]
pub(crate) struct Marks {
    stamps: Vec<Stamp>,
    epoch: u64,
}

impl Marks {
    pub(crate) fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub(crate) fn mark(&mut self, entity: Entity) {
        let at = entity.index() as usize;
        if self.stamps.len() <= at {
            self.stamps.resize(at + 1, Stamp::default());
        }
        self.stamps[at] = Stamp {
            generation: entity.generation(),
            epoch: self.epoch,
        };
    }

    pub(crate) fn contains(&self, entity: Entity) -> bool {
        self.stamps
            .get(entity.index() as usize)
            .is_some_and(|held| {
                *held
                    == Stamp {
                        generation: entity.generation(),
                        epoch: self.epoch,
                    }
            })
    }
}

impl State for Marks {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.epoch);
        state.feed_u64(self.stamps.len() as u64);
        for stamp in &self.stamps {
            state.feed_u64(stamp.generation);
            state.feed_u64(stamp.epoch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{digest_state, sample_entity};

    #[test]
    fn mark_stamps_and_epoch_reach_the_digest() {
        let entity = sample_entity();
        let base = Marks::default();
        let before = digest_state(&base);
        let mut held = Marks::default();
        held.begin();
        assert_ne!(before, digest_state(&held), "epoch");
        let mut held = Marks::default();
        held.mark(entity);
        assert_ne!(before, digest_state(&held), "stamps");
        let mut held = Marks::default();
        held.mark(entity);
        let marked = digest_state(&held);
        held.begin();
        assert_ne!(marked, digest_state(&held), "epoch after marking");
    }
}

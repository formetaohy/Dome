use dome_ecs::Entity;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Stamp {
    generation: u32,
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

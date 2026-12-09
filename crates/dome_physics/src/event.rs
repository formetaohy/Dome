use dome_ecs::Entity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollisionPhase {
    Begin,
    End,
}

impl CollisionPhase {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Begin => "begin",
            Self::End => "end",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollisionEvent {
    pub first: Entity,
    pub second: Entity,
    pub phase: CollisionPhase,
    pub sensor: bool,
}

#[derive(Default)]
pub struct Collisions {
    active: Vec<(Entity, Entity, bool)>,
    events: Vec<CollisionEvent>,
}

impl Collisions {
    pub fn events(&self) -> &[CollisionEvent] {
        &self.events
    }

    pub fn take_events(&mut self) -> Vec<CollisionEvent> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn touching(&self) -> &[(Entity, Entity, bool)] {
        &self.active
    }

    pub(crate) fn settle(&mut self, touched: &[(Entity, Entity, bool)]) {
        let previous = std::mem::take(&mut self.active);
        let (mut at, mut was) = (0, 0);
        while at < touched.len() || was < previous.len() {
            let held = touched.get(at);
            let before = previous.get(was);
            let key = |entry: &(Entity, Entity, bool)| (entry.0, entry.1, entry.2);
            let phase = match (held, before) {
                (Some(held), Some(before)) => match key(held).cmp(&key(before)) {
                    std::cmp::Ordering::Less => {
                        at += 1;
                        Some((key(held), CollisionPhase::Begin))
                    }
                    std::cmp::Ordering::Greater => {
                        was += 1;
                        Some((key(before), CollisionPhase::End))
                    }
                    std::cmp::Ordering::Equal => {
                        at += 1;
                        was += 1;
                        None
                    }
                },
                (Some(held), None) => {
                    at += 1;
                    Some((key(held), CollisionPhase::Begin))
                }
                (None, Some(before)) => {
                    was += 1;
                    Some((key(before), CollisionPhase::End))
                }
                (None, None) => break,
            };
            if let Some((key, phase)) = phase {
                self.events.push(CollisionEvent {
                    first: key.0,
                    second: key.1,
                    phase,
                    sensor: key.2,
                });
            }
        }
        self.active = previous;
        self.active.clear();
        self.active.extend_from_slice(touched);
    }
}

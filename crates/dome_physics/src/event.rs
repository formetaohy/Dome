use crate::touch::Touch;
use dome_ecs::Entity;
use std::cmp::Ordering;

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
    active: Vec<Touch>,
    events: Vec<CollisionEvent>,
}

impl Collisions {
    pub fn events(&self) -> &[CollisionEvent] {
        &self.events
    }

    pub fn take_events(&mut self) -> Vec<CollisionEvent> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn touching(&self) -> &[Touch] {
        &self.active
    }

    pub(crate) fn settle(&mut self, touched: &[Touch]) {
        debug_assert!(
            touched.windows(2).all(|held| held[0] < held[1]),
            "the touches of a step arrive unordered or repeated",
        );
        let mut previous = std::mem::take(&mut self.active);
        let (mut at, mut was) = (0, 0);
        while at < touched.len() || was < previous.len() {
            let phase = match (touched.get(at), previous.get(was)) {
                (Some(held), Some(before)) => match held.cmp(before) {
                    Ordering::Less => {
                        at += 1;
                        Some((*held, CollisionPhase::Begin))
                    }
                    Ordering::Greater => {
                        was += 1;
                        Some((*before, CollisionPhase::End))
                    }
                    Ordering::Equal => {
                        at += 1;
                        was += 1;
                        None
                    }
                },
                (Some(held), None) => {
                    at += 1;
                    Some((*held, CollisionPhase::Begin))
                }
                (None, Some(before)) => {
                    was += 1;
                    Some((*before, CollisionPhase::End))
                }
                (None, None) => break,
            };
            if let Some((touch, phase)) = phase {
                self.events.push(CollisionEvent {
                    first: touch.first(),
                    second: touch.second(),
                    phase,
                    sensor: touch.senses(),
                });
            }
        }
        previous.clear();
        previous.extend_from_slice(touched);
        self.active = previous;
    }
}

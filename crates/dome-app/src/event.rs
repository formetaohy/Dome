use crate::pick::{PickEvent, PickPhase};
use dome_ecs::{Entity, State, StateHasher};
use dome_physics::CollisionEvent;
use dome_render::{Pick, PickFace};
use dome_window::PointerSource;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq)]
pub enum GameEvent {
    Collision(CollisionEvent),
    Pick(PickEvent),
    AudioEnded(Entity),
}

#[derive(Default)]
pub struct GameEvents {
    queue: VecDeque<GameEvent>,
}

impl GameEvents {
    pub fn push(&mut self, event: GameEvent) {
        self.queue.push_back(event);
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &GameEvent> {
        self.queue.iter()
    }

    pub fn take(&mut self) -> Vec<GameEvent> {
        self.queue.drain(..).collect()
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }
}

pub fn pointer_source_name(source: PointerSource) -> String {
    match source {
        PointerSource::Mouse => String::from("mouse"),
        PointerSource::Touch(id) => format!("touch {id}"),
    }
}

fn feed_source(source: PointerSource, state: &mut StateHasher) {
    match source {
        PointerSource::Mouse => state.feed_u32(0),
        PointerSource::Touch(id) => {
            state.feed_u32(1);
            state.feed_u64(id);
        }
    }
}

impl State for GameEvents {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.queue.len() as u64);
        for event in &self.queue {
            match event {
                GameEvent::Collision(held) => {
                    state.feed_u32(0);
                    state.feed_entity(held.first);
                    state.feed_entity(held.second);
                    state.feed_text(held.phase.name());
                    state.feed_bool(held.sensor);
                }
                GameEvent::Pick(held) => {
                    state.feed_u32(1);
                    state.feed_text(held.phase.name());
                    feed_source(held.source, state);
                    state.feed_u64(held.view as u64);
                    state.feed_vec2(dome_math::Vec2::new(held.position[0], held.position[1]));
                    match held.pick {
                        Pick::Hit(hit) => {
                            state.feed_u32(0);
                            state.feed_u64(hit.view as u64);
                            state.feed_entity(hit.entity);
                            hit.material.feed_state(state);
                            state.feed_f32(hit.depth);
                            state.feed_bool(hit.face == PickFace::Front);
                            state.feed_vec3(hit.position);
                            state.feed_vec3(hit.normal);
                            state.feed_vec2(hit.uv);
                        }
                        Pick::Miss => state.feed_u32(1),
                        Pick::Stale => state.feed_u32(2),
                    }
                }
                GameEvent::AudioEnded(entity) => {
                    state.feed_u32(2);
                    state.feed_entity(*entity);
                }
            }
        }
    }
}

impl PickPhase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::Press => "press",
            Self::Drag => "drag",
            Self::Release => "release",
        }
    }
}

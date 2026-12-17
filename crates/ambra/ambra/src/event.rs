use ambra_bytecode::Kind;
use ambra_vm::Value;
use dome_ecs::{Entity, State, StateHasher};
use dome_math::Vec3;
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum EventValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Vector(Vec3),
    Entity(Entity),
    Text(Arc<str>),
}

impl EventValue {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Bool(_) => Kind::Bool,
            Self::Int(_) => Kind::Int,
            Self::Float(_) => Kind::Float,
            Self::Vector(_) => Kind::Vector,
            Self::Entity(_) => Kind::Entity,
            Self::Text(_) => Kind::Text,
        }
    }

    pub(crate) fn value(&self) -> Value {
        match self {
            Self::Bool(held) => Value::Bool(*held),
            Self::Int(held) => Value::Int(*held),
            Self::Float(held) => Value::Float(*held),
            Self::Vector(held) => Value::Vector(*held),
            Self::Entity(held) => Value::Entity(*held),
            Self::Text(held) => Value::Text(Arc::clone(held)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScriptEvent {
    pub name: String,
    pub args: Vec<EventValue>,
}

impl ScriptEvent {
    pub fn new(name: impl Into<String>, args: Vec<EventValue>) -> Self {
        Self {
            name: name.into(),
            args,
        }
    }
}

#[derive(Default)]
pub struct ScriptEvents {
    queue: VecDeque<ScriptEvent>,
}

impl ScriptEvents {
    pub fn push(&mut self, name: impl Into<String>, args: Vec<EventValue>) {
        self.queue.push_back(ScriptEvent::new(name, args));
    }

    pub fn front(&self) -> Option<&ScriptEvent> {
        self.queue.front()
    }

    pub fn pop_front(&mut self) -> Option<ScriptEvent> {
        self.queue.pop_front()
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }
}

impl State for ScriptEvents {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.queue.len() as u64);
        for event in &self.queue {
            state.feed_text(&event.name);
            state.feed_u64(event.args.len() as u64);
            for arg in &event.args {
                match arg {
                    EventValue::Bool(held) => {
                        state.feed_u32(0);
                        state.feed_bool(*held);
                    }
                    EventValue::Int(held) => {
                        state.feed_u32(1);
                        state.feed_u64(*held as u64);
                    }
                    EventValue::Float(held) => {
                        state.feed_u32(2);
                        state.feed_u64(held.to_bits());
                    }
                    EventValue::Vector(held) => {
                        state.feed_u32(3);
                        state.feed_vec3(*held);
                    }
                    EventValue::Entity(held) => {
                        state.feed_u32(4);
                        state.feed_entity(*held);
                    }
                    EventValue::Text(held) => {
                        state.feed_u32(5);
                        state.feed_text(held);
                    }
                }
            }
        }
    }
}

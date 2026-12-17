use ambra_bytecode::{Kind, Phase};
use ambra_vm::{Trap, Value};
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

    pub(crate) fn from_value(value: &Value) -> Result<Self, Trap> {
        Ok(match value {
            Value::Bool(held) => Self::Bool(*held),
            Value::Int(held) => Self::Int(*held),
            Value::Float(held) => Self::Float(*held),
            Value::Vector(held) => Self::Vector(*held),
            Value::Entity(held) => Self::Entity(*held),
            Value::Text(held) => Self::Text(Arc::clone(held)),
            other => {
                return Err(Trap::new(format!(
                    "the ambra event passes {} where an event value belongs",
                    other.kind(),
                )));
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScriptEvent {
    pub phase: Phase,
    pub name: String,
    pub args: Vec<EventValue>,
}

impl ScriptEvent {
    pub fn new(phase: Phase, name: impl Into<String>, args: Vec<EventValue>) -> Self {
        Self {
            phase,
            name: name.into(),
            args,
        }
    }
}

#[derive(Default)]
pub struct ScriptEvents {
    fixed: VecDeque<ScriptEvent>,
    update: VecDeque<ScriptEvent>,
}

impl ScriptEvents {
    pub fn push(&mut self, name: impl Into<String>, args: Vec<EventValue>) {
        self.push_in(Phase::Update, name, args);
    }

    pub fn push_fixed(&mut self, name: impl Into<String>, args: Vec<EventValue>) {
        self.push_in(Phase::Fixed, name, args);
    }

    pub fn push_in(&mut self, phase: Phase, name: impl Into<String>, args: Vec<EventValue>) {
        let queue = match phase {
            Phase::Update => &mut self.update,
            Phase::Fixed => &mut self.fixed,
        };
        queue.push_back(ScriptEvent::new(phase, name, args));
    }

    pub fn front(&self) -> Option<&ScriptEvent> {
        self.fixed.front().or_else(|| self.update.front())
    }

    pub fn front_in(&self, phase: Phase) -> Option<&ScriptEvent> {
        match phase {
            Phase::Update => self.update.front(),
            Phase::Fixed => self.fixed.front(),
        }
    }

    pub fn pop_front(&mut self) -> Option<ScriptEvent> {
        self.fixed.pop_front().or_else(|| self.update.pop_front())
    }

    pub fn pop_front_in(&mut self, phase: Phase) -> Option<ScriptEvent> {
        match phase {
            Phase::Update => self.update.pop_front(),
            Phase::Fixed => self.fixed.pop_front(),
        }
    }

    pub fn len(&self) -> usize {
        self.fixed.len() + self.update.len()
    }

    pub fn len_in(&self, phase: Phase) -> usize {
        match phase {
            Phase::Update => self.update.len(),
            Phase::Fixed => self.fixed.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fixed.is_empty() && self.update.is_empty()
    }

    pub fn clear(&mut self) {
        self.fixed.clear();
        self.update.clear();
    }

    fn feed_queue(state: &mut StateHasher, queue: &VecDeque<ScriptEvent>) {
        state.feed_u64(queue.len() as u64);
        for event in queue {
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

impl State for ScriptEvents {
    fn feed_state(&self, state: &mut StateHasher) {
        Self::feed_queue(state, &self.fixed);
        Self::feed_queue(state, &self.update);
    }
}

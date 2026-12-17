use ambra_vm::Value;
use dome_ecs::{Entity, State, StateHasher};
use dome_math::Vec3;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptValue {
    Unit,
    Bool(bool),
    Int(i64),
    Float(f64),
    Vector(Vec3),
    Entity(Entity),
    Text(Arc<str>),
    List(Vec<ScriptValue>),
}

impl State for ScriptValue {
    fn feed_state(&self, state: &mut StateHasher) {
        match self {
            Self::Unit => state.feed_u32(0),
            Self::Bool(held) => {
                state.feed_u32(1);
                state.feed_bool(*held);
            }
            Self::Int(held) => {
                state.feed_u32(2);
                state.feed_u64(*held as u64);
            }
            Self::Float(held) => {
                state.feed_u32(3);
                state.feed_u64(held.to_bits());
            }
            Self::Vector(held) => {
                state.feed_u32(4);
                state.feed_vec3(*held);
            }
            Self::Entity(held) => {
                state.feed_u32(5);
                state.feed_entity(*held);
            }
            Self::Text(held) => {
                state.feed_u32(6);
                state.feed_text(held);
            }
            Self::List(items) => {
                state.feed_u32(7);
                state.feed_u64(items.len() as u64);
                for item in items {
                    item.feed_state(state);
                }
            }
        }
    }
}

impl From<&Value> for ScriptValue {
    fn from(value: &Value) -> Self {
        match value {
            Value::Unit => Self::Unit,
            Value::Bool(held) => Self::Bool(*held),
            Value::Int(held) => Self::Int(*held),
            Value::Float(held) => Self::Float(*held),
            Value::Vector(held) => Self::Vector(*held),
            Value::Entity(held) => Self::Entity(*held),
            Value::Text(held) => Self::Text(Arc::clone(held)),
            Value::List(items) => Self::List(
                items
                    .borrow()
                    .iter()
                    .map(Self::from)
                    .collect::<Vec<ScriptValue>>(),
            ),
            Value::Component(_) => panic!("a script global holds no component row"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScriptState {
    globals: Vec<(String, ScriptValue)>,
}

impl ScriptState {
    pub(crate) fn new(globals: Vec<(String, ScriptValue)>) -> Self {
        Self { globals }
    }

    pub fn globals(&self) -> &[(String, ScriptValue)] {
        &self.globals
    }
}

impl State for ScriptState {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.globals.len() as u64);
        for (name, value) in &self.globals {
            state.feed_text(name);
            value.feed_state(state);
        }
    }
}

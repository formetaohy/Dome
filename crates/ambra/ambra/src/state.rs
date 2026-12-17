use ambra_bytecode::Module;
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
    Optional(Option<Box<ScriptValue>>),
    Struct {
        name: Arc<str>,
        fields: Vec<(String, ScriptValue)>,
    },
    Enum {
        domain: Arc<str>,
        variant: Arc<str>,
    },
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
            Self::Optional(None) => state.feed_u32(8),
            Self::Optional(Some(item)) => {
                state.feed_u32(9);
                item.feed_state(state);
            }
            Self::Struct { name, fields } => {
                state.feed_u32(10);
                state.feed_text(name);
                state.feed_u64(fields.len() as u64);
                for (field, item) in fields {
                    state.feed_text(field);
                    item.feed_state(state);
                }
            }
            Self::Enum { domain, variant } => {
                state.feed_u32(11);
                state.feed_text(domain);
                state.feed_text(variant);
            }
        }
    }
}

impl ScriptValue {
    pub fn from_value(value: &Value, module: &Module) -> Self {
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
                    .map(|item| Self::from_value(item, module))
                    .collect::<Vec<ScriptValue>>(),
            ),
            Value::Optional(None) => Self::Optional(None),
            Value::Optional(Some(value)) => {
                Self::Optional(Some(Box::new(Self::from_value(value, module))))
            }
            Value::Struct { name, fields } => {
                let names = module
                    .structs
                    .iter()
                    .find(|held| held.name == name.as_ref())
                    .map(|held| {
                        held.fields
                            .iter()
                            .map(|field| field.name.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let fields = fields
                    .borrow()
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        let field = names
                            .get(index)
                            .cloned()
                            .unwrap_or_else(|| format!("field_{index}"));
                        (field, Self::from_value(item, module))
                    })
                    .collect::<Vec<_>>();
                Self::Struct {
                    name: Arc::clone(name),
                    fields,
                }
            }
            Value::Enum { domain, variant } => Self::Enum {
                domain: Arc::clone(domain),
                variant: Arc::clone(variant),
            },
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

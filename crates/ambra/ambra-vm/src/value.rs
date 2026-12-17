use ambra_bytecode::{Constant, Module};
use dome_ecs::Entity;
use dome_math::Vec3;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Unit,
    Bool(bool),
    Int(i64),
    Float(f64),
    Vector(Vec3),
    Entity(Entity),
    Text(Arc<str>),
    List(Rc<RefCell<Vec<Value>>>),
    Struct {
        name: Arc<str>,
        fields: Rc<RefCell<Vec<Value>>>,
    },
    Enum {
        domain: Arc<str>,
        variant: Arc<str>,
    },
    Optional(Option<Box<Value>>),
    Component(u32),
}

impl Value {
    pub fn constant(value: &Constant, module: &Module) -> Self {
        match value {
            Constant::Bool(held) => Self::Bool(*held),
            Constant::Int(held) => Self::Int(*held),
            Constant::Float(held) => Self::Float(*held),
            Constant::Text(held) => Self::Text(held.clone()),
            Constant::Vector(held) => Self::Vector(*held),
            Constant::List(items) => Self::List(Rc::new(RefCell::new(
                items
                    .iter()
                    .map(|item| Self::constant(item, module))
                    .collect(),
            ))),
            Constant::Optional(Some(item)) => {
                Self::Optional(Some(Box::new(Self::constant(item, module))))
            }
            Constant::Optional(None) => Self::Optional(None),
            Constant::Struct { definition, fields } => Self::Struct {
                name: Arc::from(module.structs[*definition as usize].name.as_str()),
                fields: Rc::new(RefCell::new(
                    fields
                        .iter()
                        .map(|field| Self::constant(field, module))
                        .collect(),
                )),
            },
            Constant::Enum {
                definition,
                variant,
            } => {
                let held = &module.enums[*definition as usize];
                Self::Enum {
                    domain: Arc::from(held.name.as_str()),
                    variant: Arc::from(held.variants[*variant as usize].as_str()),
                }
            }
        }
    }

    pub fn from_list(items: Vec<Value>) -> Self {
        Self::List(Rc::new(RefCell::new(items)))
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Unit => "no value",
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Vector(_) => "vec3",
            Self::Entity(_) => "entity",
            Self::Text(_) => "string",
            Self::List(_) => "list",
            Self::Struct { .. } => "struct",
            Self::Enum { .. } => "enum",
            Self::Optional(_) => "optional",
            Self::Component(_) => "component",
        }
    }

    pub fn boolean(&self) -> bool {
        match self {
            Self::Bool(held) => *held,
            other => other.misuse("a bool"),
        }
    }

    pub fn integer(&self) -> i64 {
        match self {
            Self::Int(held) => *held,
            other => other.misuse("an int"),
        }
    }

    pub fn float(&self) -> f64 {
        match self {
            Self::Float(held) => *held,
            other => other.misuse("a float"),
        }
    }

    pub fn vector(&self) -> Vec3 {
        match self {
            Self::Vector(held) => *held,
            other => other.misuse("a vec3"),
        }
    }

    pub fn entity(&self) -> Entity {
        match self {
            Self::Entity(held) => *held,
            other => other.misuse("an entity"),
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Self::Text(held) => held,
            other => other.misuse("a string"),
        }
    }

    pub fn list(&self) -> Rc<RefCell<Vec<Value>>> {
        match self {
            Self::List(held) => Rc::clone(held),
            other => other.misuse("a list"),
        }
    }

    pub fn structure(&self) -> Rc<RefCell<Vec<Value>>> {
        match self {
            Self::Struct { fields, .. } => Rc::clone(fields),
            other => other.misuse("a struct"),
        }
    }

    pub fn optional_value(&self) -> &Option<Box<Value>> {
        match self {
            Self::Optional(held) => held,
            other => other.misuse("an optional"),
        }
    }

    pub fn component(&self) -> u32 {
        match self {
            Self::Component(held) => *held,
            other => other.misuse("a component"),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Unit => String::from("()"),
            Self::Bool(held) => held.to_string(),
            Self::Int(held) => held.to_string(),
            Self::Float(held) => held.to_string(),
            Self::Vector(held) => format!("({}, {}, {})", held.x, held.y, held.z),
            Self::Entity(held) => {
                format!(
                    "entity {} of generation {}",
                    held.index(),
                    held.generation()
                )
            }
            Self::Text(held) => held.to_string(),
            Self::List(held) => {
                let items = held.borrow();
                let mut text = String::from("[");
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        text.push_str(", ");
                    }
                    text.push_str(&item.describe());
                }
                text.push(']');
                text
            }
            Self::Struct { name, fields } => {
                let mut text = format!("{name} {{");
                for (at, field) in fields.borrow().iter().enumerate() {
                    if at > 0 {
                        text.push(',');
                    }
                    text.push(' ');
                    text.push_str(&field.describe());
                }
                text.push_str(" }");
                text
            }
            Self::Enum { domain, variant } => format!("{domain}.{variant}"),
            Self::Optional(None) => String::from("none"),
            Self::Optional(Some(value)) => value.describe(),
            Self::Component(row) => format!("the component row {row}"),
        }
    }

    fn misuse(&self, expected: &str) -> ! {
        panic!("an ambra {} stands where {expected} belongs", self.kind(),)
    }
}

impl From<&dome_ecs::Value> for Value {
    fn from(field: &dome_ecs::Value) -> Self {
        match field {
            dome_ecs::Value::Bool(held) => Self::Bool(*held),
            dome_ecs::Value::Int(held) => Self::Int(*held),
            dome_ecs::Value::Float(held) => Self::Float(*held),
            dome_ecs::Value::Text(held) => Self::Text(held.clone()),
            dome_ecs::Value::Vector(held) => Self::Vector(*held),
            dome_ecs::Value::Entity(held) => Self::Entity(*held),
            dome_ecs::Value::List(items) => Self::List(Rc::new(RefCell::new(
                items.iter().map(Self::from).collect(),
            ))),
            dome_ecs::Value::Optional(None) => Self::Optional(None),
            dome_ecs::Value::Optional(Some(item)) => {
                Self::Optional(Some(Box::new(Self::from(item.as_ref()))))
            }
            dome_ecs::Value::Struct { name, fields } => Self::Struct {
                name: Arc::clone(name),
                fields: Rc::new(RefCell::new(fields.iter().map(Self::from).collect())),
            },
            dome_ecs::Value::Enum { name, variant } => Self::Enum {
                domain: Arc::clone(name),
                variant: Arc::clone(variant),
            },
        }
    }
}

impl From<&Value> for dome_ecs::Value {
    fn from(value: &Value) -> Self {
        match value {
            Value::Bool(held) => Self::Bool(*held),
            Value::Int(held) => Self::Int(*held),
            Value::Float(held) => Self::Float(*held),
            Value::Text(held) => Self::Text(held.clone()),
            Value::Vector(held) => Self::Vector(*held),
            Value::Entity(held) => Self::Entity(*held),
            Value::List(items) => Self::List(items.borrow().iter().map(Self::from).collect()),
            Value::Optional(None) => Self::Optional(None),
            Value::Optional(Some(item)) => {
                Self::Optional(Some(Box::new(Self::from(item.as_ref()))))
            }
            Value::Struct { name, fields } => Self::Struct {
                name: Arc::clone(name),
                fields: fields.borrow().iter().map(Self::from).collect(),
            },
            Value::Enum { domain, variant } => Self::Enum {
                name: Arc::clone(domain),
                variant: Arc::clone(variant),
            },
            other => panic!("an ambra {} holds no component field", other.kind()),
        }
    }
}

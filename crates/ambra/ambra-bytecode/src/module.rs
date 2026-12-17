use crate::constant::Constant;
use crate::instruction::Instruction;
use dome_ecs::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Update,
    Fixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentParam {
    pub component: u16,
    pub access: Access,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub default: Option<Constant>,
}

#[derive(Clone, Debug)]
pub struct Component {
    pub name: String,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValueType {
    Value(Kind),
    List(Box<ValueType>),
    Optional(Box<ValueType>),
    Struct(u16),
    Enum(u16),
}

pub type GlobalType = ValueType;

#[derive(Clone, Debug)]
pub struct StructField {
    pub name: String,
    pub ty: ValueType,
    pub default: Option<Constant>,
}

#[derive(Clone, Debug)]
pub struct Struct {
    pub name: String,
    pub fields: Vec<StructField>,
}

#[derive(Clone, Debug)]
pub struct Enum {
    pub name: String,
    pub variants: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Global {
    pub name: String,
    pub ty: ValueType,
    pub value: Constant,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub registers: u16,
    pub code: Vec<Instruction>,
}

#[derive(Clone, Debug)]
pub struct System {
    pub name: String,
    pub phase: Phase,
    pub function: u32,
    pub components: Vec<ComponentParam>,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub name: String,
    pub phase: Phase,
    pub function: u32,
    pub params: Vec<Kind>,
}

#[derive(Clone, Debug, Default)]
pub struct Module {
    pub components: Vec<Component>,
    pub structs: Vec<Struct>,
    pub enums: Vec<Enum>,
    pub globals: Vec<Global>,
    pub constants: Vec<Constant>,
    pub functions: Vec<Function>,
    pub systems: Vec<System>,
    pub events: Vec<Event>,
    pub boot: Option<u32>,
}

impl Module {
    pub fn new() -> Self {
        Self::default()
    }
}

use crate::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    None,
    Local(u8),
    Global(u16),
    Function(u16),
    Host(u16),
    Intrinsic(Intrinsic),
    Field { component: u16, field: u16 },
    StructField { structure: u16, field: u16 },
    EnumVariant { enumeration: u16, variant: u16 },
    Struct(u16),
    VectorComponent(u8),
    Component(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intrinsic {
    Spawn,
    Despawn,
    Add,
    Remove,
    Has,
    Vector,
    Length,
    Push,
    Unwrap,
    Int,
    Float,
    Text,
    SquareRoot,
    Sine,
    Cosine,
    Floor,
    Absolute,
    Minimum,
    Maximum,
    Normalize,
    Dot,
    Emit,
}

impl Intrinsic {
    pub const ALL: [Self; 22] = [
        Self::Spawn,
        Self::Despawn,
        Self::Add,
        Self::Remove,
        Self::Has,
        Self::Vector,
        Self::Length,
        Self::Push,
        Self::Unwrap,
        Self::Int,
        Self::Float,
        Self::Text,
        Self::SquareRoot,
        Self::Sine,
        Self::Cosine,
        Self::Floor,
        Self::Absolute,
        Self::Minimum,
        Self::Maximum,
        Self::Normalize,
        Self::Dot,
        Self::Emit,
    ];

    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "spawn" => Self::Spawn,
            "despawn" => Self::Despawn,
            "add" => Self::Add,
            "remove" => Self::Remove,
            "has" => Self::Has,
            "vec3" => Self::Vector,
            "length" => Self::Length,
            "push" => Self::Push,
            "unwrap" => Self::Unwrap,
            "int" => Self::Int,
            "float" => Self::Float,
            "text" => Self::Text,
            "sqrt" => Self::SquareRoot,
            "sin" => Self::Sine,
            "cos" => Self::Cosine,
            "floor" => Self::Floor,
            "abs" => Self::Absolute,
            "min" => Self::Minimum,
            "max" => Self::Maximum,
            "normalize" => Self::Normalize,
            "dot" => Self::Dot,
            "emit" => Self::Emit,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Spawn => "spawn",
            Self::Despawn => "despawn",
            Self::Add => "add",
            Self::Remove => "remove",
            Self::Has => "has",
            Self::Vector => "vec3",
            Self::Length => "length",
            Self::Push => "push",
            Self::Unwrap => "unwrap",
            Self::Int => "int",
            Self::Float => "float",
            Self::Text => "text",
            Self::SquareRoot => "sqrt",
            Self::Sine => "sin",
            Self::Cosine => "cos",
            Self::Floor => "floor",
            Self::Absolute => "abs",
            Self::Minimum => "min",
            Self::Maximum => "max",
            Self::Normalize => "normalize",
            Self::Dot => "dot",
            Self::Emit => "emit",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExprInfo {
    pub ty: Type,
    pub symbol: Symbol,
}

#[derive(Clone, Debug)]
pub enum StmtInfo {
    Let { slot: u8, ty: Type },
    For { binder: u8, list: u8, index: u8 },
}

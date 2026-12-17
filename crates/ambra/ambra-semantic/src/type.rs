use ambra_bytecode::Kind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Void,
    Value(Kind),
    List(Box<Type>),
    Optional(Box<Type>),
    Struct(u16),
    Enum(u16),
    Component(u16),
}

impl Type {
    pub const VOID: Self = Self::Void;
    pub const BOOL: Self = Self::Value(Kind::Bool);
    pub const INT: Self = Self::Value(Kind::Int);
    pub const FLOAT: Self = Self::Value(Kind::Float);
    pub const TEXT: Self = Self::Value(Kind::Text);
    pub const VECTOR: Self = Self::Value(Kind::Vector);
    pub const ENTITY: Self = Self::Value(Kind::Entity);

    pub fn list(element: Self) -> Self {
        Self::List(Box::new(element))
    }

    pub fn optional(inner: Self) -> Self {
        Self::Optional(Box::new(inner))
    }

    pub fn kind(&self) -> Option<Kind> {
        match self {
            Self::Value(kind) => Some(*kind),
            _ => None,
        }
    }

    pub fn is_value(&self) -> bool {
        matches!(
            self,
            Self::Value(_) | Self::List(_) | Self::Optional(_) | Self::Struct(_) | Self::Enum(_)
        )
    }
}

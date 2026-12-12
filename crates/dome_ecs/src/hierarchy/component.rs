use crate::Entity;
use dome_math::{Mat4, Transform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalTransform(pub Transform);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldTransform(pub Mat4);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AuthoredTransform(pub Transform);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hidden;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EffectiveHidden;

#[derive(Debug, PartialEq, Eq)]
pub struct Parent {
    entity: Entity,
}

impl Parent {
    pub(crate) fn new(entity: Entity) -> Self {
        Self { entity }
    }

    pub const fn entity(&self) -> Entity {
        self.entity
    }
}

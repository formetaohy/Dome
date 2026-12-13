use dome_ecs::Entity;
use dome_math::Mat4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinAnchor(pub Entity);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joint {
    entity: Entity,
    inverse_bind: Mat4,
}

impl Joint {
    pub fn entity(&self) -> Entity {
        self.entity
    }

    pub fn inverse_bind(&self) -> Mat4 {
        self.inverse_bind
    }
}

#[derive(Clone)]
pub struct Skin {
    source: String,
    joints: Vec<Joint>,
}

impl Skin {
    pub fn new(
        source: impl Into<String>,
        joints: impl IntoIterator<Item = (Entity, Mat4)>,
    ) -> Self {
        let source = source.into();
        assert!(!source.is_empty(), "a skin names no source",);
        let joints = joints
            .into_iter()
            .map(|(entity, inverse_bind)| Joint {
                entity,
                inverse_bind,
            })
            .collect::<Vec<Joint>>();
        assert!(!joints.is_empty(), "a skin of no joint deforms no vertex",);
        Self { source, joints }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn joints(&self) -> &[Joint] {
        &self.joints
    }
}

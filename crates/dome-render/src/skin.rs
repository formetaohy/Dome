use dome_ecs::Entity;
use dome_ecs::{State, StateHasher};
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

impl State for Joint {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.entity);
        state.feed_mat4(&self.inverse_bind);
    }
}

impl State for Skin {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(&self.source);
        self.joints.feed_state(state);
    }
}

impl State for SkinAnchor {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::World;
    use dome_math::Vec3;

    fn digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn every_skin_field_reaches_the_digest() {
        let mut world = World::new();
        let first = world.spawn();
        let second = world.spawn();
        let joint = Joint {
            entity: first,
            inverse_bind: Mat4::IDENTITY,
        };
        let rest = digest(&joint);
        assert_ne!(
            rest,
            digest(&Joint {
                entity: second,
                inverse_bind: Mat4::IDENTITY
            })
        );
        assert_ne!(
            rest,
            digest(&Joint {
                entity: first,
                inverse_bind: Mat4::from_translation(Vec3::X)
            })
        );
        let skin = Skin::new("body", [(first, Mat4::IDENTITY)]);
        let rest = digest(&skin);
        assert_ne!(rest, digest(&Skin::new("other", [(first, Mat4::IDENTITY)])));
        assert_ne!(rest, digest(&Skin::new("body", [(second, Mat4::IDENTITY)])));
        assert_ne!(
            rest,
            digest(&Skin::new(
                "body",
                [(first, Mat4::IDENTITY), (second, Mat4::IDENTITY)]
            ))
        );
        let anchor = SkinAnchor(first);
        assert_ne!(digest(&anchor), digest(&SkinAnchor(second)));
    }
}

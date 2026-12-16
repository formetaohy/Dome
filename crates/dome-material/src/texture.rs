use crate::default as shared;
use dome_ecs::{State, StateHasher};
use dome_math::Vec2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureCoordinate {
    First,
    Second,
}

impl TextureCoordinate {
    pub const ALL: [Self; 2] = [Self::First, Self::Second];
    pub const NAMES: &'static [&'static str] = &["first", "second"];

    pub const fn name(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Second => "second",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }

    pub const fn index(self) -> usize {
        match self {
            Self::First => 0,
            Self::Second => 1,
        }
    }

    pub const fn from_index(index: u32) -> Option<Self> {
        match index {
            0 => Some(Self::First),
            1 => Some(Self::Second),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureTransform {
    pub offset: Vec2,
    pub rotation: f32,
    pub scale: Vec2,
}

impl TextureTransform {
    pub const IDENTITY: Self = Self {
        offset: shared::TRANSFORM_OFFSET,
        rotation: shared::TRANSFORM_ROTATION,
        scale: shared::TRANSFORM_SCALE,
    };

    pub fn is_finite(self) -> bool {
        self.offset.x.is_finite()
            && self.offset.y.is_finite()
            && self.scale.x.is_finite()
            && self.scale.y.is_finite()
            && self.rotation.is_finite()
    }
}

impl State for TextureCoordinate {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(self.index() as u32);
    }
}

impl State for TextureTransform {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec2(self.offset);
        state.feed_f32(self.rotation);
        state.feed_vec2(self.scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_roundtrip_their_names_and_indices() {
        for (at, coordinate) in TextureCoordinate::ALL.into_iter().enumerate() {
            assert_eq!(coordinate.index(), at);
            assert_eq!(TextureCoordinate::from_index(at as u32), Some(coordinate));
            assert_eq!(TextureCoordinate::of(coordinate.name()), Some(coordinate));
        }
        assert_eq!(TextureCoordinate::NAMES, ["first", "second"]);
        assert_eq!(TextureCoordinate::from_index(2), None);
        assert_eq!(TextureCoordinate::of("third"), None);
    }

    #[test]
    fn the_identity_transform_follows_the_shared_defaults() {
        assert_eq!(TextureTransform::IDENTITY.offset, shared::TRANSFORM_OFFSET);
        assert_eq!(
            TextureTransform::IDENTITY.rotation,
            shared::TRANSFORM_ROTATION
        );
        assert_eq!(TextureTransform::IDENTITY.scale, shared::TRANSFORM_SCALE);
        assert!(TextureTransform::IDENTITY.is_finite());
        assert!(
            !TextureTransform {
                offset: Vec2::new(f32::INFINITY, 0.0),
                ..TextureTransform::IDENTITY
            }
            .is_finite()
        );
    }
}

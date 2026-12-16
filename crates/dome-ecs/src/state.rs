use crate::entity::Entity;
use crate::hierarchy::{
    AuthoredTransform, EffectiveHidden, Hidden, LocalTransform, Parent, PreviousTransform,
    WorldTransform,
};
use crate::morph::MorphWeights;
use crate::overrides::{
    ColorOverride, IntensityOverride, RangeOverride, SpotInnerOverride, SpotOuterOverride,
};
use dome_math::{Mat4, Quat, Transform, Vec2, Vec3, Vec4};

const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateHasher {
    hash: u64,
}

impl Default for StateHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StateHasher {
    pub fn new() -> Self {
        Self { hash: OFFSET }
    }

    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.hash ^= u64::from(*byte);
            self.hash = self.hash.wrapping_mul(PRIME);
        }
    }

    pub fn feed_bool(&mut self, value: bool) {
        self.feed_bytes(&[u8::from(value)]);
    }

    pub fn feed_u32(&mut self, value: u32) {
        self.feed_bytes(&value.to_le_bytes());
    }

    pub fn feed_u64(&mut self, value: u64) {
        self.feed_bytes(&value.to_le_bytes());
    }

    pub fn feed_f32(&mut self, value: f32) {
        self.feed_u32(value.to_bits());
    }

    pub fn feed_text(&mut self, value: &str) {
        self.feed_u64(value.len() as u64);
        self.feed_bytes(value.as_bytes());
    }

    pub fn feed_entity(&mut self, entity: Entity) {
        self.feed_u32(entity.index());
        self.feed_u64(entity.generation());
    }

    pub fn feed_vec2(&mut self, value: Vec2) {
        self.feed_f32(value.x);
        self.feed_f32(value.y);
    }

    pub fn feed_vec3(&mut self, value: Vec3) {
        self.feed_f32(value.x);
        self.feed_f32(value.y);
        self.feed_f32(value.z);
    }

    pub fn feed_vec4(&mut self, value: Vec4) {
        self.feed_f32(value.x);
        self.feed_f32(value.y);
        self.feed_f32(value.z);
        self.feed_f32(value.w);
    }

    pub fn feed_quat(&mut self, value: Quat) {
        self.feed_vec4(Vec4::new(value.x, value.y, value.z, value.w));
    }

    pub fn feed_mat4(&mut self, value: &Mat4) {
        for column in value.cols {
            self.feed_vec4(column);
        }
    }

    pub fn finish(self) -> u64 {
        self.hash
    }
}

pub trait State {
    fn feed_state(&self, state: &mut StateHasher);
}

impl State for bool {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_bool(*self);
    }
}

impl State for u32 {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(*self);
    }
}

impl State for u64 {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(*self);
    }
}

impl State for usize {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(*self as u64);
    }
}

impl State for f32 {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_f32(*self);
    }
}

impl State for String {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(self);
    }
}

impl State for Entity {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(*self);
    }
}

impl State for Vec2 {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec2(*self);
    }
}

impl State for Vec3 {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(*self);
    }
}

impl State for Vec4 {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec4(*self);
    }
}

impl State for Quat {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_quat(*self);
    }
}

impl State for Transform {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.translation);
        state.feed_quat(self.rotation);
        state.feed_vec3(self.scale);
    }
}

impl State for Mat4 {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_mat4(self);
    }
}

impl<T: State> State for Option<T> {
    fn feed_state(&self, state: &mut StateHasher) {
        match self {
            Some(value) => {
                state.feed_bool(true);
                value.feed_state(state);
            }
            None => state.feed_bool(false),
        }
    }
}

impl<T: State> State for Vec<T> {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.len() as u64);
        for value in self {
            value.feed_state(state);
        }
    }
}

impl<T: State> State for [T] {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.len() as u64);
        for value in self {
            value.feed_state(state);
        }
    }
}

impl<T: State, const N: usize> State for [T; N] {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(N as u64);
        for value in self {
            value.feed_state(state);
        }
    }
}

impl State for () {
    fn feed_state(&self, _state: &mut StateHasher) {}
}

impl<A: State, B: State> State for (A, B) {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
        self.1.feed_state(state);
    }
}

impl<A: State, B: State, C: State> State for (A, B, C) {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
        self.1.feed_state(state);
        self.2.feed_state(state);
    }
}

impl<A: State, B: State, C: State, D: State> State for (A, B, C, D) {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
        self.1.feed_state(state);
        self.2.feed_state(state);
        self.3.feed_state(state);
    }
}

impl State for LocalTransform {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
    }
}

impl State for AuthoredTransform {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
    }
}

impl State for WorldTransform {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
    }
}

impl State for PreviousTransform {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
    }
}

impl State for Hidden {
    fn feed_state(&self, _state: &mut StateHasher) {}
}

impl State for EffectiveHidden {
    fn feed_state(&self, _state: &mut StateHasher) {}
}

impl State for Parent {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.entity());
    }
}

impl State for MorphWeights {
    fn feed_state(&self, state: &mut StateHasher) {
        self.value.feed_state(state);
        state.feed_f32(self.weight);
    }
}

macro_rules! feed_overrides {
    ($($name:ty),* $(,)?) => {
        $(impl State for $name {
            fn feed_state(&self, state: &mut StateHasher) {
                self.value.feed_state(state);
                state.feed_f32(self.weight);
            }
        })*
    };
}

feed_overrides!(
    ColorOverride,
    IntensityOverride,
    RangeOverride,
    SpotInnerOverride,
    SpotOuterOverride,
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;
    use crate::overrides::RangeOverride;
    use dome_math::Vec3;

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn identical_worlds_share_a_digest() {
        let mut first = World::new();
        let mut second = World::new();
        for world in [&mut first, &mut second] {
            let entity = world.spawn();
            world.insert(entity, LocalTransform(Transform::IDENTITY));
            world.insert(entity, MorphWeights::default());
        }
        assert_eq!(digest(&first), digest(&second));
    }

    #[test]
    fn an_empty_entity_changes_the_digest() {
        let mut world = World::new();
        let before = digest(&world);
        let entity = world.spawn();
        assert_ne!(before, digest(&world));
        world.despawn(entity);
        assert_ne!(before, digest(&world));
    }

    #[test]
    fn every_simulation_field_reaches_the_digest() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, LocalTransform(Transform::IDENTITY));
        let before = digest(&world);
        world.insert(
            entity,
            LocalTransform(Transform::from_translation(Vec3::new(1.0, 0.0, 0.0))),
        );
        let moved = digest(&world);
        assert_ne!(before, moved);
        world.insert(
            entity,
            MorphWeights {
                value: [0.5, 0.0, 0.0, 0.0],
                weight: 1.0,
            },
        );
        let morphed = digest(&world);
        assert_ne!(moved, morphed);
        world.insert(entity, Hidden);
        let hidden = digest(&world);
        assert_ne!(morphed, hidden);
        world.insert(
            entity,
            RangeOverride {
                value: 4.0,
                weight: 0.25,
            },
        );
        let overridden = digest(&world);
        assert_ne!(hidden, overridden);
        world.insert(
            entity,
            RangeOverride {
                value: 4.0,
                weight: 0.5,
            },
        );
        assert_ne!(overridden, digest(&world));
        world.insert(
            entity,
            ColorOverride {
                value: Vec3::new(0.5, 0.5, 0.5),
                weight: 1.0,
            },
        );
        assert_ne!(overridden, digest(&world));
    }

    #[test]
    fn column_order_does_not_change_the_digest() {
        let mut first = World::new();
        let a = first.spawn();
        let b = first.spawn();
        first.insert(a, LocalTransform(Transform::IDENTITY));
        first.insert(
            b,
            LocalTransform(Transform::from_translation(Vec3::new(0.0, 2.0, 0.0))),
        );
        let mut second = World::new();
        let a = second.spawn();
        let b = second.spawn();
        second.insert(
            b,
            LocalTransform(Transform::from_translation(Vec3::new(0.0, 2.0, 0.0))),
        );
        second.insert(a, LocalTransform(Transform::IDENTITY));
        assert_eq!(digest(&first), digest(&second));
    }

    #[test]
    fn column_creation_order_does_not_change_the_digest() {
        let mut first = World::new();
        let entity = first.spawn();
        first.insert(entity, LocalTransform(Transform::IDENTITY));
        first.insert(entity, Hidden);
        let mut second = World::new();
        let entity = second.spawn();
        second.insert(entity, Hidden);
        second.insert(entity, LocalTransform(Transform::IDENTITY));
        assert_eq!(digest(&first), digest(&second));
    }
}

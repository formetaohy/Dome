use crate::column::Column;
use crate::component::Component;
use crate::entity::Entity;
use crate::hierarchy::{
    AuthoredTransform, EffectiveHidden, Hidden, LocalTransform, Parent, PreviousTransform,
    WorldTransform,
};
use crate::morph::MorphWeights;
use crate::overrides::{
    AttenuationColorOverride, AttenuationDistanceOverride, BaseColorOverride, ClearcoatOverride,
    ClearcoatRoughnessOverride, ColorOverride, DispersionOverride, EmissiveOverride,
    EmissiveStrengthOverride, IntensityOverride, IorOverride, IridescenceIorOverride,
    IridescenceOverride, IridescenceThicknessMaximumOverride, IridescenceThicknessMinimumOverride,
    MetallicOverride, RangeOverride, RoughnessOverride, SheenColorOverride, SheenRoughnessOverride,
    SpecularColorOverride, SpecularOverride, SpotInnerOverride, SpotOuterOverride,
    ThicknessOverride, TransmissionOverride,
};
use crate::world::World;
use dome_math::{Mat4, Transform, Vec3, Vec4};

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

    pub fn finish(self) -> u64 {
        self.hash
    }
}

trait Feeds {
    fn feed(&self, state: &mut StateHasher);
}

impl Feeds for Transform {
    fn feed(&self, state: &mut StateHasher) {
        state.feed_vec3(self.translation);
        state.feed_vec4(Vec4::new(
            self.rotation.x,
            self.rotation.y,
            self.rotation.z,
            self.rotation.w,
        ));
        state.feed_vec3(self.scale);
    }
}

impl Feeds for Mat4 {
    fn feed(&self, state: &mut StateHasher) {
        for column in self.cols {
            state.feed_vec4(column);
        }
    }
}

impl Feeds for f32 {
    fn feed(&self, state: &mut StateHasher) {
        state.feed_f32(*self);
    }
}

impl Feeds for Vec3 {
    fn feed(&self, state: &mut StateHasher) {
        state.feed_vec3(*self);
    }
}

impl Feeds for Vec4 {
    fn feed(&self, state: &mut StateHasher) {
        state.feed_vec4(*self);
    }
}

impl Feeds for LocalTransform {
    fn feed(&self, state: &mut StateHasher) {
        self.0.feed(state);
    }
}

impl Feeds for AuthoredTransform {
    fn feed(&self, state: &mut StateHasher) {
        self.0.feed(state);
    }
}

impl Feeds for WorldTransform {
    fn feed(&self, state: &mut StateHasher) {
        self.0.feed(state);
    }
}

impl Feeds for PreviousTransform {
    fn feed(&self, state: &mut StateHasher) {
        self.0.feed(state);
    }
}

impl Feeds for MorphWeights {
    fn feed(&self, state: &mut StateHasher) {
        for value in self.value {
            state.feed_f32(value);
        }
        state.feed_f32(self.weight);
    }
}

macro_rules! feed_overrides {
    ($($name:ty),* $(,)?) => {
        $(impl Feeds for $name {
            fn feed(&self, state: &mut StateHasher) {
                self.value.feed(state);
                state.feed_f32(self.weight);
            }
        })*
    };
}

feed_overrides!(
    AttenuationColorOverride,
    AttenuationDistanceOverride,
    BaseColorOverride,
    ClearcoatOverride,
    ClearcoatRoughnessOverride,
    ColorOverride,
    DispersionOverride,
    EmissiveOverride,
    EmissiveStrengthOverride,
    IntensityOverride,
    IorOverride,
    IridescenceIorOverride,
    IridescenceOverride,
    IridescenceThicknessMaximumOverride,
    IridescenceThicknessMinimumOverride,
    MetallicOverride,
    RangeOverride,
    RoughnessOverride,
    SheenColorOverride,
    SheenRoughnessOverride,
    SpecularColorOverride,
    SpecularOverride,
    SpotInnerOverride,
    SpotOuterOverride,
    ThicknessOverride,
    TransmissionOverride,
);

fn feed_column<T: Component + Feeds>(column: Option<&Column<T>>, state: &mut StateHasher) {
    let Some(column) = column else {
        return;
    };
    let mut entries = column.iter().collect::<Vec<_>>();
    entries.sort_unstable_by_key(|(entity, _)| *entity);
    for (entity, value) in entries {
        state.feed_entity(entity);
        value.feed(state);
    }
}

fn feed_presence<T: Component>(column: Option<&Column<T>>, state: &mut StateHasher) {
    let Some(column) = column else {
        return;
    };
    let mut entities = column.entities().collect::<Vec<_>>();
    entities.sort_unstable();
    for entity in entities {
        state.feed_entity(entity);
    }
}

fn feed_parents(world: &World, state: &mut StateHasher) {
    let Some(column) = world.column::<Parent>() else {
        return;
    };
    let mut entries = column
        .iter()
        .map(|(entity, parent)| (entity, parent.entity()))
        .collect::<Vec<_>>();
    entries.sort_unstable_by_key(|(entity, _)| *entity);
    for (entity, parent) in entries {
        state.feed_entity(entity);
        state.feed_entity(parent);
    }
}

impl World {
    pub fn feed_state(&self, state: &mut StateHasher) {
        let entities = self.entities().collect::<Vec<_>>();
        state.feed_u64(entities.len() as u64);
        for entity in entities {
            state.feed_entity(entity);
        }
        state.feed_u64(self.despawn_generation());
        feed_parents(self, state);
        feed_column(self.column::<LocalTransform>(), state);
        feed_column(self.column::<AuthoredTransform>(), state);
        feed_column(self.column::<WorldTransform>(), state);
        feed_column(self.column::<PreviousTransform>(), state);
        feed_presence(self.column::<Hidden>(), state);
        feed_presence(self.column::<EffectiveHidden>(), state);
        feed_column(self.column::<MorphWeights>(), state);
        feed_column(self.column::<AttenuationColorOverride>(), state);
        feed_column(self.column::<AttenuationDistanceOverride>(), state);
        feed_column(self.column::<BaseColorOverride>(), state);
        feed_column(self.column::<ClearcoatOverride>(), state);
        feed_column(self.column::<ClearcoatRoughnessOverride>(), state);
        feed_column(self.column::<ColorOverride>(), state);
        feed_column(self.column::<DispersionOverride>(), state);
        feed_column(self.column::<EmissiveOverride>(), state);
        feed_column(self.column::<EmissiveStrengthOverride>(), state);
        feed_column(self.column::<IntensityOverride>(), state);
        feed_column(self.column::<IorOverride>(), state);
        feed_column(self.column::<IridescenceIorOverride>(), state);
        feed_column(self.column::<IridescenceOverride>(), state);
        feed_column(self.column::<IridescenceThicknessMaximumOverride>(), state);
        feed_column(self.column::<IridescenceThicknessMinimumOverride>(), state);
        feed_column(self.column::<MetallicOverride>(), state);
        feed_column(self.column::<RangeOverride>(), state);
        feed_column(self.column::<RoughnessOverride>(), state);
        feed_column(self.column::<SheenColorOverride>(), state);
        feed_column(self.column::<SheenRoughnessOverride>(), state);
        feed_column(self.column::<SpecularColorOverride>(), state);
        feed_column(self.column::<SpecularOverride>(), state);
        feed_column(self.column::<SpotInnerOverride>(), state);
        feed_column(self.column::<SpotOuterOverride>(), state);
        feed_column(self.column::<ThicknessOverride>(), state);
        feed_column(self.column::<TransmissionOverride>(), state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            EmissiveOverride {
                value: Vec3::new(1.0, 0.5, 0.0),
                weight: 0.25,
            },
        );
        let overridden = digest(&world);
        assert_ne!(hidden, overridden);
        world.insert(
            entity,
            EmissiveOverride {
                value: Vec3::new(1.0, 0.5, 0.0),
                weight: 0.5,
            },
        );
        assert_ne!(overridden, digest(&world));
        world.insert(
            entity,
            BaseColorOverride {
                value: Vec4::new(0.5, 0.5, 0.5, 1.0),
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
}

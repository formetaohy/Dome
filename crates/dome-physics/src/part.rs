use crate::collider::Collider;
use crate::filter::CollisionFilter;
use crate::shape::Shape;
use crate::solid::Solid;
use crate::state::feed_aabb;
use dome_ecs::Entity;
use dome_ecs::{State, StateHasher};
use dome_math::{Aabb, Quat, Transform, Vec3};

pub(crate) struct Reach {
    pub(crate) solid: Solid,
    pub(crate) aabb: Aabb,
    pub(crate) filter: CollisionFilter,
    pub(crate) sensor: bool,
}

impl Reach {
    pub(crate) fn reaches(&self, other: &Self, margin: Vec3) -> bool {
        self.aabb.min.x - margin.x <= other.aabb.max.x
            && self.aabb.max.x + margin.x >= other.aabb.min.x
            && self.aabb.min.y - margin.y <= other.aabb.max.y
            && self.aabb.max.y + margin.y >= other.aabb.min.y
            && self.aabb.min.z - margin.z <= other.aabb.max.z
            && self.aabb.max.z + margin.z >= other.aabb.min.z
    }
}

pub(crate) struct Part {
    pub entity: Entity,
    pub collider: Collider,
    pub shape: Shape,
    pub offset: Vec3,
    pub rotation: Quat,
    pub relative: Transform,
}

impl Part {
    pub(crate) fn new(
        entity: Entity,
        collider: Collider,
        relative: Transform,
        root_scale: Vec3,
    ) -> Self {
        let scale = root_scale * relative.scale;
        for held in [root_scale, scale] {
            let tolerance = 1e-4 * held.x.abs().max(held.y.abs()).max(held.z.abs());
            assert!(
                held.x > 0.0
                    && (held.x - held.y).abs() <= tolerance
                    && (held.x - held.z).abs() <= tolerance,
                "the collider of entity {} shrinks its body unevenly",
                entity.index(),
            );
        }
        let center = relative
            .rotation
            .rotate_vec3(relative.scale * collider.center());
        let offset = (relative.translation + center) * root_scale;
        Self {
            entity,
            shape: collider.shape().scaled(scale.x),
            collider,
            offset,
            rotation: relative.rotation,
            relative,
        }
    }

    pub(crate) fn world_position(&self, position: Vec3, rotation: Quat) -> Vec3 {
        position + rotation.rotate_vec3(self.offset)
    }

    pub(crate) fn world_rotation(&self, rotation: Quat) -> Quat {
        rotation * self.rotation
    }

    pub(crate) fn aabb(&self, position: Vec3, rotation: Quat) -> Aabb {
        self.shape.aabb(
            self.world_position(position, rotation),
            self.world_rotation(rotation),
        )
    }

    pub(crate) fn solid(&self, position: Vec3, rotation: Quat) -> Solid {
        Solid::new(
            self.world_position(position, rotation),
            self.world_rotation(rotation),
            self.shape.clone(),
        )
    }

    pub(crate) fn reach(&self, position: Vec3, rotation: Quat) -> Reach {
        Reach {
            solid: self.solid(position, rotation),
            aabb: self.aabb(position, rotation),
            filter: self.collider.filter(),
            sensor: self.collider.is_sensor(),
        }
    }
}

impl State for Reach {
    fn feed_state(&self, state: &mut StateHasher) {
        self.solid.feed_state(state);
        feed_aabb(self.aabb, state);
        self.filter.feed_state(state);
        state.feed_bool(self.sensor);
    }
}

impl State for Part {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.entity);
        self.collider.feed_state(state);
        self.shape.feed_state(state);
        state.feed_vec3(self.offset);
        state.feed_quat(self.rotation);
        self.relative.feed_state(state);
    }
}

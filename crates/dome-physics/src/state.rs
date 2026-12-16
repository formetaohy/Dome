use crate::{Character, Collider, Collisions, Gravity, Joint, RigidBody, Shape};
use dome_ecs::{State, StateHasher};
use dome_math::{Aabb, Mat3, Quat, Vec3};

pub(crate) fn feed_mat3(value: Mat3, state: &mut StateHasher) {
    for column in value.cols {
        state.feed_vec3(column);
    }
}

pub(crate) fn feed_aabb(value: Aabb, state: &mut StateHasher) {
    state.feed_vec3(value.min);
    state.feed_vec3(value.max);
}

pub(crate) fn feed_pose(position: Vec3, rotation: Quat, state: &mut StateHasher) {
    state.feed_vec3(position);
    state.feed_quat(rotation);
}

impl State for Gravity {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.acceleration());
    }
}

impl State for Shape {
    fn feed_state(&self, state: &mut StateHasher) {
        match self {
            Self::Sphere { radius } => {
                state.feed_u32(0);
                state.feed_f32(*radius);
            }
            Self::Cuboid { half_extents } => {
                state.feed_u32(1);
                state.feed_vec3(*half_extents);
            }
            Self::Capsule {
                radius,
                half_height,
            } => {
                state.feed_u32(2);
                state.feed_f32(*radius);
                state.feed_f32(*half_height);
            }
            Self::Mesh { mesh, scale } => {
                state.feed_u32(3);
                state.feed_u64(mesh.triangle_count() as u64);
                state.feed_f32(*scale);
                let bounds = mesh.bounds();
                state.feed_vec3(bounds.min);
                state.feed_vec3(bounds.max);
            }
        }
    }
}

impl State for RigidBody {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(self.kind.name());
        state.feed_f32(self.mass);
        state.feed_f32(self.gravity_scale);
        state.feed_f32(self.linear_damping);
        state.feed_f32(self.angular_damping);
        state.feed_vec3(self.linear_velocity);
        state.feed_vec3(self.angular_velocity);
        state.feed_vec3(self.force);
        state.feed_vec3(self.torque);
        state.feed_bool(self.can_sleep);
        state.feed_bool(self.sleeping);
        state.feed_f32(self.sleep_time);
    }
}

impl State for Collider {
    fn feed_state(&self, state: &mut StateHasher) {
        self.shape().feed_state(state);
        state.feed_vec3(self.center());
        state.feed_f32(self.friction());
        state.feed_f32(self.rolling_friction());
        state.feed_f32(self.restitution());
        state.feed_bool(self.is_sensor());
        let filter = self.filter();
        state.feed_u32(u32::from(filter.layer()));
        state.feed_u32(u32::from(filter.mask()));
    }
}

impl State for Joint {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(self.kind().name());
        state.feed_entity(self.other());
        state.feed_vec3(self.anchor());
        state.feed_vec3(self.other_anchor());
        state.feed_vec3(self.axis());
        state.feed_vec3(self.other_axis());
        state.feed_quat(self.reference());
        state.feed_f32(self.rest_length());
        state.feed_bool(self.collide());
        for coordinate in crate::Coordinate::ALL {
            match self.limit(coordinate) {
                Some(limit) => {
                    state.feed_bool(true);
                    state.feed_f32(limit.lower());
                    state.feed_f32(limit.upper());
                }
                None => state.feed_bool(false),
            }
            match self.motor(coordinate) {
                Some(motor) => {
                    state.feed_bool(true);
                    state.feed_f32(motor.speed());
                    state.feed_f32(motor.force());
                }
                None => state.feed_bool(false),
            }
        }
        self.cache().feed_state(state);
    }
}

impl State for crate::joint::JointCache {
    fn feed_state(&self, state: &mut StateHasher) {
        for value in self.linear {
            state.feed_f32(value);
        }
        for value in self.angular {
            state.feed_f32(value);
        }
        for drive in self.drives {
            for value in drive.limit {
                state.feed_f32(value);
            }
            state.feed_f32(drive.motor);
            state.feed_f32(drive.value);
        }
    }
}

impl State for crate::JointKind {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(self.name());
    }
}

impl State for crate::Coordinate {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(self.name());
    }
}

impl State for crate::Limit {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_f32(self.lower());
        state.feed_f32(self.upper());
    }
}

impl State for crate::Motor {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_f32(self.speed());
        state.feed_f32(self.force());
    }
}

impl State for Character {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_f32(self.radius());
        state.feed_f32(self.half_height());
        state.feed_f32(self.step_height());
        state.feed_f32(self.max_slope());
        state.feed_f32(self.snap_distance());
        state.feed_vec3(self.velocity());
        state.feed_bool(self.is_grounded());
        state.feed_vec3(self.ground_normal());
    }
}

impl State for crate::CollisionPhase {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(self.name());
    }
}

impl State for crate::CollisionEvent {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.first);
        state.feed_entity(self.second);
        self.phase.feed_state(state);
        state.feed_bool(self.sensor);
    }
}

impl State for crate::touch::Touch {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.first());
        state.feed_entity(self.second());
        state.feed_bool(self.senses());
    }
}

impl State for Collisions {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.events().len() as u64);
        for event in self.events() {
            event.feed_state(state);
        }
        state.feed_u64(self.touching().len() as u64);
        for touch in self.touching() {
            touch.feed_state(state);
        }
    }
}

#[cfg(test)]
pub(crate) fn digest_state<T: State>(value: &T) -> u64 {
    let mut state = StateHasher::new();
    value.feed_state(&mut state);
    state.finish()
}

#[cfg(test)]
pub(crate) fn sample_entity() -> dome_ecs::Entity {
    dome_ecs::World::new().spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BodyKind;
    use crate::touch::Touch;
    use dome_ecs::World;
    use dome_math::Transform;

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn rigid_body_state_reaches_the_digest() {
        let mut world = World::new();
        let entity = world.spawn();
        let mut body = RigidBody::new(BodyKind::Dynamic);
        world.insert(entity, body);
        let rest = digest(&world);
        body.set_linear_velocity(Vec3::new(0.0, 1.0, 0.0));
        world.insert(entity, body);
        let moving = digest(&world);
        assert_ne!(rest, moving);
        body.apply_force(Vec3::new(0.0, 0.0, 2.0));
        world.insert(entity, body);
        let forced = digest(&world);
        assert_ne!(moving, forced);
        body.set_sleep_time(0.4);
        world.insert(entity, body);
        let drowsy = digest(&world);
        assert_ne!(forced, drowsy);
        body.set_sleeping(true);
        world.insert(entity, body);
        assert_ne!(drowsy, digest(&world));
    }

    #[test]
    fn character_state_reaches_the_digest() {
        let mut world = World::new();
        let entity = world.spawn();
        let character = Character::new(0.3, 0.6);
        world.insert(entity, character);
        let still = digest(&world);
        let mut held = character;
        held.set_velocity(Vec3::new(1.0, 0.0, 0.0));
        world.insert(entity, held);
        assert_ne!(still, digest(&world));
    }

    #[test]
    fn gravity_reaches_the_digest() {
        let mut world = World::new();
        world.insert_resource(Gravity::default());
        let earth = digest(&world);
        world.insert_resource(Gravity::new(Vec3::new(0.0, -3.0, 0.0)));
        assert_ne!(earth, digest(&world));
    }

    #[test]
    fn collision_events_reach_the_digest() {
        let mut world = World::new();
        let a = world.spawn();
        let b = world.spawn();
        let base = digest(&world);
        let mut collisions = Collisions::default();
        collisions.settle(&[Touch::struck((a, b))]);
        world.insert_resource(collisions);
        assert_ne!(base, digest(&world));
    }

    #[test]
    fn collider_state_reaches_the_digest() {
        let mut world = World::new();
        let entity = world.spawn();
        let mut collider = Collider::new(Shape::sphere(0.5));
        world.insert(entity, collider.clone());
        let smooth = digest(&world);
        collider.set_friction(0.9);
        world.insert(entity, collider.clone());
        assert_ne!(smooth, digest(&world));
        collider.set_shape(Shape::cuboid(Vec3::ONE));
        world.insert(entity, collider.clone());
        assert_ne!(smooth, digest(&world));
        collider.set_sensor(true);
        world.insert(entity, collider);
        assert_ne!(smooth, digest(&world));
    }

    #[test]
    fn joint_warm_start_cache_reaches_the_digest() {
        let mut world = World::new();
        let first = world.spawn();
        let second = world.spawn();
        let mut joint = Joint::distance(second, Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 1.0);
        world.insert(first, joint);
        let rest = digest(&world);
        let mut cache = joint.cache();
        cache.linear[0] = 0.5;
        cache.drives[0].value = 0.25;
        joint.set_cache(cache);
        world.insert(first, joint);
        assert_ne!(rest, digest(&world));
    }

    #[test]
    fn simulation_contact_cache_reaches_the_digest() {
        let mut world = World::new();
        let ground = world.spawn();
        world.insert(ground, dome_ecs::LocalTransform(Transform::IDENTITY));
        world.insert(ground, RigidBody::new(crate::BodyKind::Static));
        world.insert(
            ground,
            Collider::new(Shape::cuboid(Vec3::new(10.0, 0.5, 10.0))),
        );
        let ball = world.spawn();
        world.insert(
            ball,
            dome_ecs::LocalTransform(Transform::from_translation(Vec3::new(0.0, 0.6, 0.0))),
        );
        world.insert(ball, RigidBody::new(crate::BodyKind::Dynamic));
        world.insert(ball, Collider::new(Shape::sphere(0.5)));
        crate::step(&mut world, dome_time::Step::from_hz(60.0));
        let cached = digest(&world);
        world.remove_resource::<crate::step::Simulation>();
        assert_ne!(cached, digest(&world));
    }
}

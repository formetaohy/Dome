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
                mesh.feed_state(state);
                state.feed_f32(*scale);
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
    use crate::ALL_LAYERS;
    use crate::BodyKind;
    use crate::CollisionFilter;
    use crate::Limit;
    use crate::Motor;
    use crate::TriangleMesh;
    use crate::touch::Touch;
    use dome_ecs::World;
    use dome_math::Transform;
    use std::sync::Arc;

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    fn assert_field<T: State>(name: &str, mutate: impl FnOnce(&mut T), sample: impl Fn() -> T) {
        let base = sample();
        let before = digest_state(&base);
        let mut held = sample();
        mutate(&mut held);
        assert_ne!(before, digest_state(&held), "{name}");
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
    fn every_rigid_body_field_reaches_the_digest() {
        let sample = || RigidBody::new(BodyKind::Dynamic);
        assert_field("kind", |held| held.set_kind(BodyKind::Kinematic), sample);
        assert_field("mass", |held| held.set_mass(2.0), sample);
        assert_field("gravity_scale", |held| held.set_gravity_scale(0.5), sample);
        assert_field(
            "linear_damping",
            |held| held.set_linear_damping(0.5),
            sample,
        );
        assert_field(
            "angular_damping",
            |held| held.set_angular_damping(0.5),
            sample,
        );
        assert_field(
            "linear_velocity",
            |held| held.set_linear_velocity(Vec3::X),
            sample,
        );
        assert_field(
            "angular_velocity",
            |held| held.set_angular_velocity(Vec3::Y),
            sample,
        );
        assert_field("force", |held| held.apply_force(Vec3::Z), sample);
        assert_field("torque", |held| held.apply_torque(Vec3::X), sample);
        assert_field("can_sleep", |held| held.set_can_sleep(false), sample);
        assert_field("sleeping", |held| held.set_sleeping(true), sample);
        assert_field("sleep_time", |held| held.set_sleep_time(0.25), sample);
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
    fn every_character_field_reaches_the_digest() {
        let sample = || Character::new(0.3, 0.6);
        assert_field("radius", |held| held.set_radius(0.4), sample);
        assert_field("half_height", |held| held.set_half_height(0.7), sample);
        assert_field("step_height", |held| held.set_step_height(0.4), sample);
        assert_field("max_slope", |held| held.set_max_slope(0.5), sample);
        assert_field("snap_distance", |held| held.set_snap_distance(0.2), sample);
        assert_field("velocity", |held| held.set_velocity(Vec3::X), sample);
        assert_field(
            "grounded",
            |held| *held = held.with_ground(true, Vec3::ZERO),
            sample,
        );
        assert_field(
            "ground_normal",
            |held| *held = held.with_ground(false, Vec3::Y),
            sample,
        );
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
    fn every_collider_field_reaches_the_digest() {
        let sample = || Collider::new(Shape::sphere(0.5));
        assert_field(
            "shape",
            |held| held.set_shape(Shape::cuboid(Vec3::ONE)),
            sample,
        );
        assert_field("center", |held| held.set_center(Vec3::X), sample);
        assert_field("friction", |held| held.set_friction(0.9), sample);
        assert_field(
            "rolling_friction",
            |held| held.set_rolling_friction(0.2),
            sample,
        );
        assert_field("restitution", |held| held.set_restitution(0.5), sample);
        assert_field("sensor", |held| held.set_sensor(true), sample);
        assert_field(
            "filter.layer",
            |held| held.set_filter(CollisionFilter::new(1, ALL_LAYERS)),
            sample,
        );
        assert_field(
            "filter.mask",
            |held| held.set_filter(CollisionFilter::new(0, 1)),
            sample,
        );
    }

    #[test]
    fn every_shape_field_reaches_the_digest() {
        let sphere = || Shape::sphere(0.5);
        assert_field("sphere.radius", |held| *held = Shape::sphere(1.0), sphere);
        let cuboid = || Shape::cuboid(Vec3::ONE);
        assert_field(
            "cuboid.half_extents",
            |held| *held = Shape::cuboid(Vec3::splat(2.0)),
            cuboid,
        );
        let capsule = || Shape::capsule(0.5, 1.0);
        assert_field(
            "capsule.radius",
            |held| *held = Shape::capsule(0.75, 1.0),
            capsule,
        );
        assert_field(
            "capsule.half_height",
            |held| *held = Shape::capsule(0.5, 2.0),
            capsule,
        );
        let triangles = Arc::new(TriangleMesh::from_indexed(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[0, 1, 2],
        ));
        let mesh = || Shape::Mesh {
            mesh: Arc::clone(&triangles),
            scale: 1.0,
        };
        assert_field(
            "mesh.scale",
            |held| {
                *held = Shape::Mesh {
                    mesh: Arc::clone(&triangles),
                    scale: 2.0,
                };
            },
            mesh,
        );
        assert_field(
            "mesh.geometry",
            |held| {
                *held = Shape::Mesh {
                    mesh: Arc::new(TriangleMesh::from_indexed(
                        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
                        &[0, 1, 2],
                    )),
                    scale: 1.0,
                }
            },
            mesh,
        );
    }

    #[test]
    fn every_joint_field_reaches_the_digest() {
        let mut world = World::new();
        let other = world.spawn();
        let second = world.spawn();
        let base = || {
            Joint::hinge(
                other,
                Vec3::ZERO,
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::X,
                Vec3::Y,
                Quat::IDENTITY,
                Quat::IDENTITY,
            )
        };
        assert_field(
            "kind",
            |held| {
                *held = Joint::fixed(
                    other,
                    Vec3::ZERO,
                    Vec3::new(0.0, 1.0, 0.0),
                    Quat::IDENTITY,
                    Quat::IDENTITY,
                );
            },
            base,
        );
        assert_field(
            "other",
            |held| {
                *held = Joint::hinge(
                    second,
                    Vec3::ZERO,
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::X,
                    Vec3::Y,
                    Quat::IDENTITY,
                    Quat::IDENTITY,
                );
            },
            base,
        );
        assert_field(
            "anchor",
            |held| {
                *held = Joint::hinge(
                    other,
                    Vec3::X,
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::X,
                    Vec3::Y,
                    Quat::IDENTITY,
                    Quat::IDENTITY,
                );
            },
            base,
        );
        assert_field(
            "other_anchor",
            |held| {
                *held = Joint::hinge(
                    other,
                    Vec3::ZERO,
                    Vec3::Z,
                    Vec3::X,
                    Vec3::Y,
                    Quat::IDENTITY,
                    Quat::IDENTITY,
                );
            },
            base,
        );
        assert_field(
            "axis",
            |held| {
                *held = Joint::hinge(
                    other,
                    Vec3::ZERO,
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::Z,
                    Vec3::Y,
                    Quat::IDENTITY,
                    Quat::IDENTITY,
                );
            },
            base,
        );
        assert_field(
            "other_axis",
            |held| {
                *held = Joint::hinge(
                    other,
                    Vec3::ZERO,
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::X,
                    Vec3::Z,
                    Quat::IDENTITY,
                    Quat::IDENTITY,
                );
            },
            base,
        );
        assert_field(
            "reference",
            |held| {
                *held = Joint::hinge(
                    other,
                    Vec3::ZERO,
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::X,
                    Vec3::Y,
                    Quat::from_axis_angle(Vec3::Y, 0.5),
                    Quat::IDENTITY,
                );
            },
            base,
        );
        let distance = || Joint::distance(other, Vec3::ZERO, Vec3::Y, 1.0);
        assert_field(
            "rest_length",
            |held| *held = Joint::distance(other, Vec3::ZERO, Vec3::Y, 2.0),
            distance,
        );
        assert_field("collide", |held| *held = base().with_collide(true), base);
        assert_field("limit", |held| *held = base().with_limit(-0.5, 0.5), base);
        assert_field(
            "limit.lower",
            |held| *held = base().with_limit(-1.0, 0.5),
            base,
        );
        assert_field(
            "limit.upper",
            |held| *held = base().with_limit(-0.5, 1.0),
            base,
        );
        assert_field("motor", |held| *held = base().with_motor(1.0, 2.0), base);
        assert_field(
            "motor.speed",
            |held| *held = base().with_motor(2.0, 2.0),
            base,
        );
        assert_field(
            "motor.force",
            |held| *held = base().with_motor(1.0, 3.0),
            base,
        );
        assert_field(
            "motor.set_speed",
            |held| {
                *held = base().with_motor(1.0, 2.0);
                held.set_motor_speed(2.0);
            },
            base,
        );
        let spherical = || {
            Joint::spherical(
                other,
                Vec3::ZERO,
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::Y,
                Quat::IDENTITY,
                Quat::IDENTITY,
            )
        };
        assert_field("cone", |held| *held = spherical().with_cone(0.5), spherical);
        assert_field(
            "cone.upper",
            |held| *held = spherical().with_cone(0.75),
            spherical,
        );
        assert_field(
            "spherical.limit",
            |held| *held = spherical().with_limit(-0.5, 0.5),
            spherical,
        );
        let prismatic = || {
            Joint::prismatic(
                other,
                Vec3::ZERO,
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::X,
                Vec3::X,
                Quat::IDENTITY,
                Quat::IDENTITY,
            )
        };
        assert_field(
            "prismatic.limit",
            |held| *held = prismatic().with_limit(-0.5, 0.5),
            prismatic,
        );
        assert_field(
            "prismatic.motor",
            |held| *held = prismatic().with_motor(1.0, 2.0),
            prismatic,
        );
        assert_field(
            "distance.limit",
            |held| *held = distance().with_limit(0.5, 2.0),
            distance,
        );
        assert_field(
            "distance.motor",
            |held| *held = distance().with_motor(1.0, 2.0),
            distance,
        );
    }

    #[test]
    fn every_joint_cache_field_reaches_the_digest() {
        let sample = || crate::joint::JointCache::default();
        for at in 0..crate::joint::AXES {
            assert_field(
                &format!("linear {at}"),
                |held| held.linear[at] = 1.0,
                sample,
            );
            assert_field(
                &format!("angular {at}"),
                |held| held.angular[at] = 1.0,
                sample,
            );
        }
        for at in 0..crate::joint::COORDINATES {
            assert_field(
                &format!("limit.lower {at}"),
                |held| held.drives[at].limit[0] = 1.0,
                sample,
            );
            assert_field(
                &format!("limit.upper {at}"),
                |held| held.drives[at].limit[1] = 1.0,
                sample,
            );
            assert_field(
                &format!("motor {at}"),
                |held| held.drives[at].motor = 1.0,
                sample,
            );
            assert_field(
                &format!("value {at}"),
                |held| held.drives[at].value = 1.0,
                sample,
            );
        }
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
    fn every_joint_kind_and_shape_variant_has_a_distinct_digest() {
        let bodies = [BodyKind::Static, BodyKind::Dynamic, BodyKind::Kinematic]
            .map(|kind| digest_state(&RigidBody::new(kind)));
        assert!(bodies[0] != bodies[1] && bodies[1] != bodies[2] && bodies[0] != bodies[2]);

        let shapes = [
            Shape::sphere(1.0),
            Shape::cuboid(Vec3::ONE),
            Shape::capsule(1.0, 0.0),
            Shape::Mesh {
                mesh: Arc::new(TriangleMesh::from_indexed(
                    &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                    &[0, 1, 2],
                )),
                scale: 1.0,
            },
        ];
        for (at, shape) in shapes.iter().enumerate() {
            for (other, held) in shapes.iter().enumerate().skip(at + 1) {
                assert_ne!(
                    digest_state(shape),
                    digest_state(held),
                    "shape {at} and {other}",
                );
            }
        }

        let mut world = World::new();
        let other = world.spawn();
        let joint = |held: Joint| digest_state(&held);
        let fixed = joint(Joint::fixed(
            other,
            Vec3::ZERO,
            Vec3::Y,
            Quat::IDENTITY,
            Quat::IDENTITY,
        ));
        let spherical = joint(Joint::spherical(
            other,
            Vec3::ZERO,
            Vec3::Y,
            Vec3::X,
            Quat::IDENTITY,
            Quat::IDENTITY,
        ));
        let hinge = joint(Joint::hinge(
            other,
            Vec3::ZERO,
            Vec3::Y,
            Vec3::X,
            Vec3::Y,
            Quat::IDENTITY,
            Quat::IDENTITY,
        ));
        let prismatic = joint(Joint::prismatic(
            other,
            Vec3::ZERO,
            Vec3::Y,
            Vec3::X,
            Vec3::Y,
            Quat::IDENTITY,
            Quat::IDENTITY,
        ));
        let distance = joint(Joint::distance(other, Vec3::ZERO, Vec3::Y, 1.0));
        let kinds = [fixed, spherical, hinge, prismatic, distance];
        for (at, value) in kinds.iter().enumerate() {
            for (other, held) in kinds.iter().enumerate().skip(at + 1) {
                assert_ne!(value, held, "joint kind {at} and {other}");
            }
        }
        let limit = Limit::new(-1.0, 1.0);
        assert_ne!(digest_state(&limit), digest_state(&Limit::new(-2.0, 1.0)));
        assert_ne!(digest_state(&limit), digest_state(&Limit::new(-1.0, 2.0)));
        let motor = Motor::new(1.0, 2.0);
        assert_ne!(digest_state(&motor), digest_state(&Motor::new(2.0, 2.0)));
        assert_ne!(digest_state(&motor), digest_state(&Motor::new(1.0, 3.0)));
        for (at, coordinate) in crate::Coordinate::ALL.into_iter().enumerate() {
            for other in crate::Coordinate::ALL.into_iter().skip(at + 1) {
                assert_ne!(digest_state(&coordinate), digest_state(&other));
            }
        }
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

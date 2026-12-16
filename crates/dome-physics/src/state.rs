use crate::{Character, Collider, Collisions, Gravity, Joint, RigidBody, Shape};
use dome_ecs::{Component, StateHasher, World};
use dome_math::{Quat, Vec3, Vec4};

fn feed_column<T: Component>(
    world: &World,
    state: &mut StateHasher,
    mut feed: impl FnMut(&T, &mut StateHasher),
) {
    let Some(column) = world.column::<T>() else {
        return;
    };
    let mut entries = column.iter().collect::<Vec<_>>();
    entries.sort_unstable_by_key(|(entity, _)| *entity);
    for (entity, value) in entries {
        state.feed_entity(entity);
        feed(value, state);
    }
}

pub fn feed_state(world: &World, state: &mut StateHasher) {
    if let Some(gravity) = world.resource::<Gravity>() {
        state.feed_vec3(gravity.acceleration());
    }
    feed_column::<RigidBody>(world, state, |body, state| {
        state.feed_text(body.kind.name());
        state.feed_f32(body.mass);
        state.feed_f32(body.gravity_scale);
        state.feed_f32(body.linear_damping);
        state.feed_f32(body.angular_damping);
        state.feed_vec3(body.linear_velocity);
        state.feed_vec3(body.angular_velocity);
        state.feed_vec3(body.force);
        state.feed_vec3(body.torque);
        state.feed_bool(body.can_sleep);
        state.feed_bool(body.sleeping);
        state.feed_f32(body.sleep_time);
    });
    feed_column::<Collider>(world, state, |collider, state| {
        feed_shape(&collider.shape(), state);
        state.feed_vec3(collider.center());
        state.feed_f32(collider.friction());
        state.feed_f32(collider.rolling_friction());
        state.feed_f32(collider.restitution());
        state.feed_bool(collider.is_sensor());
        let filter = collider.filter();
        state.feed_u32(u32::from(filter.layer()));
        state.feed_u32(u32::from(filter.mask()));
    });
    feed_column::<Joint>(world, state, |joint, state| {
        state.feed_text(joint.kind().name());
        state.feed_entity(joint.other());
        state.feed_vec3(joint.anchor());
        state.feed_vec3(joint.other_anchor());
        state.feed_vec3(joint.axis());
        state.feed_vec3(joint.other_axis());
        feed_quat(joint.reference(), state);
        state.feed_f32(joint.rest_length());
        state.feed_bool(joint.collide());
        for coordinate in crate::Coordinate::ALL {
            match joint.limit(coordinate) {
                Some(limit) => {
                    state.feed_bool(true);
                    state.feed_f32(limit.lower());
                    state.feed_f32(limit.upper());
                }
                None => state.feed_bool(false),
            }
            match joint.motor(coordinate) {
                Some(motor) => {
                    state.feed_bool(true);
                    state.feed_f32(motor.speed());
                    state.feed_f32(motor.force());
                }
                None => state.feed_bool(false),
            }
        }
        let cache = joint.cache();
        for value in cache.linear {
            state.feed_f32(value);
        }
        for value in cache.angular {
            state.feed_f32(value);
        }
        for drive in cache.drives {
            for value in drive.limit {
                state.feed_f32(value);
            }
            state.feed_f32(drive.motor);
            state.feed_f32(drive.value);
        }
    });
    feed_column::<Character>(world, state, |character, state| {
        state.feed_f32(character.radius());
        state.feed_f32(character.half_height());
        state.feed_f32(character.step_height());
        state.feed_f32(character.max_slope());
        state.feed_f32(character.snap_distance());
        state.feed_vec3(character.velocity());
        state.feed_bool(character.is_grounded());
        state.feed_vec3(character.ground_normal());
    });
    if let Some(collisions) = world.resource::<Collisions>() {
        for event in collisions.events() {
            state.feed_entity(event.first);
            state.feed_entity(event.second);
            state.feed_text(event.phase.name());
            state.feed_bool(event.sensor);
        }
        for touch in collisions.touching() {
            state.feed_entity(touch.first());
            state.feed_entity(touch.second());
            state.feed_bool(touch.senses());
        }
    }
    if let Some(simulation) = world.resource::<crate::step::Simulation>() {
        simulation.feed_state(state);
    }
}

pub(crate) fn feed_shape(shape: &Shape, state: &mut StateHasher) {
    match shape {
        Shape::Sphere { radius } => {
            state.feed_u32(0);
            state.feed_f32(*radius);
        }
        Shape::Cuboid { half_extents } => {
            state.feed_u32(1);
            state.feed_vec3(*half_extents);
        }
        Shape::Capsule {
            radius,
            half_height,
        } => {
            state.feed_u32(2);
            state.feed_f32(*radius);
            state.feed_f32(*half_height);
        }
        Shape::Mesh { mesh, scale } => {
            state.feed_u32(3);
            state.feed_u64(mesh.triangle_count() as u64);
            state.feed_f32(*scale);
            let bounds = mesh.bounds();
            state.feed_vec3(bounds.min);
            state.feed_vec3(bounds.max);
        }
    }
}

pub(crate) fn feed_quat(rotation: Quat, state: &mut StateHasher) {
    state.feed_vec4(Vec4::new(rotation.x, rotation.y, rotation.z, rotation.w));
}

pub(crate) fn feed_pose(position: Vec3, rotation: Quat, state: &mut StateHasher) {
    state.feed_vec3(position);
    feed_quat(rotation, state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BodyKind;
    use crate::touch::Touch;
    use dome_math::{Transform, Vec3};

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        feed_state(world, &mut state);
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

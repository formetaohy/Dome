use crate::{Character, Collisions, Gravity, RigidBody};
use dome_ecs::{Component, StateHasher, World};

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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BodyKind;
    use crate::touch::Touch;
    use dome_math::Vec3;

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
}

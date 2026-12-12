use crate::AnimationMachine;
use dome_ecs::{Entity, LocalTransform, MorphWeights, World};
use dome_math::Transform;

pub fn apply(world: &mut World, machine: &mut AnimationMachine) {
    let transforms: Vec<(Entity, Transform)> = machine.pose(world).to_vec();
    let weights: Vec<(Entity, [f32; 4])> = machine.posed_weights().to_vec();
    let cleared: Vec<Entity> = machine.cleared_weights().to_vec();
    for (target, transform) in transforms {
        let held = LocalTransform(transform);
        if world.get::<LocalTransform>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for (target, values) in weights {
        let held = MorphWeights(values);
        if world.get::<MorphWeights>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared {
        world.remove::<MorphWeights>(target);
    }
}

pub fn advance(world: &mut World, step: dome_time::Step) {
    let delta = step.seconds();
    let Some(mut machines) = world.detach_column::<AnimationMachine>() else {
        return;
    };
    for (_, mut machine) in machines.iter_mut() {
        let stepped = machine.advance(delta);
        if machine.stale() || stepped {
            apply(world, &mut machine);
        }
    }
    world.attach_column(machines);
}

pub fn settle(world: &mut World) {
    let Some(mut machines) = world.detach_column::<AnimationMachine>() else {
        return;
    };
    for (_, mut machine) in machines.iter_mut() {
        apply(world, &mut machine);
    }
    world.attach_column(machines);
}

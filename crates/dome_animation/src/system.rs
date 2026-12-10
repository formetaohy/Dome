use crate::AnimationMachine;
use dome_ecs::{LocalTransform, World};

pub fn apply(world: &mut World, machine: &mut AnimationMachine) {
    for &(target, transform) in machine.pose(world) {
        let held = LocalTransform(transform);
        if world.get::<LocalTransform>(target) != Some(&held) {
            world.insert(target, held);
        }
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

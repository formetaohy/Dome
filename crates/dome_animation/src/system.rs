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

pub fn advance(world: &mut World, delta: f32) {
    assert!(delta.is_finite(), "an animation delta of {delta} is finite");
    let Some(mut machines) = world.detach_column::<AnimationMachine>() else {
        return;
    };
    for (_, machine) in machines.iter_mut() {
        if machine.advance(delta) {
            apply(world, machine);
        }
    }
    world.attach_column(machines);
}

pub fn settle(world: &mut World) {
    let Some(mut machines) = world.detach_column::<AnimationMachine>() else {
        return;
    };
    for (_, machine) in machines.iter_mut() {
        apply(world, machine);
    }
    world.attach_column(machines);
}

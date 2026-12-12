use crate::Joint;
use crate::body::Body;
use crate::link::JointBodies;
use dome_ecs::{EffectiveHidden, Entity, World};

pub(crate) fn joints(world: &mut World, joints: &mut Vec<(Entity, Joint)>) {
    joints.clear();
    joints.extend(
        world
            .iter::<Joint>()
            .map(|(entity, joint)| (entity, *joint)),
    );
    joints.sort_by_key(|(entity, _)| (entity.index(), entity.generation()));
    for (entity, joint) in joints.iter() {
        assert!(
            joint.other() != *entity,
            "the joint of entity {} joins itself",
            entity.index(),
        );
        if !world.is_alive(joint.other()) {
            world.remove::<Joint>(*entity);
        }
    }
    joints.retain(|(entity, _)| world.contains::<Joint>(*entity));
    joints.retain(|(entity, joint)| {
        !world.contains::<EffectiveHidden>(*entity)
            && !world.contains::<EffectiveHidden>(joint.other())
    });
}

pub(crate) fn drive(bodies: &mut [Body], joints: &[JointBodies], driven: &mut Vec<bool>) {
    driven.clear();
    driven.resize(bodies.len(), false);
    for (_, joint, first, second) in joints {
        if !joint.driven() {
            continue;
        }
        driven[*first] = true;
        driven[*second] = true;
        bodies[*first].wake();
        bodies[*second].wake();
    }
}

pub(crate) fn adjacent_joints(
    count: usize,
    joints: &[JointBodies],
    adjacency: &mut Vec<Vec<usize>>,
) {
    clear(count, adjacency);
    for (_, _, first, second) in joints {
        adjacency[*first].push(*second);
        adjacency[*second].push(*first);
    }
}

pub(crate) fn adjacent_links(
    count: usize,
    links: &[(usize, usize)],
    adjacency: &mut Vec<Vec<usize>>,
) {
    clear(count, adjacency);
    for (first, second) in links {
        adjacency[*first].push(*second);
        adjacency[*second].push(*first);
    }
}

pub(crate) fn propagate(bodies: &mut [Body], adjacency: &[Vec<usize>], pending: &mut Vec<usize>) {
    pending.clear();
    pending.extend(
        bodies
            .iter()
            .enumerate()
            .filter(|(_, body)| body.moving())
            .map(|(index, _)| index),
    );
    while let Some(at) = pending.pop() {
        for next in &adjacency[at] {
            if bodies[*next].sleeping() {
                bodies[*next].wake();
                pending.push(*next);
            }
        }
    }
}

fn clear(count: usize, adjacency: &mut Vec<Vec<usize>>) {
    adjacency.resize_with(count, Vec::new);
    for held in adjacency.iter_mut() {
        held.clear();
    }
}

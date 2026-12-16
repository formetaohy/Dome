use crate::{Entity, LocalTransform, Parent, PreviousTransform, World, WorldTransform};
use dome_math::Mat4;

pub fn children(world: &World, entity: Entity) -> &[Entity] {
    world.tree.children(entity)
}

pub fn pose(world: &World, entity: Entity, phase: f32) -> Option<Mat4> {
    assert!(
        phase.is_finite() && (0.0..=1.0).contains(&phase),
        "an entity poses at {phase} outside the span of its fixed step",
    );
    let current = world.get::<WorldTransform>(entity)?.0;
    if phase >= 1.0 {
        return Some(current);
    }
    Some(match world.get::<PreviousTransform>(entity) {
        Some(previous) => Mat4::interpolate(previous.0, current, phase),
        None => current,
    })
}

pub fn set_parent(world: &mut World, child: Entity, parent: Entity) {
    assert!(
        world.is_alive(child) && world.is_alive(parent),
        "a parent joins two live entities",
    );
    assert!(child != parent, "entity {} parents itself", child.index(),);
    assert!(
        world.contains::<LocalTransform>(parent),
        "the parent of entity {} holds entity {}, which holds no local transform",
        child.index(),
        parent.index(),
    );
    assert!(
        world.contains::<LocalTransform>(child),
        "the child of entity {} holds no local transform",
        child.index(),
    );
    let mut ancestor = Some(parent);
    let mut steps = 0;
    while let Some(held) = ancestor {
        assert!(
            held != child,
            "the hierarchy closes the parent chain of entity {} into a cycle",
            child.index(),
        );
        steps += 1;
        assert!(
            steps <= world.len(),
            "the node of entity {} closes its parent chain into a cycle",
            child.index(),
        );
        ancestor = world.get::<Parent>(held).map(Parent::entity);
    }
    let previous = world.get::<Parent>(child).map(Parent::entity);
    if previous == Some(parent) {
        return;
    }
    if let Some(previous) = previous {
        world.tree.detach(child, previous);
    }
    world.tree.attach(child, parent);
    world.store(child, Parent::new(parent));
    world.reposition(child);
}

pub fn clear_parent(world: &mut World, child: Entity) -> bool {
    let Some(previous) = world.get::<Parent>(child).map(Parent::entity) else {
        return false;
    };
    world.tree.detach(child, previous);
    world.drop_component::<Parent>(child);
    world.reposition(child);
    true
}

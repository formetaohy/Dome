use crate::{EffectiveHidden, Entity, Hidden, LocalTransform, Parent, World, WorldTransform};
use dome_math::Mat4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviousTransform(pub Mat4);

#[derive(Default)]
pub(crate) struct Propagation {
    dirty: Vec<Entity>,
    pending: Vec<Entity>,
    roots: Vec<(u32, Entity)>,
    marked: Vec<Option<(Entity, u64)>>,
    stamped: Vec<Option<(Entity, u64)>>,
    epoch: u64,
    all: bool,
    snap: bool,
    spread: Vec<(Entity, Mat4, bool)>,
    changed: Vec<Entity>,
    changed_slots: Vec<Option<(Entity, u64)>>,
    changed_epoch: u64,
    local_since: u64,
    incoming: Vec<Entity>,
    incoming_slots: Vec<Option<(Entity, u64)>>,
    incoming_epoch: u64,
}

pub fn access() -> crate::Access {
    crate::Access::new()
        .read_component::<LocalTransform>()
        .read_component::<Parent>()
        .read_component::<Hidden>()
        .write_component::<WorldTransform>()
        .write_component::<EffectiveHidden>()
        .write_component::<PreviousTransform>()
        .write_world()
}

pub fn propagate(world: &mut World) {
    let mut held = open(world);
    held.sync_local(world);
    held.snap = true;
    held.mark_all();
    held.run(world);
    world.propagation = close(held, world);
}

pub fn propagate_step(world: &mut World) {
    let mut held = open(world);
    held.sync_local(world);
    held.snap = false;
    held.run(world);
    world.propagation = close(held, world);
}

pub fn propagate_from(world: &mut World, entity: Entity) {
    assert!(
        world.is_alive(entity),
        "a propagated entity is alive before its subtree moves",
    );
    let mut held = open(world);
    held.sync_local(world);
    held.snap = false;
    held.mark(entity);
    held.run(world);
    world.propagation = close(held, world);
}

pub fn capture(world: &mut World) {
    let mut held = std::mem::take(&mut world.propagation);
    held.changed_epoch = held.changed_epoch.wrapping_add(1);
    world.publish_previous(&held.changed);
    held.changed.clear();
    world.propagation = held;
}

fn open(world: &mut World) -> Propagation {
    let mut held = std::mem::take(&mut world.propagation);
    let mut seed = Propagation::default();
    std::mem::swap(&mut seed.changed, &mut held.incoming);
    std::mem::swap(&mut seed.changed_slots, &mut held.incoming_slots);
    seed.changed_epoch = held.incoming_epoch;
    world.propagation = seed;
    held
}

fn close(mut held: Propagation, world: &mut World) -> Propagation {
    let mut fresh = std::mem::take(&mut world.propagation);
    held.dirty.append(&mut fresh.dirty);
    held.all |= fresh.all;
    for entity in fresh.changed.drain(..) {
        held.note_changed(entity);
    }
    held.incoming = fresh.changed;
    held.incoming_slots = fresh.changed_slots;
    held.incoming_epoch = fresh.changed_epoch.wrapping_add(1);
    held
}

impl Propagation {
    fn sync_local(&mut self, world: &World) {
        for (entity, _) in world.changed_since::<LocalTransform>(self.local_since) {
            self.dirty.push(entity);
        }
        self.local_since = world.generation::<LocalTransform>();
    }

    pub(crate) fn mark(&mut self, entity: Entity) {
        self.dirty.push(entity);
    }

    pub(crate) fn mark_all(&mut self) {
        self.all = true;
    }

    pub(crate) fn note_changed(&mut self, entity: Entity) {
        let index = entity.index() as usize;
        if self.changed_slots.len() <= index {
            self.changed_slots.resize(index + 1, None);
        }
        let stamp = Some((entity, self.changed_epoch));
        if self.changed_slots[index] == stamp {
            return;
        }
        self.changed_slots[index] = stamp;
        self.changed.push(entity);
    }

    fn run(&mut self, world: &mut World) {
        let all = std::mem::take(&mut self.all);
        if !all && self.dirty.is_empty() {
            return;
        }
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        self.roots.clear();
        if all {
            self.dirty.clear();
            for (entity, _) in world.iter::<LocalTransform>() {
                match world.get::<Parent>(entity) {
                    Some(parent) => assert!(
                        world.contains::<LocalTransform>(parent.entity()),
                        "the hierarchy parents entity {} to entity {}, which holds no local transform",
                        entity.index(),
                        parent.entity().index(),
                    ),
                    None => self.roots.push((0, entity)),
                }
            }
        } else {
            std::mem::swap(&mut self.dirty, &mut self.pending);
            for at in 0..self.pending.len() {
                let entity = self.pending[at];
                if world.contains::<LocalTransform>(entity) {
                    self.set_mark(entity, epoch);
                }
            }
            for at in 0..self.pending.len() {
                let entity = self.pending[at];
                if !world.contains::<LocalTransform>(entity) {
                    continue;
                }
                let root = self.root_of(world, entity, epoch);
                self.roots.push((self.depth(world, root), root));
            }
            self.pending.clear();
        }
        self.roots.sort_unstable();
        for at in 0..self.roots.len() {
            let (_, entity) = self.roots[at];
            let world_transform = local_root(world, entity);
            let hidden = hidden_root(world, entity);
            self.spread(world, entity, world_transform, hidden);
        }
        self.roots.clear();
    }

    fn depth(&self, world: &World, entity: Entity) -> u32 {
        let mut depth = 0;
        let mut ancestor = world.get::<Parent>(entity).map(Parent::entity);
        while let Some(held) = ancestor {
            depth += 1;
            assert!(
                depth as usize <= world.len(),
                "the hierarchy closes the parent chain of entity {} into a cycle",
                entity.index(),
            );
            ancestor = world.get::<Parent>(held).map(Parent::entity);
        }
        depth
    }

    fn root_of(&self, world: &World, entity: Entity, epoch: u64) -> Entity {
        let mut root = entity;
        let mut steps = 0;
        while let Some(parent) = world.get::<Parent>(root) {
            let held = parent.entity();
            if !self.marked(held, epoch) {
                break;
            }
            root = held;
            steps += 1;
            assert!(
                steps <= world.len(),
                "the hierarchy closes the parent chain of entity {} into a cycle",
                entity.index(),
            );
        }
        root
    }

    fn spread(&mut self, world: &mut World, root: Entity, world_transform: Mat4, hidden: bool) {
        let epoch = self.epoch;
        self.spread.push((root, world_transform, hidden));
        while let Some((entity, held, inherited)) = self.spread.pop() {
            if self.stamped(entity, epoch) {
                continue;
            }
            self.stamp(entity, epoch);
            let hidden = inherited || world.contains::<Hidden>(entity);
            let world_changed = world.get::<WorldTransform>(entity) != Some(&WorldTransform(held));
            let hidden_changed = hidden != world.contains::<EffectiveHidden>(entity);
            let previous_needed = (self.snap || !world.contains::<PreviousTransform>(entity))
                && world.get::<PreviousTransform>(entity) != Some(&PreviousTransform(held));
            if hidden {
                if !world.contains::<EffectiveHidden>(entity) {
                    world.insert(entity, EffectiveHidden);
                }
            } else if world.contains::<EffectiveHidden>(entity) {
                world.remove::<EffectiveHidden>(entity);
            }
            if previous_needed {
                world.insert(entity, PreviousTransform(held));
            }
            if world_changed {
                world.insert(entity, WorldTransform(held));
            }
            let changed = world_changed || hidden_changed || previous_needed;
            for child in world.tree.children(entity) {
                if self.stamped(*child, epoch) {
                    continue;
                }
                if !changed && !self.marked(*child, epoch) {
                    continue;
                }
                let local = world.get::<LocalTransform>(*child).unwrap_or_else(|| {
                    panic!(
                        "the node of entity {} holds no local transform",
                        child.index(),
                    )
                });
                self.spread.push((*child, held * local.0.matrix(), hidden));
            }
        }
    }

    pub(crate) fn feed_state(&self, world: &World, state: &mut crate::StateHasher) {
        let mut dirty = self
            .dirty
            .iter()
            .copied()
            .filter(|entity| world.contains::<LocalTransform>(*entity))
            .collect::<Vec<_>>();
        dirty.sort_unstable();
        dirty.dedup();
        state.feed_u64(dirty.len() as u64);
        for entity in dirty {
            state.feed_entity(entity);
        }
        let mut changed = self
            .changed
            .iter()
            .copied()
            .filter(|entity| world.contains::<WorldTransform>(*entity))
            .collect::<Vec<_>>();
        changed.sort_unstable();
        changed.dedup();
        state.feed_u64(changed.len() as u64);
        for entity in changed {
            state.feed_entity(entity);
        }
        state.feed_bool(self.all);
        state.feed_bool(self.snap);
        state.feed_u64(self.local_since);
    }

    fn marked(&self, entity: Entity, epoch: u64) -> bool {
        self.marked
            .get(entity.index() as usize)
            .is_some_and(|held| *held == Some((entity, epoch)))
    }

    fn set_mark(&mut self, entity: Entity, epoch: u64) {
        let index = entity.index() as usize;
        if self.marked.len() <= index {
            self.marked.resize(index + 1, None);
        }
        self.marked[index] = Some((entity, epoch));
    }

    fn stamped(&self, entity: Entity, epoch: u64) -> bool {
        self.stamped
            .get(entity.index() as usize)
            .is_some_and(|held| *held == Some((entity, epoch)))
    }

    fn stamp(&mut self, entity: Entity, epoch: u64) {
        let index = entity.index() as usize;
        if self.stamped.len() <= index {
            self.stamped.resize(index + 1, None);
        }
        self.stamped[index] = Some((entity, epoch));
    }
}

fn local_root(world: &World, entity: Entity) -> Mat4 {
    let local = world.get::<LocalTransform>(entity).unwrap_or_else(|| {
        panic!(
            "the node of entity {} holds no local transform",
            entity.index(),
        )
    });
    match world.get::<Parent>(entity) {
        Some(parent) => {
            let held = parent.entity();
            let frame = world
                .get::<WorldTransform>(held)
                .map(|held| held.0)
                .unwrap_or_else(|| {
                    let ancestral = world.get::<LocalTransform>(held).unwrap_or_else(|| {
                        panic!(
                            "the node of entity {} holds no local transform",
                            held.index(),
                        )
                    });
                    match world.get::<Parent>(held) {
                        Some(ancestor) => {
                            local_root(world, ancestor.entity()) * ancestral.0.matrix()
                        }
                        None => ancestral.0.matrix(),
                    }
                });
            frame * local.0.matrix()
        }
        None => local.0.matrix(),
    }
}

fn hidden_root(world: &World, entity: Entity) -> bool {
    let mut held = entity;
    let mut steps = 0;
    loop {
        if world.contains::<Hidden>(held) {
            return true;
        }
        match world.get::<Parent>(held) {
            Some(parent) => {
                held = parent.entity();
                steps += 1;
                assert!(
                    steps <= world.len(),
                    "the hierarchy closes the parent chain of entity {} into a cycle",
                    entity.index(),
                );
            }
            None => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{World, clear_parent, set_parent};
    use dome_math::{Transform, Vec3};

    fn digest(world: &World) -> u64 {
        let mut state = crate::StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    fn node(world: &mut World, x: f32) -> Entity {
        let entity = world.spawn();
        world.insert(
            entity,
            LocalTransform(Transform::from_translation(Vec3::new(x, 0.0, 0.0))),
        );
        entity
    }

    fn subtree(world: &mut World) -> (Entity, Entity, Entity) {
        let root = node(world, 0.0);
        let child = node(world, 1.0);
        let grandchild = node(world, 2.0);
        set_parent(world, child, root);
        set_parent(world, grandchild, child);
        (root, child, grandchild)
    }

    #[test]
    fn hidden_root_hides_its_subtree() {
        let mut world = World::new();
        let (root, child, grandchild) = subtree(&mut world);
        let other = node(&mut world, 9.0);
        world.insert(root, Hidden);
        propagate(&mut world);
        assert!(world.contains::<EffectiveHidden>(root));
        assert!(world.contains::<EffectiveHidden>(child));
        assert!(world.contains::<EffectiveHidden>(grandchild));
        assert!(!world.contains::<EffectiveHidden>(other));
    }

    #[test]
    fn hiding_after_propagation_marks_only_that_step() {
        let mut world = World::new();
        let (root, child, grandchild) = subtree(&mut world);
        propagate(&mut world);
        assert!(!world.contains::<EffectiveHidden>(child));
        world.insert(root, Hidden);
        propagate_step(&mut world);
        assert!(world.contains::<EffectiveHidden>(root));
        assert!(world.contains::<EffectiveHidden>(child));
        assert!(world.contains::<EffectiveHidden>(grandchild));
    }

    #[test]
    fn unhiding_clears_the_subtree() {
        let mut world = World::new();
        let (root, child, grandchild) = subtree(&mut world);
        world.insert(root, Hidden);
        propagate(&mut world);
        world.remove::<Hidden>(root);
        propagate_step(&mut world);
        assert!(!world.contains::<EffectiveHidden>(root));
        assert!(!world.contains::<EffectiveHidden>(child));
        assert!(!world.contains::<EffectiveHidden>(grandchild));
    }

    #[test]
    fn propagation_state_fields_reach_the_digest() {
        let sample = || {
            let mut world = World::new();
            let root = node(&mut world, 0.0);
            let child = node(&mut world, 1.0);
            set_parent(&mut world, child, root);
            propagate_step(&mut world);
            (world, root, child)
        };
        let (base, root, child) = sample();
        let rest = digest(&base);
        let (mut held, _, _) = sample();
        held.propagation.dirty.push(child);
        assert_ne!(rest, digest(&held), "dirty");
        let (mut held, _, _) = sample();
        held.propagation.all = true;
        assert_ne!(rest, digest(&held), "all");
        let (mut held, _, _) = sample();
        held.propagation.snap = true;
        assert_ne!(rest, digest(&held), "snap");
        let (mut held, _, _) = sample();
        held.propagation.changed.clear();
        assert_ne!(rest, digest(&held), "changed");
        let (mut held, _, _) = sample();
        held.propagation.local_since += 1;
        assert_ne!(rest, digest(&held), "local_since");
        let (mut held, _, _) = sample();
        held.propagation.epoch += 1;
        held.propagation.marked.push(Some((root, 0)));
        held.propagation.stamped.push(Some((root, 0)));
        held.propagation.changed_epoch += 1;
        assert_eq!(rest, digest(&held));
    }

    #[test]
    fn capture_publishes_previous_for_moved_nodes_only() {
        use crate::pose;
        let mut world = World::new();
        let (root, child, grandchild) = subtree(&mut world);
        let other = node(&mut world, 9.0);
        propagate(&mut world);
        capture(&mut world);
        world.insert(
            root,
            LocalTransform(Transform::from_translation(Vec3::new(10.0, 0.0, 0.0))),
        );
        propagate_step(&mut world);
        assert_eq!(
            world
                .get::<WorldTransform>(child)
                .map(|held| held.0.translation().x),
            Some(11.0)
        );
        assert_eq!(
            pose(&world, child, 0.0).map(|held| held.translation().x),
            Some(1.0)
        );
        capture(&mut world);
        assert_eq!(
            pose(&world, child, 0.0).map(|held| held.translation().x),
            Some(11.0)
        );
        assert_eq!(
            pose(&world, grandchild, 0.0).map(|held| held.translation().x),
            Some(13.0)
        );
        assert_eq!(
            pose(&world, other, 0.0).map(|held| held.translation().x),
            Some(9.0)
        );
        world.insert(
            grandchild,
            LocalTransform(Transform::from_translation(Vec3::new(5.0, 0.0, 0.0))),
        );
        propagate_step(&mut world);
        capture(&mut world);
        assert_eq!(
            pose(&world, grandchild, 0.0).map(|held| held.translation().x),
            Some(16.0)
        );
        assert_eq!(
            pose(&world, child, 0.0).map(|held| held.translation().x),
            Some(11.0)
        );
    }

    #[test]
    fn reparenting_out_of_a_hidden_subtree_clears_the_child() {
        let mut world = World::new();
        let (root, child, grandchild) = subtree(&mut world);
        world.insert(root, Hidden);
        propagate(&mut world);
        clear_parent(&mut world, child);
        propagate_step(&mut world);
        assert!(world.contains::<EffectiveHidden>(root));
        assert!(!world.contains::<EffectiveHidden>(child));
        assert!(!world.contains::<EffectiveHidden>(grandchild));
    }
}

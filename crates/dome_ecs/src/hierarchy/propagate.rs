use crate::{Entity, LocalTransform, Parent, World, WorldTransform};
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
    spread: Vec<(Entity, Mat4)>,
}

pub fn propagate(world: &mut World) {
    world.flush_marks();
    let mut held = std::mem::take(&mut world.propagation);
    held.snap = true;
    held.mark_all();
    held.run(world);
    merge(&mut held, world);
    world.propagation = held;
}

pub fn propagate_step(world: &mut World) {
    world.flush_marks();
    let mut held = std::mem::take(&mut world.propagation);
    held.snap = false;
    held.run(world);
    merge(&mut held, world);
    world.propagation = held;
}

pub fn propagate_from(world: &mut World, entity: Entity) {
    assert!(
        world.is_alive(entity),
        "a propagated entity is alive before its subtree moves",
    );
    world.flush_marks();
    let mut held = std::mem::take(&mut world.propagation);
    held.snap = false;
    held.mark(entity);
    held.run(world);
    merge(&mut held, world);
    world.propagation = held;
}

pub fn capture(world: &mut World) {
    world.publish_previous();
}

fn merge(held: &mut Propagation, world: &mut World) {
    let mut fresh = std::mem::take(&mut world.propagation);
    held.dirty.append(&mut fresh.dirty);
    held.all |= fresh.all;
}

impl Propagation {
    pub(crate) fn mark(&mut self, entity: Entity) {
        self.dirty.push(entity);
    }

    pub(crate) fn mark_all(&mut self) {
        self.all = true;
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
            self.spread(world, entity, world_transform);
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

    fn spread(&mut self, world: &mut World, root: Entity, world_transform: Mat4) {
        let epoch = self.epoch;
        self.spread.push((root, world_transform));
        while let Some((entity, held)) = self.spread.pop() {
            if self.stamped(entity, epoch) {
                continue;
            }
            self.stamp(entity, epoch);
            if (self.snap || !world.contains::<PreviousTransform>(entity))
                && world.get::<PreviousTransform>(entity) != Some(&PreviousTransform(held))
            {
                world.insert(entity, PreviousTransform(held));
            }
            if world.get::<WorldTransform>(entity) != Some(&WorldTransform(held)) {
                world.insert(entity, WorldTransform(held));
            }
            for child in world.tree.children(entity) {
                if self.stamped(*child, epoch) {
                    continue;
                }
                let local = world.get::<LocalTransform>(*child).unwrap_or_else(|| {
                    panic!(
                        "the node of entity {} holds no local transform",
                        child.index(),
                    )
                });
                self.spread.push((*child, held * local.0.matrix()));
            }
        }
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

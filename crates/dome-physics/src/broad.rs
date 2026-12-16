use crate::Collider;
use crate::state::feed_aabb;
use crate::tree::Tree;
use dome_ecs::{Access, Component, State, StateHasher, World, WorldView};
use dome_ecs::{EffectiveHidden, Entity, Hidden, LocalTransform, WorldTransform};
use dome_math::{Aabb, Vec3};

const VACANT: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Slot {
    generation: u64,
    handle: u32,
}

struct Leaf {
    entity: Entity,
    aabb: Aabb,
    node: usize,
}

pub(crate) struct Broad {
    leaves: Vec<Option<Leaf>>,
    free: Vec<u32>,
    slots: Vec<Slot>,
    tree: Tree,
    drained: Vec<Entity>,
    shared: Vec<Entity>,
    stamps: Vec<Option<(u64, u64)>>,
    epoch: u64,
    found: Vec<u32>,
    hits: Vec<(u32, f32)>,
    stack: Vec<usize>,
    scanned: bool,
    collider_since: u64,
    transform_since: u64,
    local_since: u64,
    hidden_since: u64,
    effective_hidden_since: u64,
}

impl Default for Broad {
    fn default() -> Self {
        Self {
            leaves: Vec::new(),
            free: Vec::new(),
            slots: Vec::new(),
            tree: Tree::new(),
            drained: Vec::new(),
            shared: Vec::new(),
            stamps: Vec::new(),
            epoch: 0,
            found: Vec::new(),
            hits: Vec::new(),
            stack: Vec::new(),
            scanned: false,
            collider_since: 0,
            transform_since: 0,
            local_since: 0,
            hidden_since: 0,
            effective_hidden_since: 0,
        }
    }
}

impl Broad {
    pub(crate) fn sync(&mut self, world: &mut WorldView) {
        let mut order = std::mem::take(&mut self.drained);
        order.clear();
        let mut rebuild = !self.scanned;
        if !rebuild {
            if !collect::<Collider>(world, self.collider_since, &mut order) {
                rebuild = true;
            }
            if !collect::<WorldTransform>(world, self.transform_since, &mut order) {
                rebuild = true;
            }
            if !collect::<LocalTransform>(world, self.local_since, &mut order) {
                rebuild = true;
            }
            if !collect::<Hidden>(world, self.hidden_since, &mut order) {
                rebuild = true;
            }
            if !collect::<EffectiveHidden>(world, self.effective_hidden_since, &mut order) {
                rebuild = true;
            }
        }
        if rebuild {
            self.scanned = true;
            self.leaves.clear();
            self.free.clear();
            self.slots.clear();
            self.tree = Tree::new();
            self.shared.clear();
            self.stamps.clear();
            order.extend(world.iter::<Collider>().map(|(entity, _)| entity));
        }
        self.collider_since = world.generation::<Collider>();
        self.transform_since = world.generation::<WorldTransform>();
        self.local_since = world.generation::<LocalTransform>();
        self.hidden_since = world.generation::<Hidden>();
        self.effective_hidden_since = world.generation::<EffectiveHidden>();
        order.sort_unstable();
        order.dedup();
        self.epoch = self.epoch.wrapping_add(1);
        for entity in order.iter().copied() {
            self.share(entity);
            self.upsert(world, entity);
        }
        self.drained = order;
    }

    pub(crate) fn shared(&self) -> &[Entity] {
        &self.shared
    }

    pub(crate) fn release(&mut self) {
        self.shared.clear();
    }

    pub(crate) fn handle(&self, entity: Entity) -> Option<u32> {
        let slot = self.slots.get(entity.index() as usize)?;
        (slot.generation == entity.generation() && slot.handle != VACANT).then_some(slot.handle)
    }

    pub(crate) fn sweep(&mut self, handle: u32, aabb: Aabb) -> bool {
        let at = handle as usize;
        let Some(mut node) = self.leaves[at].as_ref().map(|leaf| leaf.node) else {
            return false;
        };
        if !self.tree.refresh(&mut node, handle, aabb) {
            return false;
        }
        let leaf = self.leaves[at]
            .as_mut()
            .expect("a swept proxy names the collider it sweeps");
        leaf.node = node;
        true
    }

    pub(crate) fn overlap(&mut self, aabb: Aabb, out: &mut Vec<Entity>) {
        out.clear();
        let mut found = std::mem::take(&mut self.found);
        let mut stack = std::mem::take(&mut self.stack);
        self.tree.query(aabb, &mut found, &mut stack);
        for handle in found.drain(..) {
            out.push(self.entity(handle));
        }
        found.clear();
        self.found = found;
        self.stack = stack;
    }

    pub(crate) fn ray(
        &mut self,
        origin: Vec3,
        direction: Vec3,
        reach: f32,
        out: &mut Vec<(Entity, f32)>,
    ) {
        out.clear();
        let mut found = std::mem::take(&mut self.hits);
        let mut stack = std::mem::take(&mut self.stack);
        self.tree
            .ray(origin, direction, reach, &mut found, &mut stack);
        out.extend(
            found
                .drain(..)
                .map(|(handle, distance)| (self.entity(handle), distance)),
        );
        out.sort_unstable_by(|left, right| {
            left.1
                .total_cmp(&right.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        self.hits = found;
        self.stack = stack;
    }

    fn entity(&self, handle: u32) -> Entity {
        self.leaves[handle as usize]
            .as_ref()
            .expect("a tree leaf names the collider it holds")
            .entity
    }

    fn share(&mut self, entity: Entity) {
        let index = entity.index() as usize;
        if self.stamps.len() <= index {
            self.stamps.resize(index + 1, None);
        }
        let stamp = Some((entity.generation(), self.epoch));
        if self.stamps[index] == stamp {
            return;
        }
        self.stamps[index] = stamp;
        self.shared.push(entity);
    }

    pub(crate) fn upsert(&mut self, world: &WorldView, entity: Entity) {
        let held = self.handle(entity);
        let Some(collider) = world
            .get::<Collider>(entity)
            .filter(|_| world.is_alive(entity) && !world.contains::<EffectiveHidden>(entity))
        else {
            if let Some(handle) = held {
                self.remove(handle);
            }
            return;
        };
        let (center, turn, scale) = crate::cast::pose(world, entity, collider);
        let aabb = collider.shape().scaled(scale).aabb(center, turn);
        match held {
            Some(handle) => {
                let at = handle as usize;
                let leaf = self.leaves[at]
                    .as_mut()
                    .expect("an indexed collider holds the leaf it names");
                if leaf.aabb == aabb {
                    return;
                }
                leaf.aabb = aabb;
                let mut node = leaf.node;
                if self.tree.refresh(&mut node, handle, aabb) {
                    let leaf = self.leaves[at]
                        .as_mut()
                        .expect("a refreshed collider holds the leaf it names");
                    leaf.node = node;
                }
            }
            None => {
                let handle = match self.free.pop() {
                    Some(handle) => handle,
                    None => {
                        self.leaves.push(None);
                        self.leaves.len() as u32 - 1
                    }
                };
                let node = self.tree.insert(aabb, handle);
                self.leaves[handle as usize] = Some(Leaf { entity, aabb, node });
                self.write(entity, handle);
            }
        }
    }

    fn remove(&mut self, handle: u32) {
        let at = handle as usize;
        let Some(leaf) = self.leaves[at].take() else {
            return;
        };
        self.tree.remove(leaf.node);
        let slot = leaf.entity.index() as usize;
        if self
            .slots
            .get(slot)
            .is_some_and(|held| held.handle == handle)
        {
            self.slots[slot].handle = VACANT;
        }
        self.free.push(handle);
    }

    fn write(&mut self, entity: Entity, handle: u32) {
        let index = entity.index() as usize;
        if self.slots.len() <= index {
            self.slots.resize(
                index + 1,
                Slot {
                    generation: 0,
                    handle: VACANT,
                },
            );
        }
        self.slots[index] = Slot {
            generation: entity.generation(),
            handle,
        };
    }
}

fn collect<T: Component>(world: &WorldView, since: u64, order: &mut Vec<Entity>) -> bool {
    for (entity, _) in world.changed_since::<T>(since) {
        order.push(entity);
    }
    let removed = world.removed_since::<T>(since);
    let complete = removed.complete();
    order.extend(removed);
    complete
}

pub(crate) fn with_broad<T>(world: &mut World, run: impl FnOnce(&mut Broad) -> T) -> T {
    let mut broad = world.remove_resource::<Broad>().unwrap_or_default();
    let out = world.with_view(Access::exclusive(), |view| {
        broad.sync(view);
        run(&mut broad)
    });
    world.insert_resource(broad);
    out
}

pub(crate) fn take(world: &mut WorldView) -> Broad {
    let mut broad = {
        let held = world
            .resource_mut::<Broad>()
            .expect("a prepared physics world holds its broad phase");
        std::mem::take(&mut *held)
    };
    broad.sync(world);
    broad
}

pub(crate) fn give(world: &mut WorldView, mut broad: Broad) {
    broad.sync(world);
    let held = world
        .resource_mut::<Broad>()
        .expect("a stepped physics world keeps its broad phase");
    *held = broad;
}

impl State for Slot {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.generation);
        state.feed_u32(self.handle);
    }
}

impl State for Leaf {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.entity);
        feed_aabb(self.aabb, state);
        state.feed_u64(self.node as u64);
    }
}

impl State for Broad {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.leaves.len() as u64);
        for leaf in &self.leaves {
            leaf.feed_state(state);
        }
        self.free.as_slice().feed_state(state);
        state.feed_u64(self.slots.len() as u64);
        for slot in &self.slots {
            slot.feed_state(state);
        }
        self.tree.feed_state(state);
        self.drained.feed_state(state);
        self.shared.feed_state(state);
        self.stamps.feed_state(state);
        state.feed_u64(self.epoch);
        self.found.feed_state(state);
        self.hits.feed_state(state);
        self.stack.as_slice().feed_state(state);
        state.feed_bool(self.scanned);
        state.feed_u64(self.collider_since);
        state.feed_u64(self.transform_since);
        state.feed_u64(self.local_since);
        state.feed_u64(self.hidden_since);
        state.feed_u64(self.effective_hidden_since);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{digest_state, sample_entity};
    use crate::step::state_tests::fixture;
    use crate::tree::Tree;

    fn assert_effect(name: &str, mutate: impl FnOnce(&mut Broad)) {
        let (mut world, _) = fixture();
        let mut broad = world
            .remove_resource::<Broad>()
            .expect("a stepped world keeps its broad phase");
        let before = digest_state(&broad);
        mutate(&mut broad);
        assert_ne!(before, digest_state(&broad), "{name}");
    }

    #[test]
    fn every_broad_cache_field_reaches_the_digest() {
        assert_effect("leaves", |broad| {
            broad.leaves.push(None);
        });
        assert_effect("free", |broad| {
            broad.free.push(0);
        });
        assert_effect("slots", |broad| {
            broad.slots.push(Slot {
                generation: 7,
                handle: VACANT,
            });
        });
        assert_effect("tree", |broad| {
            broad.tree = Tree::new();
        });
        assert_effect("drained", |broad| {
            broad.drained.push(sample_entity());
        });
        assert_effect("shared", |broad| {
            broad.shared.push(sample_entity());
        });
        assert_effect("stamps", |broad| {
            broad.stamps.push(None);
        });
        assert_effect("epoch", |broad| {
            broad.epoch = broad.epoch.wrapping_add(1);
        });
        assert_effect("found", |broad| {
            broad.found.push(0);
        });
        assert_effect("hits", |broad| {
            broad.hits.push((0, 1.0));
        });
        assert_effect("stack", |broad| {
            broad.stack.push(0);
        });
        assert_effect("scanned", |broad| {
            broad.scanned = !broad.scanned;
        });
        assert_effect("collider_since", |broad| {
            broad.collider_since = broad.collider_since.wrapping_add(1);
        });
        assert_effect("transform_since", |broad| {
            broad.transform_since = broad.transform_since.wrapping_add(1);
        });
        assert_effect("local_since", |broad| {
            broad.local_since = broad.local_since.wrapping_add(1);
        });
        assert_effect("hidden_since", |broad| {
            broad.hidden_since = broad.hidden_since.wrapping_add(1);
        });
        assert_effect("effective_hidden_since", |broad| {
            broad.effective_hidden_since = broad.effective_hidden_since.wrapping_add(1);
        });
    }

    #[test]
    fn broad_slot_and_leaf_fields_reach_the_digest() {
        let slot = Slot {
            generation: 1,
            handle: 2,
        };
        let before = digest_state(&slot);
        assert_ne!(
            before,
            digest_state(&Slot {
                generation: 2,
                ..slot
            })
        );
        assert_ne!(before, digest_state(&Slot { handle: 3, ..slot }));

        let entity = sample_entity();
        let aabb = Aabb::new(Vec3::ZERO, Vec3::ONE);
        let mut world = dome_ecs::World::new();
        world.spawn();
        let other = world.spawn();
        let leaf = Leaf {
            entity,
            aabb,
            node: 4,
        };
        let before = digest_state(&leaf);
        assert_ne!(
            before,
            digest_state(&Leaf {
                entity: other,
                ..leaf
            })
        );
        assert_ne!(
            before,
            digest_state(&Leaf {
                aabb: Aabb::new(Vec3::ZERO, Vec3::splat(2.0)),
                ..leaf
            })
        );
        assert_ne!(before, digest_state(&Leaf { node: 5, ..leaf }));
    }
}

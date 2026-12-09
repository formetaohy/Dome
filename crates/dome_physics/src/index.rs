use crate::tree::Tree;
use crate::{Collider, CollisionFilter};
use dome_ecs::{Entity, World, children};
use dome_math::{Aabb, Vec3};

const VACANT: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Slot {
    generation: u32,
    dense: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) entity: Entity,
    pub(crate) filter: CollisionFilter,
    pub(crate) sensor: bool,
    aabb: Aabb,
    leaf: usize,
}

pub(crate) struct Index {
    entries: Vec<Entry>,
    slots: Vec<Slot>,
    tree: Tree,
    mutations: Vec<Entity>,
    subtree: Vec<Entity>,
    visited: Vec<Option<(u32, u64)>>,
    epoch: u64,
    found: Vec<u32>,
    hits: Vec<(u32, f32)>,
    stack: Vec<usize>,
    scanned: bool,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            slots: Vec::new(),
            tree: Tree::new(),
            mutations: Vec::new(),
            subtree: Vec::new(),
            visited: Vec::new(),
            epoch: 0,
            found: Vec::new(),
            hits: Vec::new(),
            stack: Vec::new(),
            scanned: false,
        }
    }
}

impl Index {
    fn dense(&self, entity: Entity) -> Option<usize> {
        let slot = self.slots.get(entity.index() as usize)?;
        (slot.generation == entity.generation() && slot.dense != VACANT)
            .then_some(slot.dense as usize)
    }

    fn sync(&mut self, world: &World) {
        if !self.scanned {
            self.scanned = true;
            for (entity, _) in world.iter::<Collider>() {
                self.upsert(world, entity);
            }
            return;
        }
        let mut mutations = std::mem::take(&mut self.mutations);
        mutations.sort_unstable();
        mutations.dedup();
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        for entity in mutations.drain(..) {
            self.upsert_subtree(world, entity, epoch);
        }
        self.mutations = mutations;
    }

    fn upsert_subtree(&mut self, world: &World, root: Entity, epoch: u64) {
        let mut subtree = std::mem::take(&mut self.subtree);
        subtree.push(root);
        while let Some(entity) = subtree.pop() {
            if self.seen(entity, epoch) {
                continue;
            }
            self.upsert(world, entity);
            subtree.extend(children(world, entity).iter().copied());
        }
        self.subtree = subtree;
    }

    fn seen(&mut self, entity: Entity, epoch: u64) -> bool {
        let slot = entity.index() as usize;
        if self.visited.len() <= slot {
            self.visited.resize(slot + 1, None);
        }
        let stamp = Some((entity.generation(), epoch));
        let seen = self.visited[slot] == stamp;
        self.visited[slot] = stamp;
        seen
    }

    fn upsert(&mut self, world: &World, entity: Entity) {
        let dense = self.dense(entity);
        let Some(collider) = world.get::<Collider>(entity) else {
            if let Some(dense) = dense {
                self.remove_entry(dense);
            }
            return;
        };
        let (center, turn, scale) = crate::cast::pose(world, entity, collider);
        let aabb = collider.shape().scaled(scale).aabb(center, turn);
        let filter = collider.filter();
        let sensor = collider.is_sensor();
        match dense {
            Some(dense) => {
                let entry = &mut self.entries[dense];
                entry.filter = filter;
                entry.sensor = sensor;
                if entry.aabb == aabb {
                    return;
                }
                entry.aabb = aabb;
                let mut leaf = entry.leaf;
                self.tree.refresh(&mut leaf, dense as u32, aabb);
                self.entries[dense].leaf = leaf;
            }
            None => {
                let dense = self.entries.len();
                let leaf = self.tree.insert(aabb, dense as u32);
                self.entries.push(Entry {
                    entity,
                    filter,
                    sensor,
                    aabb,
                    leaf,
                });
                let slot = entity.index() as usize;
                if self.slots.len() <= slot {
                    self.slots.resize(
                        slot + 1,
                        Slot {
                            generation: 0,
                            dense: VACANT,
                        },
                    );
                }
                self.slots[slot] = Slot {
                    generation: entity.generation(),
                    dense: dense as u32,
                };
            }
        }
    }

    fn remove_entry(&mut self, dense: usize) {
        let leaf = self.entries[dense].leaf;
        self.tree.remove(leaf);
        let slot = self.entries[dense].entity.index() as usize;
        self.slots[slot].dense = VACANT;
        self.entries.swap_remove(dense);
        if let Some(moved) = self.entries.get(dense) {
            let slot = moved.entity.index() as usize;
            self.slots[slot].dense = dense as u32;
            self.tree.reindex(moved.leaf, dense as u32);
        }
    }

    pub(crate) fn overlap(&mut self, aabb: Aabb, out: &mut Vec<Entity>) {
        out.clear();
        let mut found = std::mem::take(&mut self.found);
        let mut stack = std::mem::take(&mut self.stack);
        self.tree.query(aabb, &mut found, &mut stack);
        for dense in found.drain(..) {
            out.push(self.entries[dense as usize].entity);
        }
        out.sort_unstable();
        self.found = found;
        self.stack = stack;
    }

    pub(crate) fn ray(&mut self, origin: Vec3, direction: Vec3, reach: f32) -> Vec<(Entity, f32)> {
        let mut found = std::mem::take(&mut self.hits);
        let mut stack = std::mem::take(&mut self.stack);
        self.tree
            .ray(origin, direction, reach, &mut found, &mut stack);
        let mut hits: Vec<(Entity, f32)> = found
            .drain(..)
            .map(|(dense, distance)| (self.entries[dense as usize].entity, distance))
            .collect();
        hits.sort_unstable_by(|left, right| {
            left.1
                .total_cmp(&right.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        self.hits = found;
        self.stack = stack;
        hits
    }
}

pub(crate) fn indexed(world: &mut World) -> Index {
    dome_ecs::propagate_step(world);
    let mut index = world.remove_resource::<Index>().unwrap_or_default();
    world.mutations(&mut index.mutations);
    index.sync(world);
    index
}

pub(crate) fn restore(world: &mut World, index: Index) {
    world.insert_resource(index);
}

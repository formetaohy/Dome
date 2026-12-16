use crate::adjacency::{Adjacency, Pairs};
use crate::body::{Body, under_body};
use crate::broad::Broad;
use crate::marks::Marks;
use crate::{Collider, Joint, RigidBody};
use dome_ecs::{EffectiveHidden, Entity, Parent, WorldView};
use dome_ecs::{State, StateHasher};
use dome_math::{Aabb, Vec3};

const VACANT: u32 = u32::MAX;
const FAT: f32 = 0.04;
#[cfg(debug_assertions)]
const AUDIT: usize = 16;

#[derive(Clone, Copy)]
struct Slot {
    generation: u64,
    body: u32,
}

pub(crate) struct Table {
    bodies: Vec<Body>,
    slots: Vec<Slot>,
    partners: Adjacency,
    active: Vec<bool>,
    dirty: Vec<bool>,
    dirty_set: Vec<Entity>,
    wandering: Vec<bool>,
    requery: Vec<bool>,
    dead: Vec<u32>,
    found: Vec<Entity>,
    stale: Vec<Entity>,
    rewritten: Vec<Entity>,
    rebuilt: Vec<Entity>,
    joint_ends: Marks,
    touched: Vec<Entity>,
    stamps: Vec<Option<(u64, u64)>>,
    epoch: u64,
    scanned: bool,
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

impl Table {
    pub(crate) fn new() -> Self {
        Self {
            bodies: Vec::new(),
            slots: Vec::new(),
            partners: Adjacency::default(),
            active: Vec::new(),
            dirty: Vec::new(),
            dirty_set: Vec::new(),
            wandering: Vec::new(),
            requery: Vec::new(),
            dead: Vec::new(),
            found: Vec::new(),
            stale: Vec::new(),
            rewritten: Vec::new(),
            rebuilt: Vec::new(),
            joint_ends: Marks::default(),
            touched: Vec::new(),
            stamps: Vec::new(),
            epoch: 0,
            scanned: false,
        }
    }

    pub(crate) fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    pub(crate) fn bodies_mut(&mut self) -> &mut [Body] {
        &mut self.bodies
    }

    pub(crate) fn rewritten(&self) -> &[Entity] {
        &self.rewritten
    }

    pub(crate) fn rewritten_body(&self, entity: Entity) -> bool {
        self.index(entity)
            .is_some_and(|at| self.rewritten.contains(&self.bodies[at].entity))
    }

    pub(crate) fn rebuilt(&self) -> &[Entity] {
        &self.rebuilt
    }

    pub(crate) fn index(&self, entity: Entity) -> Option<usize> {
        let slot = self.slots.get(entity.index() as usize)?;
        (slot.generation == entity.generation() && slot.body != VACANT)
            .then_some(slot.body as usize)
    }

    pub(crate) fn sync(
        &mut self,
        world: &WorldView,
        broad: &mut Broad,
        joints: &[(Entity, Joint)],
        changed_ends: &[Entity],
        delta: f32,
    ) {
        self.rewritten.clear();
        self.rebuilt.clear();
        self.mark_joint_ends(joints);
        self.collect(world, broad, changed_ends);
        for index in 0..self.touched.len() {
            let entity = self.touched[index];
            if let Some(at) = self.index(entity)
                && !self.alive(at, world)
            {
                self.drop_body(at, broad);
            }
        }
        for index in 0..self.touched.len() {
            self.discover(world, self.touched[index], broad);
        }
        for index in 0..self.touched.len() {
            if let Some(at) = self.index(self.touched[index])
                && !self.dirty[at]
            {
                self.dirty[at] = true;
                let entity = self.bodies[at].entity;
                self.dirty_set.push(entity);
            }
        }
        let mut pending = std::mem::take(&mut self.dirty_set);
        for &entity in pending.iter() {
            if let Some(at) = self.index(entity)
                && self.dirty[at]
            {
                self.dirty[at] = false;
                self.refresh(at, world, delta, broad);
            }
        }
        pending.clear();
        self.dirty_set = pending;
    }

    fn collect(&mut self, world: &WorldView, broad: &mut Broad, changed_ends: &[Entity]) {
        self.touched.clear();
        self.epoch = self.epoch.wrapping_add(1);
        for entity in broad.shared().iter().copied() {
            self.touch(entity);
        }
        broad.release();
        if !self.scanned {
            self.scanned = true;
            for (entity, _) in world.iter::<RigidBody>() {
                self.touch(entity);
            }
            for (entity, _) in world.iter::<Collider>() {
                self.touch(entity);
            }
        }
        for &entity in changed_ends {
            self.touch(entity);
        }
    }

    fn touch(&mut self, entity: Entity) {
        let index = entity.index() as usize;
        if self.stamps.len() <= index {
            self.stamps.resize(index + 1, None);
        }
        let stamp = Some((entity.generation(), self.epoch));
        if self.stamps[index] == stamp {
            return;
        }
        self.stamps[index] = stamp;
        self.touched.push(entity);
    }

    fn mark_joint_ends(&mut self, joints: &[(Entity, Joint)]) {
        self.joint_ends.begin();
        for (entity, held) in joints {
            self.joint_ends.mark(*entity);
            self.joint_ends.mark(held.other());
        }
    }

    fn alive(&self, at: usize, world: &WorldView) -> bool {
        let entity = self.bodies[at].entity;
        world.is_alive(entity)
            && !world.contains::<EffectiveHidden>(entity)
            && (self.bodies[at].root_held(world) || self.joint_ends.contains(entity))
    }

    fn discover(&mut self, world: &WorldView, entity: Entity, broad: &mut Broad) {
        if !world.is_alive(entity) || world.contains::<EffectiveHidden>(entity) {
            return;
        }
        if world.contains::<RigidBody>(entity) {
            match self.index(entity) {
                Some(at) => assert!(
                    self.bodies[at].entity == entity,
                    "the body of entity {} sits under another body",
                    entity.index(),
                ),
                None => {
                    assert!(
                        !under_body(world, entity),
                        "the body of entity {} sits under another body",
                        entity.index(),
                    );
                    if let Some(body) = Body::assemble(world, entity) {
                        self.push(body);
                    }
                }
            }
        }
        if !world.contains::<Collider>(entity) || self.index(entity).is_some() {
            return;
        }
        let root = root_of(world, entity);
        match self.index(root) {
            Some(at) => {
                self.rebuild(at, world, broad);
            }
            None => {
                if let Some(body) = Body::assemble(world, root) {
                    self.push(body);
                }
            }
        }
    }

    fn push(&mut self, body: Body) {
        let entity = body.entity;
        self.bodies.push(body);
        self.partners.push();
        self.active.push(false);
        self.dirty.push(true);
        self.wandering.push(true);
        self.requery.push(false);
        self.dirty_set.push(entity);
        let at = self.bodies.len() - 1;
        self.link(at);
    }

    fn drop_body(&mut self, at: usize, broad: &mut Broad) {
        self.bodies[at].refresh_reaches();
        let covered = self.bodies[at].aabb();
        if let Some(covered) = covered {
            self.wake_neighbours(covered, at, broad);
        }
        self.unlink(at);
        self.partners.drop_body(at);
        self.bodies.swap_remove(at);
        self.active.swap_remove(at);
        self.dirty.swap_remove(at);
        self.wandering.swap_remove(at);
        self.requery.swap_remove(at);
        if at != self.bodies.len() {
            self.link(at);
        }
    }

    fn wake_neighbours(&mut self, covered: Aabb, skip: usize, broad: &mut Broad) {
        let mut found = std::mem::take(&mut self.found);
        broad.overlap(covered, &mut found);
        for entity in found.iter().copied() {
            let Some(other) = self.index(entity) else {
                continue;
            };
            if other == skip {
                continue;
            }
            if self.bodies[other].sleeping() {
                self.bodies[other].wake();
            }
            self.requery[other] = true;
        }
        self.found = found;
    }

    fn rebuild(&mut self, at: usize, world: &WorldView, broad: &mut Broad) -> bool {
        let reported = self.bodies[at].swept;
        self.bodies[at].refresh_reaches();
        let moved = self.bodies[at].aabb();
        let mut stale = std::mem::take(&mut self.stale);
        stale.clear();
        stale.extend(self.bodies[at].nodes.iter().map(|node| node.entity));
        self.bodies[at].rebuild(world);
        self.bodies[at].refresh_reaches();
        let rebuilt = self.bodies[at].aabb();
        for entity in &stale {
            if self.bodies[at]
                .nodes
                .iter()
                .any(|node| node.entity == *entity)
            {
                continue;
            }
            self.clear(*entity, at);
        }
        self.link(at);
        self.bodies[at].wake();
        self.stale = stale;
        self.wandering[at] = true;
        let covered = reported
            .into_iter()
            .chain(moved)
            .chain(rebuilt)
            .reduce(Aabb::union);
        if let Some(covered) = covered {
            self.wake_neighbours(covered, at, broad);
        }
        if self.bodies[at].inert() {
            self.drop_body(at, broad);
            return true;
        }
        false
    }

    fn refresh(&mut self, at: usize, world: &WorldView, delta: f32, broad: &mut Broad) -> bool {
        let refresh = self.bodies[at].refresh(world, delta);
        if refresh.rebuilt() {
            self.rebuilt.push(self.bodies[at].entity);
            if self.rebuild(at, world, broad) {
                return true;
            }
        }
        if refresh.rewritten() {
            self.rewritten.push(self.bodies[at].entity);
        }
        false
    }

    fn link(&mut self, at: usize) {
        let root = self.bodies[at].entity;
        for index in 0..self.bodies[at].nodes.len() {
            let entity = self.bodies[at].nodes[index].entity;
            self.write(entity, at);
        }
        self.write(root, at);
    }

    fn unlink(&mut self, at: usize) {
        self.stale.clear();
        for node in 0..self.bodies[at].nodes.len() {
            self.stale.push(self.bodies[at].nodes[node].entity);
        }
        self.stale.push(self.bodies[at].entity);
        for index in 0..self.stale.len() {
            let entity = self.stale[index];
            self.clear(entity, at);
        }
    }

    fn write(&mut self, entity: Entity, at: usize) {
        let index = entity.index() as usize;
        if self.slots.len() <= index {
            self.slots.resize(
                index + 1,
                Slot {
                    generation: 0,
                    body: VACANT,
                },
            );
        }
        self.slots[index] = Slot {
            generation: entity.generation(),
            body: at as u32,
        };
    }

    fn clear(&mut self, entity: Entity, at: usize) {
        let index = entity.index() as usize;
        if let Some(slot) = self.slots.get_mut(index)
            && slot.generation == entity.generation()
            && slot.body == at as u32
        {
            slot.body = VACANT;
        }
    }

    pub(crate) fn advance(&mut self, gravity: Vec3, delta: f32, broad: &mut Broad) {
        for at in 0..self.bodies.len() {
            let wandered = std::mem::replace(&mut self.wandering[at], false);
            let moving = self.bodies[at].moving();
            let was_active = self.active[at];
            if wandered
                || moving
                || self.bodies[at].swept.is_none()
                || !self.bodies[at].reaches_current()
            {
                let swept = self.bodies[at].swept_aabb(gravity, delta);
                if let Some((aabb, travel)) = swept {
                    let margin = Vec3::splat(travel.linear.length() + travel.angular);
                    for index in 0..self.bodies[at].parts.len() {
                        let entity = self.bodies[at].parts[index].entity;
                        let reach = self.bodies[at].reaches()[index].aabb;
                        if let Some(handle) = broad.handle(entity) {
                            broad.sweep(handle, Aabb::new(reach.min - margin, reach.max + margin));
                        }
                    }
                    if wandered || (!was_active && self.bodies[at].moved()) {
                        self.wake_neighbours(aabb, at, broad);
                    }
                }
            } else {
                self.bodies[at].rest();
            }
            let active = self.bodies[at].swept.is_some() && (moving || self.bodies[at].senses());
            if active || was_active {
                self.requery[at] = true;
            }
            self.active[at] = active;
        }
        for at in 0..self.requery.len() {
            if std::mem::replace(&mut self.requery[at], false) {
                self.refresh_pairs(at, broad);
            }
        }
        #[cfg(debug_assertions)]
        self.audit(broad);
    }

    #[cfg(debug_assertions)]
    fn audit(&mut self, broad: &mut Broad) {
        let count = self.bodies.len();
        if count == 0 {
            return;
        }
        let batch = AUDIT.min(count);
        let start = self.epoch as usize % count;
        let mut found = std::mem::take(&mut self.found);
        for step in 0..batch {
            let at = (start + step) % count;
            let Some(swept) = self.bodies[at].swept else {
                continue;
            };
            if !self.active[at] {
                continue;
            }
            broad.overlap(fat(swept), &mut found);
            for entity in found.iter().copied() {
                let Some(other) = self.index(entity) else {
                    continue;
                };
                let Some(other_swept) = self.bodies[other].swept else {
                    continue;
                };
                if other == at || !fat(swept).intersects(other_swept) {
                    continue;
                }
                assert!(
                    self.partners.linked(at, other),
                    "the broad phase loses the pair of bodies {} and {}",
                    self.bodies[at].entity.index(),
                    self.bodies[other].entity.index(),
                );
            }
        }
        self.found = found;
    }

    fn refresh_pairs(&mut self, at: usize, broad: &mut Broad) {
        let mut dead = std::mem::take(&mut self.dead);
        dead.clear();
        for other in self.partners.partners(at) {
            if !self.live(at, other as usize) {
                dead.push(other);
            }
        }
        for other in dead.drain(..) {
            self.partners.unlink(at, other as usize);
        }
        self.dead = dead;
        let Some(swept) = self.bodies[at].swept else {
            return;
        };
        let mut found = std::mem::take(&mut self.found);
        broad.overlap(fat(swept), &mut found);
        for entity in found.iter().copied() {
            let Some(other) = self.index(entity) else {
                continue;
            };
            if other == at || (!self.active[at] && !self.active[other]) {
                continue;
            }
            self.partners.link(at, other);
        }
        self.found = found;
    }

    fn live(&self, at: usize, other: usize) -> bool {
        if !self.active[at] && !self.active[other] {
            return false;
        }
        match (self.bodies[at].swept, self.bodies[other].swept) {
            (Some(held), Some(other)) => near(held, other),
            _ => false,
        }
    }

    pub(crate) fn pairs(&self) -> Pairs<'_> {
        self.partners.pairs()
    }

    pub(crate) fn partners(&self, at: usize) -> impl Iterator<Item = u32> + '_ {
        self.partners.partners(at)
    }

    pub(crate) fn wake(&mut self, at: usize) {
        self.bodies[at].wake();
        self.active[at] = self.bodies[at].swept.is_some()
            && (self.bodies[at].moving() || self.bodies[at].senses());
    }

    pub(crate) fn relink(&mut self, at: usize, broad: &mut Broad) {
        self.refresh_pairs(at, broad);
    }
}

fn near(held: Aabb, other: Aabb) -> bool {
    fat(held).intersects(fat(other))
}

fn fat(aabb: Aabb) -> Aabb {
    let margin = Vec3::splat(FAT);
    Aabb::new(aabb.min - margin, aabb.max + margin)
}

fn root_of(world: &WorldView, entity: Entity) -> Entity {
    let mut root = entity;
    let mut ancestor = world.get::<Parent>(entity).map(Parent::entity);
    let mut steps = 0;
    while let Some(held) = ancestor {
        steps += 1;
        assert!(
            steps <= world.len(),
            "the node of entity {} closes its hierarchy into a cycle",
            entity.index(),
        );
        if world.contains::<RigidBody>(held)
            || world.contains::<Collider>(held)
            || world.contains::<Joint>(held)
        {
            root = held;
        }
        ancestor = world.get::<Parent>(held).map(Parent::entity);
    }
    root
}

impl State for Slot {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.generation);
        state.feed_u32(self.body);
    }
}

impl State for Table {
    fn feed_state(&self, state: &mut StateHasher) {
        self.bodies.feed_state(state);
        state.feed_u64(self.slots.len() as u64);
        for slot in &self.slots {
            slot.feed_state(state);
        }
        self.partners.feed_state(state);
        self.active.feed_state(state);
        self.dirty.feed_state(state);
        self.dirty_set.feed_state(state);
        self.wandering.feed_state(state);
        self.requery.feed_state(state);
        self.dead.feed_state(state);
        self.found.feed_state(state);
        self.stale.feed_state(state);
        self.rewritten.feed_state(state);
        self.rebuilt.feed_state(state);
        self.joint_ends.feed_state(state);
        self.touched.feed_state(state);
        self.stamps.feed_state(state);
        state.feed_u64(self.epoch);
        state.feed_bool(self.scanned);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::digest_state;
    use crate::step::state_tests::{broad_phase_of, fixture};

    fn digest_table(table: &Table) -> u64 {
        digest_state(table)
    }

    fn assert_effect(name: &str, mutate: impl FnOnce(&mut Table)) {
        let (_, mut simulation) = fixture();
        let before = digest_table(broad_phase_of(&mut simulation).table_ref());
        mutate(broad_phase_of(&mut simulation).table_mut());
        let after = digest_table(broad_phase_of(&mut simulation).table_ref());
        assert_ne!(before, after, "{name}");
    }

    #[test]
    fn every_table_cache_field_reaches_the_digest() {
        assert_effect("bodies", |table| {
            table.bodies[0].position.x += 1.0;
        });
        assert_effect("slots", |table| {
            table.slots.push(Slot {
                generation: 7,
                body: VACANT,
            });
        });
        assert_effect("partners", |table| {
            table.partners.push();
        });
        assert_effect("active", |table| {
            table.active[0] = !table.active[0];
        });
        assert_effect("dirty", |table| {
            table.dirty[0] = !table.dirty[0];
        });
        assert_effect("dirty_set", |table| {
            let entity = table.bodies[0].entity;
            table.dirty_set.push(entity);
        });
        assert_effect("wandering", |table| {
            table.wandering[0] = !table.wandering[0];
        });
        assert_effect("requery", |table| {
            table.requery[0] = !table.requery[0];
        });
        assert_effect("dead", |table| {
            table.dead.push(0);
        });
        assert_effect("found", |table| {
            let entity = table.bodies[0].entity;
            table.found.push(entity);
        });
        assert_effect("stale", |table| {
            let entity = table.bodies[0].entity;
            table.stale.push(entity);
        });
        assert_effect("rewritten", |table| {
            let entity = table.bodies[0].entity;
            table.rewritten.push(entity);
        });
        assert_effect("rebuilt", |table| {
            let entity = table.bodies[0].entity;
            table.rebuilt.push(entity);
        });
        assert_effect("joint_ends", |table| {
            table.joint_ends.begin();
        });
        assert_effect("touched", |table| {
            let entity = table.bodies[0].entity;
            table.touched.push(entity);
        });
        assert_effect("stamps", |table| {
            table.stamps.push(None);
        });
        assert_effect("epoch", |table| {
            table.epoch = table.epoch.wrapping_add(1);
        });
        assert_effect("scanned", |table| {
            table.scanned = !table.scanned;
        });
    }

    #[test]
    fn table_slot_fields_reach_the_digest() {
        let slot = Slot {
            generation: 1,
            body: 2,
        };
        let before = digest_state(&slot);
        assert_ne!(
            before,
            digest_state(&Slot {
                generation: 2,
                ..slot
            })
        );
        assert_ne!(before, digest_state(&Slot { body: 3, ..slot }));
    }
}

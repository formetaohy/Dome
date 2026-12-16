use crate::Joint;
use crate::adjacency::{Adjacency, Pairs};
use crate::body::Body;
use crate::broad::Broad;
use crate::link::JointBodies;
use crate::table::Table;
use dome_ecs::{EffectiveHidden, Entity, WorldView};
use dome_ecs::{State, StateHasher};
use dome_math::Vec3;

#[derive(Default)]
pub(crate) struct BroadPhase {
    table: Table,
    held: Vec<(Entity, Joint)>,
    active: Vec<(Entity, Joint)>,
    joints: Vec<JointBodies>,
    jointed: Adjacency,
    joint_since: u64,
    despawns: u64,
    scanned: bool,
    stream: Vec<Entity>,
    changed_ends: Vec<Entity>,
}

impl BroadPhase {
    pub(crate) fn sync(&mut self, world: &mut WorldView, tree: &mut Broad, delta: f32) {
        tree.sync(world);
        let mut stream = std::mem::take(&mut self.stream);
        stream.clear();
        let removed = world.removed_since::<Joint>(self.joint_since);
        let rebuild = !self.scanned || !removed.complete();
        if !rebuild {
            for (entity, _) in world.changed_since::<Joint>(self.joint_since) {
                stream.push(entity);
            }
            stream.extend(removed);
        }
        let despawns = world.despawn_generation();
        if rebuild {
            self.scanned = true;
            self.held.clear();
            self.held.extend(
                world
                    .iter::<Joint>()
                    .map(|(entity, joint)| (entity, *joint)),
            );
            self.held
                .sort_by_key(|(entity, _)| (entity.index(), entity.generation()));
            let mut dead: Vec<Entity> = Vec::new();
            for (entity, joint) in &self.held {
                assert!(
                    joint.other() != *entity,
                    "the joint of entity {} joins itself",
                    entity.index(),
                );
                if !world.is_alive(joint.other()) {
                    dead.push(*entity);
                }
            }
            for entity in dead {
                world.remove::<Joint>(entity);
            }
            self.held
                .retain(|(entity, _)| world.contains::<Joint>(*entity));
            self.changed_ends.clear();
            self.changed_ends.extend(
                self.held
                    .iter()
                    .flat_map(|(entity, joint)| [*entity, joint.other()]),
            );
            self.despawns = despawns;
        } else {
            stream.sort_unstable();
            stream.dedup();
            self.maintain(world, &stream);
            if despawns != self.despawns {
                self.forget_dead_ends(world);
                self.despawns = despawns;
            }
        }
        self.joint_since = world.generation::<Joint>();
        let hidden = world.column::<EffectiveHidden>();
        self.active.clear();
        self.active.extend(
            self.held
                .iter()
                .filter(|(entity, joint)| {
                    !hidden.is_some_and(|column| column.contains(*entity))
                        && !hidden.is_some_and(|column| column.contains(joint.other()))
                })
                .map(|(entity, joint)| (*entity, *joint)),
        );
        let changed_ends = std::mem::take(&mut self.changed_ends);
        self.table
            .sync(world, tree, &self.active, &changed_ends, delta);
        self.changed_ends = changed_ends;
        self.changed_ends.clear();
        self.stream = stream;
    }

    fn maintain(&mut self, world: &mut WorldView, stream: &[Entity]) {
        for &entity in stream {
            match world.get::<Joint>(entity).copied() {
                Some(joint) => {
                    assert!(
                        joint.other() != entity,
                        "the joint of entity {} joins itself",
                        entity.index(),
                    );
                    let previous = self.held_remove(entity);
                    self.changed_ends.push(entity);
                    self.changed_ends.push(joint.other());
                    if let Some(previous) = previous {
                        self.changed_ends.push(previous.other());
                    }
                    if !world.is_alive(joint.other()) {
                        world.remove::<Joint>(entity);
                    } else {
                        self.held_insert(entity, joint);
                    }
                }
                None => {
                    if let Some(previous) = self.held_remove(entity) {
                        self.changed_ends.push(entity);
                        self.changed_ends.push(previous.other());
                    }
                }
            }
            if !world.is_alive(entity) {
                let orphans: Vec<Entity> = self
                    .held
                    .iter()
                    .filter(|(_, joint)| joint.other() == entity)
                    .map(|(holder, _)| *holder)
                    .collect();
                for holder in orphans {
                    world.remove::<Joint>(holder);
                    self.held_remove(holder);
                    self.changed_ends.push(holder);
                    self.changed_ends.push(entity);
                }
            }
        }
    }

    fn forget_dead_ends(&mut self, world: &mut WorldView) {
        let dead: Vec<(Entity, Entity)> = self
            .held
            .iter()
            .filter_map(|(holder, joint)| {
                let other = joint.other();
                (!world.is_alive(*holder) || !world.is_alive(other)).then_some((*holder, other))
            })
            .collect();
        for (holder, other) in dead {
            self.held_remove(holder);
            if world.contains::<Joint>(holder) {
                world.remove::<Joint>(holder);
            }
            self.changed_ends.push(holder);
            self.changed_ends.push(other);
        }
    }

    fn held_insert(&mut self, entity: Entity, joint: Joint) {
        match self
            .held
            .binary_search_by_key(&(entity.index(), entity.generation()), |(held, _)| {
                (held.index(), held.generation())
            }) {
            Ok(at) => self.held[at] = (entity, joint),
            Err(at) => self.held.insert(at, (entity, joint)),
        }
    }

    fn held_remove(&mut self, entity: Entity) -> Option<Joint> {
        match self
            .held
            .binary_search_by_key(&(entity.index(), entity.generation()), |(held, _)| {
                (held.index(), held.generation())
            }) {
            Ok(at) => Some(self.held.remove(at).1),
            Err(_) => None,
        }
    }

    pub(crate) fn empty(&self) -> bool {
        self.table.bodies().is_empty()
    }

    pub(crate) fn reset_rewritten(&mut self, world: &mut WorldView) {
        if self.table.rewritten().is_empty() {
            return;
        }
        for (entity, held) in &mut self.active {
            if !self.table.rewritten_body(*entity) && !self.table.rewritten_body(held.other()) {
                continue;
            }
            let mut joint = *held;
            joint.set_cache(crate::joint::JointCache::default());
            world.insert(*entity, joint);
            *held = joint;
        }
        for (entity, held) in &mut self.held {
            if !self.table.rewritten_body(*entity) && !self.table.rewritten_body(held.other()) {
                continue;
            }
            held.set_cache(crate::joint::JointCache::default());
        }
    }

    pub(crate) fn wake_carried(&mut self) {
        for body in self.table.bodies_mut() {
            if body.carried.moves() {
                body.wake();
            }
        }
    }

    pub(crate) fn resolve(&mut self) {
        self.joints.clear();
        self.jointed.reset(self.table.bodies().len());
        for at in 0..self.active.len() {
            let (entity, joint) = self.active[at];
            let first = self.locate(entity);
            let second = self.locate(joint.other());
            self.joints.push((entity, joint, first, second));
            if !joint.collide() {
                self.jointed.link(first, second);
            }
        }
    }

    pub(crate) fn advance(&mut self, gravity: Vec3, delta: f32, tree: &mut Broad) {
        self.table.advance(gravity, delta, tree);
    }

    pub(crate) fn bodies(&self) -> &[Body] {
        self.table.bodies()
    }

    pub(crate) fn split(&mut self) -> (&mut [Body], &[crate::link::JointBodies]) {
        (self.table.bodies_mut(), &self.joints)
    }

    pub(crate) fn bodies_mut(&mut self) -> &mut [Body] {
        self.table.bodies_mut()
    }

    pub(crate) fn pairs(&self) -> Pairs<'_> {
        self.table.pairs()
    }

    pub(crate) fn index(&self, entity: Entity) -> Option<usize> {
        self.table.index(entity)
    }

    pub(crate) fn joints(&self) -> &[(Entity, Joint, usize, usize)] {
        &self.joints
    }

    pub(crate) fn jointed(&self) -> &Adjacency {
        &self.jointed
    }

    pub(crate) fn rewritten(&self) -> &[Entity] {
        self.table.rewritten()
    }

    pub(crate) fn rebuilt(&self) -> &[Entity] {
        self.table.rebuilt()
    }

    pub(crate) fn wake(&mut self, at: usize) {
        self.table.wake(at);
    }

    pub(crate) fn relink(&mut self, at: usize, tree: &mut Broad) {
        self.table.relink(at, tree);
    }

    pub(crate) fn partners(&self, at: usize) -> impl Iterator<Item = u32> + '_ {
        self.table.partners(at)
    }

    pub(crate) fn store(&mut self, world: &mut WorldView) {
        for body in self.table.bodies_mut() {
            body.sync(world);
        }
    }

    fn locate(&self, entity: Entity) -> usize {
        self.table.index(entity).unwrap_or_else(|| {
            panic!(
                "the joint names the body of entity {}, which the table holds none",
                entity.index(),
            )
        })
    }
}

impl State for BroadPhase {
    fn feed_state(&self, state: &mut StateHasher) {
        self.table.feed_state(state);
        self.held.feed_state(state);
        self.active.feed_state(state);
        self.joints.feed_state(state);
        self.jointed.feed_state(state);
        self.joint_since.feed_state(state);
        self.despawns.feed_state(state);
        self.scanned.feed_state(state);
        self.stream.feed_state(state);
        self.changed_ends.feed_state(state);
    }
}

#[cfg(test)]
impl BroadPhase {
    pub(crate) fn perturb(&mut self, entity: Entity) {
        self.stream.push(entity);
    }

    pub(crate) fn table_ref(&self) -> &Table {
        &self.table
    }

    pub(crate) fn table_mut(&mut self) -> &mut Table {
        &mut self.table
    }
}

#[cfg(test)]
mod tests {
    use crate::state::{digest_state, sample_entity};
    use crate::step::state_tests::{broad_phase_of, fixture};
    use crate::table::Table;

    fn before() -> u64 {
        let (_, mut simulation) = fixture();
        digest_state(broad_phase_of(&mut simulation))
    }

    #[test]
    fn every_broad_phase_cache_field_reaches_the_digest() {
        let base = before();
        let (_, mut simulation) = fixture();
        broad_phase_of(&mut simulation).table = Table::new();
        assert_ne!(base, digest_state(broad_phase_of(&mut simulation)), "table");
        let (_, mut simulation) = fixture();
        {
            let held = broad_phase_of(&mut simulation);
            let item = held.held[0];
            held.held.push(item);
        }
        assert_ne!(base, digest_state(broad_phase_of(&mut simulation)), "held");
        let (_, mut simulation) = fixture();
        {
            let held = broad_phase_of(&mut simulation);
            let item = held.active[0];
            held.active.push(item);
        }
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "active"
        );
        let (_, mut simulation) = fixture();
        {
            let held = broad_phase_of(&mut simulation);
            let item = held.joints[0];
            held.joints.push(item);
        }
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "joints"
        );
        let (_, mut simulation) = fixture();
        broad_phase_of(&mut simulation).jointed.push();
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "jointed"
        );
        let (_, mut simulation) = fixture();
        let held = broad_phase_of(&mut simulation);
        held.joint_since = held.joint_since.wrapping_add(1);
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "joint_since"
        );
        let (_, mut simulation) = fixture();
        broad_phase_of(&mut simulation).despawns = 7;
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "despawns"
        );
        let (_, mut simulation) = fixture();
        broad_phase_of(&mut simulation).scanned = !broad_phase_of(&mut simulation).scanned;
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "scanned"
        );
        let (_, mut simulation) = fixture();
        broad_phase_of(&mut simulation).stream.push(sample_entity());
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "stream"
        );
        let (_, mut simulation) = fixture();
        broad_phase_of(&mut simulation)
            .changed_ends
            .push(sample_entity());
        assert_ne!(
            base,
            digest_state(broad_phase_of(&mut simulation)),
            "changed_ends"
        );
    }
}

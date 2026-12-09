use crate::body::{Body, under_body};
use crate::tree::Tree;
use crate::{Collider, Joint, RigidBody};
use dome_ecs::{Entity, Parent, World};
use dome_math::{Aabb, Vec3};

const VACANT: u32 = u32::MAX;
const FAT: f32 = 0.04;

#[derive(Clone, Copy)]
struct Slot {
    generation: u32,
    body: u32,
}

pub(crate) struct Table {
    bodies: Vec<Body>,
    slots: Vec<Slot>,
    tree: Tree,
    partners: Vec<Vec<u32>>,
    active: Vec<bool>,
    queries: Vec<u32>,
    pairs: Vec<(u32, u32)>,
    spare: Vec<u32>,
    found: Vec<u32>,
    stack: Vec<usize>,
    stale: Vec<Entity>,
    teleported: Vec<Entity>,
    rebuilt: Vec<Entity>,
    joint_ends: Vec<Entity>,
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
            tree: Tree::new(),
            partners: Vec::new(),
            active: Vec::new(),
            queries: Vec::new(),
            pairs: Vec::new(),
            spare: Vec::new(),
            found: Vec::new(),
            stack: Vec::new(),
            stale: Vec::new(),
            teleported: Vec::new(),
            rebuilt: Vec::new(),
            joint_ends: Vec::new(),
        }
    }

    pub(crate) fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    pub(crate) fn bodies_mut(&mut self) -> &mut [Body] {
        &mut self.bodies
    }

    pub(crate) fn teleported(&self) -> &[Entity] {
        &self.teleported
    }

    pub(crate) fn rebuilt(&self) -> &[Entity] {
        &self.rebuilt
    }

    pub(crate) fn index(&self, entity: Entity) -> Option<usize> {
        let slot = self.slots.get(entity.index() as usize)?;
        (slot.generation == entity.generation() && slot.body != VACANT)
            .then_some(slot.body as usize)
    }

    pub(crate) fn sync(&mut self, world: &World, joints: &[(Entity, Joint)], delta: f32) {
        self.teleported.clear();
        self.rebuilt.clear();
        self.sort_joint_ends(joints);
        self.prune(world);
        self.discover(world, joints);
        for at in 0..self.bodies.len() {
            let refresh = self.bodies[at].refresh(world, delta);
            if refresh.rebuilt() {
                self.rebuilt.push(self.bodies[at].entity);
                self.rebuild(at, world);
            }
            if refresh.teleported() {
                self.teleported.push(self.bodies[at].entity);
            }
        }
    }

    fn sort_joint_ends(&mut self, joints: &[(Entity, Joint)]) {
        self.joint_ends.clear();
        for (entity, held) in joints {
            self.joint_ends.push(*entity);
            self.joint_ends.push(held.other());
        }
        self.joint_ends.sort_unstable();
        self.joint_ends.dedup();
    }

    fn prune(&mut self, world: &World) {
        let mut at = 0;
        while at < self.bodies.len() {
            if self.alive(at, world) {
                at += 1;
            } else {
                self.drop_body(at);
            }
        }
    }

    fn alive(&self, at: usize, world: &World) -> bool {
        let entity = self.bodies[at].entity;
        world.is_alive(entity)
            && (self.bodies[at].root_held(world) || self.joint_ends.binary_search(&entity).is_ok())
    }

    fn discover(&mut self, world: &World, joints: &[(Entity, Joint)]) {
        for (entity, _) in world.iter::<RigidBody>() {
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
                    self.push(Body::assemble(world, entity));
                }
            }
        }
        for (entity, _) in world.iter::<Collider>() {
            if self.index(entity).is_some() {
                continue;
            }
            let root = root_of(world, entity);
            match self.index(root) {
                Some(at) => self.rebuild(at, world),
                None => self.push(Body::assemble(world, root)),
            }
        }
        for (entity, held) in joints {
            for side in [*entity, held.other()] {
                match self.index(side) {
                    Some(at) => assert!(
                        self.bodies[at].entity == side,
                        "the joint of entity {} names the part of entity {}",
                        entity.index(),
                        side.index(),
                    ),
                    None => {
                        assert!(
                            !under_body(world, side),
                            "the joint of entity {} names the part of entity {}",
                            entity.index(),
                            side.index(),
                        );
                        self.push(Body::assemble(world, side));
                    }
                }
            }
        }
    }

    fn push(&mut self, body: Body) {
        self.bodies.push(body);
        self.partners.push(Vec::new());
        self.active.push(false);
        let at = self.bodies.len() - 1;
        self.link(at);
    }

    fn drop_body(&mut self, at: usize) {
        self.bodies[at].refresh_reaches();
        let covered = self.bodies[at].aabb();
        if let Some(proxy) = self.bodies[at].proxy.take() {
            self.tree.remove(proxy);
        }
        if let Some(covered) = covered {
            self.wake_neighbours(covered, at);
        }
        self.unlink(at);
        let dropped = std::mem::take(&mut self.partners[at]);
        for other in &dropped {
            remove_sorted(&mut self.partners[*other as usize], at as u32, &self.bodies);
        }
        let last = self.bodies.len() - 1;
        if at != last {
            let moved_key = self.bodies[last].entity.index();
            let moved = std::mem::take(&mut self.partners[last]);
            for other in &moved {
                replace_sorted(
                    &mut self.partners[*other as usize],
                    moved_key,
                    at as u32,
                    &self.bodies,
                );
            }
            self.partners[last] = moved;
        }
        self.bodies.swap_remove(at);
        self.partners.swap_remove(at);
        self.active.swap_remove(at);
        if at != last {
            self.link(at);
            if let Some(proxy) = self.bodies[at].proxy {
                self.tree.reindex(proxy, at as u32);
            }
        }
    }

    fn wake_neighbours(&mut self, covered: Aabb, skip: usize) {
        let mut found = std::mem::take(&mut self.found);
        self.tree.query(covered, &mut found, &mut self.stack);
        for other in &found {
            let other = *other as usize;
            if other == skip {
                continue;
            }
            if self.bodies[other].sleeping() {
                self.bodies[other].wake();
            }
            self.queries.push(other as u32);
        }
        self.found = found;
    }

    fn rebuild(&mut self, at: usize, world: &World) {
        let reported = self.bodies[at].swept;
        self.bodies[at].refresh_reaches();
        let moved = self.bodies[at].aabb();
        let mut stale = std::mem::take(&mut self.stale);
        stale.clear();
        stale.extend(self.bodies[at].nodes.iter().map(|node| node.entity));
        if let Some(proxy) = self.bodies[at].proxy {
            self.tree.remove(proxy);
            self.bodies[at].proxy = None;
        }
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
        let covered = reported
            .into_iter()
            .chain(moved)
            .chain(rebuilt)
            .reduce(Aabb::union);
        if let Some(covered) = covered {
            self.wake_neighbours(covered, at);
        }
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

    pub(crate) fn advance(&mut self, gravity: Vec3, delta: f32) {
        self.queries.clear();
        for at in 0..self.bodies.len() {
            let swept = self.bodies[at].swept_aabb(gravity, delta);
            let mut grown = None;
            let mut refreshed = false;
            match (swept, self.bodies[at].proxy) {
                (Some((aabb, _)), Some(mut proxy)) => {
                    refreshed = self.tree.refresh(&mut proxy, at as u32, aabb);
                    self.bodies[at].proxy = Some(proxy);
                    if refreshed {
                        grown = Some(aabb);
                    }
                }
                (Some((aabb, _)), None) => {
                    let proxy = self.tree.insert(aabb, at as u32);
                    self.bodies[at].proxy = Some(proxy);
                    refreshed = true;
                    grown = Some(aabb);
                }
                (None, Some(proxy)) => {
                    self.tree.remove(proxy);
                    self.bodies[at].proxy = None;
                    refreshed = true;
                }
                (None, None) => {}
            }
            if let Some(covered) = grown
                && !self.bodies[at].active()
            {
                self.wake_neighbours(covered, at);
            }
            let active = self.bodies[at].swept.is_some()
                && (self.bodies[at].moving() || self.bodies[at].senses());
            if active != self.active[at] || (active && refreshed) {
                self.queries.push(at as u32);
            }
            self.active[at] = active;
        }
    }

    pub(crate) fn pairs(&mut self) {
        for index in 0..self.queries.len() {
            let at = self.queries[index] as usize;
            self.refresh_pairs(at);
        }
        self.queries.clear();
        self.flatten();
        #[cfg(debug_assertions)]
        self.check_pairs();
    }

    #[cfg(debug_assertions)]
    fn check_pairs(&mut self) {
        let mut expected = Vec::new();
        let mut found = Vec::new();
        let mut stack = Vec::new();
        for at in 0..self.bodies.len() {
            let Some(swept) = self.bodies[at].swept else {
                continue;
            };
            if !self.active[at] {
                continue;
            }
            self.tree.query(fat(swept), &mut found, &mut stack);
            for other in &found {
                let other = *other as usize;
                let Some(other_swept) = self.bodies[other].swept else {
                    continue;
                };
                if other == at || !fat(swept).intersects(other_swept) {
                    continue;
                }
                expected.push(if self.bodies[other].entity < self.bodies[at].entity {
                    (other as u32, at as u32)
                } else {
                    (at as u32, other as u32)
                });
            }
        }
        expected.sort_unstable();
        expected.dedup();
        let mut actual = std::mem::take(&mut self.pairs);
        let before = actual.len();
        actual.sort_unstable();
        actual.dedup();
        assert_eq!(
            before,
            actual.len(),
            "the broad phase repeats a pair of its bodies",
        );
        for pair in &expected {
            assert!(
                actual.binary_search(pair).is_ok(),
                "the broad phase loses the pair of bodies {:?} and {:?}",
                self.bodies[pair.0 as usize].entity,
                self.bodies[pair.1 as usize].entity,
            );
        }
        self.pairs = actual;
    }

    fn refresh_pairs(&mut self, at: usize) {
        let held = std::mem::take(&mut self.partners[at]);
        let mut kept = std::mem::take(&mut self.spare);
        kept.clear();
        for other in &held {
            let other = *other as usize;
            if self.live(at, other) {
                kept.push(other as u32);
            } else {
                remove_sorted(&mut self.partners[other], at as u32, &self.bodies);
            }
        }
        if let Some(swept) = self.bodies[at].swept {
            let mut found = std::mem::take(&mut self.found);
            self.tree.query(fat(swept), &mut found, &mut self.stack);
            for other in &found {
                let other = *other as usize;
                if other == at || (!self.active[at] && !self.active[other]) {
                    continue;
                }
                let key = self.bodies[other].entity.index();
                match kept
                    .binary_search_by(|held| self.bodies[*held as usize].entity.index().cmp(&key))
                {
                    Ok(_) => {}
                    Err(position) => {
                        kept.insert(position, other as u32);
                        insert_sorted(
                            &mut self.partners[other],
                            at as u32,
                            self.bodies[at].entity.index(),
                            &self.bodies,
                        );
                    }
                }
            }
            self.found = found;
        }
        self.partners[at] = kept;
        self.spare = held;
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

    fn flatten(&mut self) {
        self.pairs.clear();
        for at in 0..self.bodies.len() {
            let entity = self.bodies[at].entity;
            let partners = &self.partners[at];
            for other in partners {
                if entity < self.bodies[*other as usize].entity {
                    self.pairs.push((at as u32, *other));
                }
            }
        }
    }

    pub(crate) fn split(&mut self) -> (&[Body], &[(u32, u32)]) {
        (&self.bodies, &self.pairs)
    }
}

fn insert_sorted(list: &mut Vec<u32>, body: u32, key: u32, bodies: &[Body]) {
    match list.binary_search_by(|held| bodies[*held as usize].entity.index().cmp(&key)) {
        Ok(_) => {}
        Err(at) => list.insert(at, body),
    }
}

fn remove_sorted(list: &mut Vec<u32>, body: u32, bodies: &[Body]) {
    let key = bodies[body as usize].entity.index();
    if let Ok(at) = list.binary_search_by(|held| bodies[*held as usize].entity.index().cmp(&key)) {
        list.remove(at);
    }
}

fn replace_sorted(list: &mut [u32], from: u32, to: u32, bodies: &[Body]) {
    match list.binary_search_by(|held| bodies[*held as usize].entity.index().cmp(&from)) {
        Ok(at) => list[at] = to,
        Err(_) => panic!("the broad phase links no body of entity index {from}"),
    }
}
fn near(held: Aabb, other: Aabb) -> bool {
    fat(held).intersects(fat(other))
}

fn fat(aabb: Aabb) -> Aabb {
    let margin = Vec3::splat(FAT);
    Aabb::new(aabb.min - margin, aabb.max + margin)
}

fn root_of(world: &World, entity: Entity) -> Entity {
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

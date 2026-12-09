use crate::body::{Body, under_body};
use crate::broad::Broad;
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
    partners: Vec<Vec<u32>>,
    active: Vec<bool>,
    dirty: Vec<bool>,
    wandering: Vec<bool>,
    queries: Vec<u32>,
    pairs: Vec<(u32, u32)>,
    spare: Vec<u32>,
    found: Vec<Entity>,
    stale: Vec<Entity>,
    teleported: Vec<Entity>,
    rebuilt: Vec<Entity>,
    joint_ends: Vec<Entity>,
    touched: Vec<Entity>,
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
            partners: Vec::new(),
            active: Vec::new(),
            dirty: Vec::new(),
            wandering: Vec::new(),
            queries: Vec::new(),
            pairs: Vec::new(),
            spare: Vec::new(),
            found: Vec::new(),
            stale: Vec::new(),
            teleported: Vec::new(),
            rebuilt: Vec::new(),
            joint_ends: Vec::new(),
            touched: Vec::new(),
            scanned: false,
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

    pub(crate) fn sync(
        &mut self,
        world: &World,
        broad: &mut Broad,
        joints: &[(Entity, Joint)],
        delta: f32,
    ) {
        self.teleported.clear();
        self.rebuilt.clear();
        self.sort_joint_ends(joints);
        self.collect(world, broad, joints);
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
            if let Some(at) = self.index(self.touched[index]) {
                self.dirty[at] = true;
            }
        }
        for at in 0..self.bodies.len() {
            if !self.dirty[at] {
                continue;
            }
            self.dirty[at] = false;
            self.refresh(at, world, delta, broad);
        }
    }

    fn collect(&mut self, world: &World, broad: &mut Broad, joints: &[(Entity, Joint)]) {
        self.touched.clear();
        self.touched.extend_from_slice(broad.shared());
        broad.release();
        if !self.scanned {
            self.scanned = true;
            self.touched
                .extend(world.iter::<RigidBody>().map(|(entity, _)| entity));
            self.touched
                .extend(world.iter::<Collider>().map(|(entity, _)| entity));
        }
        for (entity, held) in joints {
            self.touched.push(*entity);
            self.touched.push(held.other());
        }
        self.touched.sort_unstable();
        self.touched.dedup();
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

    fn alive(&self, at: usize, world: &World) -> bool {
        let entity = self.bodies[at].entity;
        world.is_alive(entity)
            && (self.bodies[at].root_held(world) || self.joint_ends.binary_search(&entity).is_ok())
    }

    fn discover(&mut self, world: &World, entity: Entity, broad: &mut Broad) {
        if !world.is_alive(entity) {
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
                    self.push(Body::assemble(world, entity));
                }
            }
        }
        if !world.contains::<Collider>(entity) || self.index(entity).is_some() {
            return;
        }
        let root = root_of(world, entity);
        match self.index(root) {
            Some(at) => self.rebuild(at, world, broad),
            None => self.push(Body::assemble(world, root)),
        }
    }

    fn push(&mut self, body: Body) {
        self.bodies.push(body);
        self.partners.push(Vec::new());
        self.active.push(false);
        self.dirty.push(true);
        self.wandering.push(true);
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
        self.dirty.swap_remove(at);
        self.wandering.swap_remove(at);
        if at != last {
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
            self.queries.push(other as u32);
        }
        self.found = found;
    }

    fn rebuild(&mut self, at: usize, world: &World, broad: &mut Broad) {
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
    }

    fn refresh(&mut self, at: usize, world: &World, delta: f32, broad: &mut Broad) {
        let refresh = self.bodies[at].refresh(world, delta);
        if refresh.rebuilt() {
            self.rebuilt.push(self.bodies[at].entity);
            self.rebuild(at, world, broad);
        }
        if refresh.teleported() {
            self.teleported.push(self.bodies[at].entity);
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

    pub(crate) fn advance(&mut self, gravity: Vec3, delta: f32, broad: &mut Broad) {
        self.queries.clear();
        for at in 0..self.bodies.len() {
            let swept = self.bodies[at].swept_aabb(gravity, delta);
            let active = self.bodies[at].swept.is_some()
                && (self.bodies[at].moving() || self.bodies[at].senses());
            let wandered = std::mem::replace(&mut self.wandering[at], false);
            if let Some((aabb, travel)) = swept {
                let margin = Vec3::splat(travel.linear.length() + travel.angular);
                for index in 0..self.bodies[at].parts.len() {
                    let entity = self.bodies[at].parts[index].entity;
                    let reach = self.bodies[at].reaches()[index].aabb;
                    if let Some(handle) = broad.handle(entity) {
                        broad.sweep(handle, Aabb::new(reach.min - margin, reach.max + margin));
                    }
                }
                if wandered || (!active && self.bodies[at].moved()) {
                    self.wake_neighbours(aabb, at, broad);
                }
            }
            if active || self.active[at] {
                self.queries.push(at as u32);
            }
            self.active[at] = active;
        }
    }

    pub(crate) fn pairs(&mut self, broad: &mut Broad) {
        for index in 0..self.queries.len() {
            let at = self.queries[index] as usize;
            self.refresh_pairs(at, broad);
        }
        self.queries.clear();
        self.flatten();
        #[cfg(debug_assertions)]
        self.check_pairs(broad);
    }

    #[cfg(debug_assertions)]
    fn check_pairs(&mut self, broad: &mut Broad) {
        let mut expected = Vec::new();
        let mut found = Vec::new();
        for at in 0..self.bodies.len() {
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

    fn refresh_pairs(&mut self, at: usize, broad: &mut Broad) {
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
            broad.overlap(fat(swept), &mut found);
            for entity in found.iter().copied() {
                let Some(other) = self.index(entity) else {
                    continue;
                };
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

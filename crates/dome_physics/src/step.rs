use crate::Gravity;
use crate::Joint;
use crate::assembly;
use crate::body::{Body, BodyKind};
use crate::cache::{self, ContactCache};
use crate::contact::{self, Manifold};
use crate::event::Collisions;
use crate::island::Islands;
use crate::joint_solver::{self, JointConstraint};
use crate::solid::Solid;
use crate::solver::{self, Contact};
use crate::table::Table;
use dome_ecs::{Entity, World};
use dome_math::Vec3;

pub fn step(world: &mut World, delta: f32) {
    assert!(
        delta.is_finite() && delta > 0.0,
        "a physics step of {delta} spans no time",
    );
    let gravity = world.resource::<Gravity>().copied().unwrap_or_default().0;
    assert!(
        gravity.x.is_finite() && gravity.y.is_finite() && gravity.z.is_finite(),
        "a physics step falls under gravity {gravity:?}",
    );
    let mut collisions = world.remove_resource::<Collisions>().unwrap_or_default();
    dome_ecs::propagate_step(world);
    crate::character::advance(world, delta);
    let mut simulation = world.remove_resource::<Simulation>().unwrap_or_default();
    simulation.run(world, gravity, delta, &mut collisions);
    world.insert_resource(simulation);
    world.insert_resource(collisions);
    let index = crate::index::indexed(world);
    crate::index::restore(world, index);
}
#[derive(Default)]
pub(crate) struct Simulation {
    table: Table,
    cache: ContactCache,
    contacts: Vec<Contact>,
    manifolds: Vec<Manifold>,
    touched: Vec<(Entity, Entity, bool)>,
    kept: Vec<(Entity, Entity, bool)>,
    jointed: Vec<(Entity, Entity)>,
    pairs: Vec<(usize, usize)>,
    motors: Vec<bool>,
    driven: Vec<bool>,
    constraints: Vec<JointConstraint>,
    joints: Vec<(Entity, Joint)>,
    sources: Vec<(Entity, Joint)>,
    links: Vec<(usize, usize)>,
    wakes: Vec<usize>,
    adjacency: Vec<Vec<usize>>,
    pending: Vec<usize>,
    levels: Vec<u32>,
    frontier: Vec<usize>,
    error: Vec<f32>,
    islands: Islands,
    recycled: crate::recycle::RecycledContacts,
    retired: Vec<Contact>,
    stale: Vec<(usize, usize, usize, usize)>,
}

impl Simulation {
    fn run(&mut self, world: &mut World, gravity: Vec3, delta: f32, collisions: &mut Collisions) {
        let mut joints = std::mem::take(&mut self.sources);
        assembly::joints(world, &mut joints);
        self.table.sync(world, &joints, delta);
        if self.table.bodies().is_empty() {
            collisions.settle(&[]);
            self.sources = joints;
            return;
        }
        for entity in self.table.teleported() {
            self.cache.forget(*entity);
        }
        for entity in self
            .table
            .teleported()
            .iter()
            .chain(self.table.rebuilt().iter())
        {
            self.recycled
                .retain(|(first, second, _, _), _| first != entity && second != entity);
        }
        if !self.table.teleported().is_empty() {
            for (entity, held) in &mut joints {
                if !self.table.teleported().contains(entity)
                    && !self.table.teleported().contains(&held.other())
                {
                    continue;
                }
                let mut joint = *held;
                joint.set_cache(crate::joint::JointCache::default());
                world.insert(*entity, joint);
                *held = joint;
            }
        }
        for body in self.table.bodies_mut() {
            if body.carried.moves() {
                body.wake();
            }
        }
        self.pairs.clear();
        self.motors.clear();
        for (entity, joint) in &joints {
            let first = self.locate(*entity);
            let second = self.locate(joint.other());
            self.pairs.push((first, second));
            self.motors.push(joint.driven());
        }
        assembly::drive(
            self.table.bodies_mut(),
            &self.pairs,
            &self.motors,
            &mut self.driven,
        );
        assembly::wake(
            self.table.bodies_mut(),
            &self.pairs,
            &mut self.adjacency,
            &mut self.pending,
        );
        self.table.advance(gravity, delta);
        self.table.pairs();
        self.jointed.clear();
        for (entity, joint) in &joints {
            if !joint.collide() {
                self.jointed.push(cache::key(*entity, joint.other()));
            }
        }
        self.jointed.sort_unstable();
        let (bodies, broad) = self.table.split();
        collide(
            bodies,
            broad,
            &self.jointed,
            collisions.touching(),
            gravity,
            &mut self.manifolds,
            &mut self.contacts,
            &mut self.cache,
            &self.recycled,
            &mut self.touched,
            &mut self.wakes,
            delta,
        );
        for at in self.wakes.drain(..) {
            self.table.bodies_mut()[at].wake();
        }
        self.kept.clear();
        for index in 0..collisions.touching().len() {
            let (first, second, sensor) = collisions.touching()[index];
            let (Some(one), Some(two)) = (self.table.index(first), self.table.index(second)) else {
                continue;
            };
            let bodies = self.table.bodies();
            if bodies[one].moving()
                || bodies[one].senses()
                || bodies[two].moving()
                || bodies[two].senses()
            {
                continue;
            }
            self.kept.push((first, second, sensor));
        }
        self.touched.append(&mut self.kept);
        self.touched
            .sort_unstable_by_key(|(first, second, sensor)| (*first, *second, *sensor));
        self.touched.dedup();
        self.links.clear();
        self.links.extend(
            self.contacts
                .iter()
                .filter(|held| held.touching())
                .map(|held| (held.first, held.second)),
        );
        self.links.extend_from_slice(&self.pairs);
        assembly::wake(
            self.table.bodies_mut(),
            &self.links,
            &mut self.adjacency,
            &mut self.pending,
        );
        self.level();
        let bodies = self.table.bodies();
        let levels = &self.levels;
        self.contacts.sort_by_key(|held| {
            let feature = held
                .points
                .iter()
                .map(|point| point.feature())
                .min()
                .unwrap_or(0);
            (
                levels[held.first].min(levels[held.second]),
                cache::contact_key(
                    bodies[held.first].entity,
                    bodies[held.second].entity,
                    bodies[held.first].parts[held.first_part].entity,
                    bodies[held.second].parts[held.second_part].entity,
                    feature,
                ),
            )
        });
        self.constraints.clear();
        self.joints.clear();
        for (entity, joint) in &joints {
            let first = self.locate(*entity);
            let second = self.locate(joint.other());
            let bodies = self.table.bodies();
            if bodies[first].moving() || bodies[second].moving() {
                self.constraints
                    .push(joint_solver::prepare(first, second, *joint, bodies));
                self.joints.push((*entity, *joint));
            }
        }
        solver::prepare(self.table.bodies(), &mut self.contacts);
        let substep = delta / solver::SUBSTEPS as f32;
        let budget = solver::MAX_CORRECTION / solver::SUBSTEPS as f32;
        for step_index in 0..solver::SUBSTEPS {
            for body in self.table.bodies_mut() {
                body.integrate_velocities(gravity, substep);
            }
            solver::warm_start(self.table.bodies_mut(), &mut self.contacts);
            joint_solver::warm_start(self.table.bodies_mut(), &self.constraints);
            solver::impact(self.table.bodies_mut(), &mut self.contacts, substep);
            for iteration in 0..solver::SOLVE_ITERATIONS {
                solver::solve(
                    self.table.bodies_mut(),
                    &mut self.contacts,
                    substep,
                    iteration % 2 == 0,
                );
                joint_solver::solve_velocity(
                    self.table.bodies_mut(),
                    &mut self.constraints,
                    substep,
                );
            }
            for body in self.table.bodies_mut() {
                body.integrate_position(substep);
            }
            rebuild(
                self.table.bodies(),
                &mut self.contacts,
                &mut self.manifolds,
                &mut self.retired,
                &mut self.stale,
                solver::SUBSTEPS - step_index,
            );
            solver::separate(self.table.bodies_mut(), &self.contacts, budget);
            joint_solver::settle(self.table.bodies_mut(), &mut self.constraints, budget);
        }
        solver::bounce(self.table.bodies_mut(), &self.contacts);
        for body in self.table.bodies_mut() {
            body.settle_accumulators();
        }
        self.error.resize(self.table.bodies().len(), 0.0);
        solver::errors(self.table.bodies(), &self.contacts, &mut self.error);
        self.links.clear();
        self.links.extend(
            self.contacts
                .iter()
                .filter(|held| held.touching())
                .map(|held| (held.first, held.second)),
        );
        self.links.extend_from_slice(&self.pairs);
        self.islands.settle(
            self.table.bodies_mut(),
            &self.links,
            &self.driven,
            &self.error,
            delta,
        );
        self.cache.begin();
        let bodies = self.table.bodies();
        for at in 0..self.contacts.len() {
            let held = &self.contacts[at];
            self.cache.record(
                bodies[held.first].entity,
                bodies[held.second].entity,
                bodies[held.first].parts[held.first_part].entity,
                bodies[held.second].parts[held.second_part].entity,
                solver::cache(held),
            );
        }
        self.cache.settle();
        crate::recycle::capture_all(&self.contacts, bodies, &mut self.recycled);
        collisions.settle(&self.touched);
        for at in 0..self.constraints.len() {
            let (entity, mut joint) = self.joints[at];
            joint.set_cache(self.constraints[at].cache());
            world.insert(entity, joint);
        }
        for body in self.table.bodies_mut() {
            body.sync(world);
        }
        self.sources = joints;
    }

    fn level(&mut self) {
        let bodies = self.table.bodies();
        self.levels.clear();
        self.levels.resize(bodies.len(), u32::MAX);
        self.frontier.clear();
        for (at, body) in bodies.iter().enumerate() {
            if body.rigid.kind == BodyKind::Dynamic {
                continue;
            }
            self.levels[at] = 0;
            self.frontier.push(at);
        }
        let mut head = 0;
        while head < self.frontier.len() {
            let at = self.frontier[head];
            head += 1;
            let next = self.levels[at] + 1;
            for other in &self.adjacency[at] {
                if self.levels[*other] == u32::MAX {
                    self.levels[*other] = next;
                    self.frontier.push(*other);
                }
            }
        }
        self.frontier.clear();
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

#[allow(clippy::too_many_arguments)]
fn collide(
    bodies: &[Body],
    pairs: &[(u32, u32)],
    jointed: &[(Entity, Entity)],
    previous: &[(Entity, Entity, bool)],
    gravity: Vec3,
    manifolds: &mut Vec<Manifold>,
    contacts: &mut Vec<Contact>,
    cache: &mut ContactCache,
    recycled: &crate::recycle::RecycledContacts,
    touched: &mut Vec<(Entity, Entity, bool)>,
    wakes: &mut Vec<usize>,
    delta: f32,
) {
    contacts.clear();
    touched.clear();
    wakes.clear();
    for pair in pairs {
        let (first, second) = (pair.0 as usize, pair.1 as usize);
        let key = cache::key(bodies[first].entity, bodies[second].entity);
        if jointed.binary_search(&key).is_ok() {
            continue;
        }
        if !bodies[first].pushable()
            && !bodies[second].pushable()
            && !bodies[first].senses()
            && !bodies[second].senses()
        {
            continue;
        }
        let movable = bodies[first].movable() || bodies[second].movable();
        let gap = (bodies[first].travel.linear - bodies[second].travel.linear).length()
            + bodies[first].travel.angular
            + bodies[second].travel.angular
            + contact::CONTACT_GAP;
        let margin = Vec3::splat(gap);
        let first_motion = bodies[first].motion(gravity, delta);
        let second_motion = bodies[second].motion(gravity, delta);
        let start_first = (bodies[first].position, bodies[first].rotation);
        let start_second = (bodies[second].position, bodies[second].rotation);
        let held_reaches = bodies[first].reaches();
        let other_reaches = bodies[second].reaches();
        let mut sense = false;
        let mut hit = false;
        let mut near = false;
        for (first_part, held) in held_reaches.iter().enumerate() {
            for (second_part, other) in other_reaches.iter().enumerate() {
                if !held.filter.accepts(other.filter) || !held.reaches(other, margin) {
                    continue;
                }
                if held.sensor || other.sensor {
                    let entity_key = cache::key(bodies[first].entity, bodies[second].entity);
                    let unreported = !previous
                        .iter()
                        .any(|entry| entry.2 && cache::key(entry.0, entry.1) == entity_key);
                    if (movable || unreported)
                        && triggered(
                            bodies,
                            first,
                            second,
                            &held.solid,
                            &other.solid,
                            gap,
                            manifolds,
                            delta,
                        )
                    {
                        sense = true;
                    }
                    continue;
                }
                let entity_first = bodies[first].entity;
                let entity_second = bodies[second].entity;
                let canonical = crate::recycle::pair_key(
                    entity_first,
                    entity_second,
                    bodies[first].parts[first_part].entity,
                    bodies[second].parts[second_part].entity,
                );
                let mut revived = Vec::new();
                if let Some(record) = recycled.get(&canonical) {
                    let ordered = entity_first <= entity_second;
                    let first_shape = &bodies[first].parts[first_part].shape;
                    let second_shape = &bodies[second].parts[second_part].shape;
                    let shapes_match = if ordered {
                        record.matches(first_shape, second_shape)
                    } else {
                        record.matches(second_shape, first_shape)
                    };
                    let (pose_first, pose_second) = record.poses();
                    let (lead, follow, lead_part, follow_part) = if ordered {
                        (&bodies[first], &bodies[second], first_part, second_part)
                    } else {
                        (&bodies[second], &bodies[first], second_part, first_part)
                    };
                    let moved = crate::recycle::significant(
                        lead,
                        follow,
                        lead_part,
                        follow_part,
                        pose_first,
                        pose_second,
                    );
                    if shapes_match && !moved {
                        revived = crate::recycle::revive(
                            first,
                            second,
                            first_part,
                            second_part,
                            bodies,
                            record,
                            !ordered,
                            gap,
                        );
                    }
                }
                if !revived.is_empty() {
                    for contact in revived {
                        hit |= contact.live_touching(bodies);
                        contacts.push(contact);
                    }
                    near = true;
                    continue;
                }
                manifolds.clear();
                contact::collide(&held.solid, &other.solid, gap, manifolds);
                if manifolds.is_empty() {
                    continue;
                }
                near = true;
                let touching = manifolds.iter().any(|manifold| {
                    manifold
                        .points
                        .iter()
                        .any(|point| point.separation <= solver::LINEAR_SLOP)
                });
                let mut pose_first = start_first;
                let mut pose_second = start_second;
                if !touching
                    && let Some(struck) = crate::impact::impact(
                        &bodies[first],
                        &bodies[second],
                        first_part,
                        second_part,
                        first_motion,
                        second_motion,
                        delta,
                    )
                {
                    let first_solid =
                        bodies[first].parts[first_part].solid(struck.first.0, struck.first.1);
                    let second_solid =
                        bodies[second].parts[second_part].solid(struck.second.0, struck.second.1);
                    manifolds.clear();
                    contact::collide(&first_solid, &second_solid, contact::CONTACT_GAP, manifolds);
                    if manifolds.is_empty() {
                        contact::collide(&held.solid, &other.solid, gap, manifolds);
                    } else {
                        pose_first = struck.first;
                        pose_second = struck.second;
                    }
                }
                if manifolds.is_empty() {
                    continue;
                }
                if manifolds.iter().any(|manifold| {
                    manifold
                        .points
                        .iter()
                        .any(|point| point.separation <= solver::LINEAR_SLOP)
                }) {
                    hit = true;
                }
                for manifold in manifolds.drain(..) {
                    contacts.push(solver::contact(
                        first,
                        second,
                        first_part,
                        second_part,
                        manifold,
                        bodies,
                        pose_first,
                        pose_second,
                        cache,
                    ));
                }
            }
        }
        if hit {
            touched.push((key.0, key.1, false));
        }
        if sense {
            touched.push((key.0, key.1, true));
        }
        if !near || (!bodies[first].active() && !bodies[second].active()) {
            continue;
        }
        if bodies[first].sleeping() && bodies[second].active() {
            wakes.push(first);
        }
        if bodies[second].sleeping() && bodies[first].active() {
            wakes.push(second);
        }
    }
}

fn rebuild(
    bodies: &[Body],
    contacts: &mut Vec<Contact>,
    manifolds: &mut Vec<Manifold>,
    retired: &mut Vec<Contact>,
    stale: &mut Vec<(usize, usize, usize, usize)>,
    remaining: usize,
) {
    stale.clear();
    for contact in contacts.iter() {
        let first = &bodies[contact.first];
        let second = &bodies[contact.second];
        if crate::recycle::significant(
            first,
            second,
            contact.first_part,
            contact.second_part,
            contact.pose_first,
            contact.pose_second,
        ) && !stale.contains(&contact.key())
        {
            stale.push(contact.key());
        }
    }
    if stale.is_empty() {
        return;
    }
    let mut index = 0;
    while index < contacts.len() {
        if stale.contains(&contacts[index].key()) {
            retired.push(contacts.swap_remove(index));
        } else {
            index += 1;
        }
    }
    for key in stale.drain(..) {
        let (first, second, first_part, second_part) = key;
        let held = &bodies[first];
        let other = &bodies[second];
        let inflation = ((held.travel.linear - other.travel.linear).length()
            + held.travel.angular
            + other.travel.angular)
            * (remaining as f32 / solver::SUBSTEPS as f32)
            + contact::CONTACT_GAP;
        let held_solid = held.parts[first_part].solid(held.position, held.rotation);
        let other_solid = other.parts[second_part].solid(other.position, other.rotation);
        manifolds.clear();
        contact::collide(&held_solid, &other_solid, inflation, manifolds);
        for manifold in manifolds.drain(..) {
            let mut fresh = solver::fresh(
                first,
                second,
                first_part,
                second_part,
                manifold,
                bodies,
                (held.position, held.rotation),
                (other.position, other.rotation),
            );
            for previous in retired.iter() {
                if previous.key() == key {
                    fresh.transfer(previous);
                }
            }
            fresh.prepare_masses(bodies);
            contacts.push(fresh);
        }
    }
    retired.clear();
}

#[allow(clippy::too_many_arguments)]
fn triggered(
    bodies: &[Body],
    first: usize,
    second: usize,
    held_solid: &Solid,
    other_solid: &Solid,
    gap: f32,
    manifolds: &mut Vec<Manifold>,
    delta: f32,
) -> bool {
    if contact::intersects(held_solid, other_solid) {
        return true;
    }
    manifolds.clear();
    contact::collide(held_solid, other_solid, gap, manifolds);
    manifolds.iter().any(|manifold| {
        manifold.points.iter().any(|point| {
            if point.separation <= 0.0 {
                return true;
            }
            let relative = bodies[second].point_velocity(point.position - bodies[second].position)
                - bodies[first].point_velocity(point.position - bodies[first].position);
            -relative.dot(manifold.normal) * delta > point.separation - solver::LINEAR_SLOP
        })
    })
}

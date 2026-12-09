use crate::Gravity;
use crate::Joint;
use crate::assembly;
use crate::body::{Body, BodyKind};
use crate::broad::Broad;
use crate::contact::{self, Manifold};
use crate::contacts;
use crate::contacts::Contacts;
use crate::detection::{Detected, Pair, Poses};
use crate::event::Collisions;
use crate::island::Islands;
use crate::joint_solver::{self, JointConstraint};
use crate::solver::{self, Contact};
use crate::table::Table;
use crate::touch::{Touch, Window};
use dome_ecs::{Entity, World};
use dome_math::Vec3;

pub fn step(world: &mut World, step: dome_time::Step) {
    let delta = step.seconds();
    let gravity = world
        .resource::<Gravity>()
        .copied()
        .unwrap_or_default()
        .acceleration();
    let mut collisions = world.remove_resource::<Collisions>().unwrap_or_default();
    dome_ecs::propagate_step(world);
    crate::character::advance(world, delta);
    let mut simulation = world.remove_resource::<Simulation>().unwrap_or_default();
    simulation.run(world, gravity, delta, &mut collisions);
    world.insert_resource(simulation);
    world.insert_resource(collisions);
}
#[derive(Default)]
pub(crate) struct Simulation {
    table: Table,
    detection: Detection,
    jointed: Vec<(Entity, Entity)>,
    pairs: Vec<(usize, usize)>,
    motors: Vec<bool>,
    driven: Vec<bool>,
    constraints: Vec<JointConstraint>,
    joints: Vec<(Entity, Joint)>,
    sources: Vec<(Entity, Joint)>,
    links: Vec<(usize, usize)>,
    adjacency: Vec<Vec<usize>>,
    pending: Vec<usize>,
    levels: Vec<u32>,
    frontier: Vec<usize>,
    error: Vec<f32>,
    islands: Islands,
}

#[derive(Default)]
struct Detection {
    held: Contacts,
    contacts: Vec<Contact>,
    manifolds: Vec<Manifold>,
    touched: Vec<Touch>,
    kept: Vec<Touch>,
    wakes: Vec<usize>,
    retired: Vec<Contact>,
    stale: Vec<Pair>,
}

impl Simulation {
    fn run(&mut self, world: &mut World, gravity: Vec3, delta: f32, collisions: &mut Collisions) {
        let mut joints = std::mem::take(&mut self.sources);
        assembly::joints(world, &mut joints);
        let mut broad = world.remove_resource::<Broad>().unwrap_or_default();
        broad.sync(world);
        self.table.sync(world, &mut broad, &joints, delta);
        if self.table.bodies().is_empty() {
            collisions.settle(&[]);
            broad.sync(world);
            world.insert_resource(broad);
            self.sources = joints;
            return;
        }
        for entity in self
            .table
            .teleported()
            .iter()
            .chain(self.table.rebuilt().iter())
        {
            self.detection.held.forget(*entity);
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
        self.table.advance(gravity, delta, &mut broad);
        self.table.pairs(&mut broad);
        self.jointed.clear();
        for (entity, joint) in &joints {
            if !joint.collide() {
                self.jointed.push(contacts::key(*entity, joint.other()));
            }
        }
        self.jointed.sort_unstable();
        let (bodies, pairs) = self.table.split();
        self.detection.gather(
            bodies,
            pairs,
            &self.jointed,
            collisions.touching(),
            gravity,
            delta,
        );
        for at in self.detection.wakes.drain(..) {
            self.table.bodies_mut()[at].wake();
        }
        self.detection.touched.sort_unstable();
        self.detection.touched.dedup();
        self.detection.kept.clear();
        for previous in collisions.touching() {
            if self.detection.touched.binary_search(previous).is_ok() {
                continue;
            }
            let (Some(first), Some(second)) = (
                self.table.index(previous.first()),
                self.table.index(previous.second()),
            ) else {
                continue;
            };
            let window = Window::of(self.table.bodies(), first, second, delta);
            if self.detection.renew(
                self.table.bodies(),
                &self.jointed,
                (first, second),
                *previous,
                window,
            ) {
                self.detection.kept.push(*previous);
            }
        }
        self.detection
            .touched
            .extend_from_slice(&self.detection.kept);
        self.detection.touched.sort_unstable();
        self.links.clear();
        self.links.extend(self.detection.touching());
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
        self.detection
            .contacts
            .sort_by_key(|held| Detection::contact_order(bodies, levels, held));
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
        solver::prepare(self.table.bodies(), &mut self.detection.contacts);
        let substep = delta / solver::SUBSTEPS as f32;
        let budget = solver::MAX_CORRECTION / solver::SUBSTEPS as f32;
        for step_index in 0..solver::SUBSTEPS {
            for body in self.table.bodies_mut() {
                body.integrate_velocities(gravity, substep);
            }
            solver::warm_start(self.table.bodies_mut(), &mut self.detection.contacts);
            joint_solver::warm_start(self.table.bodies_mut(), &self.constraints);
            solver::impact(
                self.table.bodies_mut(),
                &mut self.detection.contacts,
                substep,
            );
            for iteration in 0..solver::SOLVE_ITERATIONS {
                solver::solve(
                    self.table.bodies_mut(),
                    &mut self.detection.contacts,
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
            self.detection.rebuild(
                self.table.bodies(),
                &self.levels,
                solver::SUBSTEPS - step_index,
            );
            solver::separate(self.table.bodies_mut(), &self.detection.contacts, budget);
            joint_solver::settle(self.table.bodies_mut(), &mut self.constraints, budget);
        }
        solver::bounce(self.table.bodies_mut(), &self.detection.contacts);
        for body in self.table.bodies_mut() {
            body.settle_accumulators();
        }
        self.error.resize(self.table.bodies().len(), 0.0);
        solver::errors(
            self.table.bodies(),
            &self.detection.contacts,
            &mut self.error,
        );
        self.links.clear();
        self.links.extend(self.detection.touching());
        self.links.extend_from_slice(&self.pairs);
        self.islands.settle(
            self.table.bodies_mut(),
            &self.links,
            &self.driven,
            &self.error,
            delta,
        );
        self.detection.remember(self.table.bodies());
        collisions.settle(&self.detection.touched);
        for at in 0..self.constraints.len() {
            let (entity, mut joint) = self.joints[at];
            joint.set_cache(self.constraints[at].cache());
            world.insert(entity, joint);
        }
        for body in self.table.bodies_mut() {
            body.sync(world);
        }
        broad.sync(world);
        world.insert_resource(broad);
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

impl Detection {
    fn gather(
        &mut self,
        bodies: &[Body],
        pairs: &[(u32, u32)],
        jointed: &[(Entity, Entity)],
        previous: &[Touch],
        gravity: Vec3,
        delta: f32,
    ) {
        let Detection {
            manifolds,
            contacts,
            held: cache,
            touched,
            wakes,
            ..
        } = self;
        contacts.clear();
        touched.clear();
        wakes.clear();
        for pair in pairs {
            let (first, second) = (pair.0 as usize, pair.1 as usize);
            let key = contacts::key(bodies[first].entity, bodies[second].entity);
            if jointed.binary_search(&key).is_ok() {
                continue;
            }
            if !Self::colliding(bodies, first, second) {
                continue;
            }
            let movable = bodies[first].movable() || bodies[second].movable();
            let window = Window::of(bodies, first, second, delta);
            let margin = Vec3::splat(window.gap);
            let first_motion = bodies[first].motion(gravity, delta);
            let second_motion = bodies[second].motion(gravity, delta);
            let start_first = (bodies[first].position, bodies[first].rotation);
            let start_second = (bodies[second].position, bodies[second].rotation);
            let held_reaches = bodies[first].reaches();
            let other_reaches = bodies[second].reaches();
            let mut near = false;
            for (first_part, held) in held_reaches.iter().enumerate() {
                for (second_part, other) in other_reaches.iter().enumerate() {
                    if !held.filter.accepts(other.filter) || !held.reaches(other, margin) {
                        continue;
                    }
                    if held.sensor || other.sensor {
                        let unreported = previous
                            .binary_search_by(|entry| {
                                (entry.couple(), entry.senses()).cmp(&(key, true))
                            })
                            .is_err();
                        if (movable || unreported)
                            && let Some(touch) =
                                Touch::sensor(bodies, first, second, held, other, window, manifolds)
                        {
                            touched.push(touch);
                        }
                        continue;
                    }
                    let entity_first = bodies[first].entity;
                    let entity_second = bodies[second].entity;
                    let canonical = contacts::pair_key(
                        entity_first,
                        entity_second,
                        bodies[first].parts[first_part].entity,
                        bodies[second].parts[second_part].entity,
                    );
                    let mut revived = Vec::new();
                    if let Some(record) = cache.get(&canonical) {
                        let ordered = entity_first <= entity_second;
                        let first_shape = &bodies[first].parts[first_part].shape;
                        let second_shape = &bodies[second].parts[second_part].shape;
                        let shapes_match = if ordered {
                            record.matches(first_shape, second_shape)
                        } else {
                            record.matches(second_shape, first_shape)
                        };
                        let poses = record.poses();
                        let (lead, follow, lead_part, follow_part) = if ordered {
                            (&bodies[first], &bodies[second], first_part, second_part)
                        } else {
                            (&bodies[second], &bodies[first], second_part, first_part)
                        };
                        let moved = contacts::significant(
                            lead,
                            follow,
                            lead_part,
                            follow_part,
                            poses.first,
                            poses.second,
                        );
                        if shapes_match && !moved {
                            revived = contacts::revive(
                                Pair::new(first, second, first_part, second_part),
                                bodies,
                                record,
                                !ordered,
                                window.gap,
                            );
                        }
                    }
                    if !revived.is_empty() {
                        touched.extend(Touch::revived(key, &revived, bodies));
                        contacts.append(&mut revived);
                        near = true;
                        continue;
                    }
                    let touch = Touch::solid(held, other, key, window, manifolds);
                    if manifolds.is_empty() {
                        continue;
                    }
                    near = true;
                    touched.extend(touch);
                    let mut poses = Poses::new(start_first, start_second);
                    if touch.is_none()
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
                        let second_solid = bodies[second].parts[second_part]
                            .solid(struck.second.0, struck.second.1);
                        manifolds.clear();
                        contact::collide(
                            &first_solid,
                            &second_solid,
                            contact::CONTACT_GAP,
                            manifolds,
                        );
                        if manifolds.is_empty() {
                            contact::collide(&held.solid, &other.solid, window.gap, manifolds);
                        } else {
                            poses = Poses::new(struck.first, struck.second);
                        }
                    }
                    if manifolds.is_empty() {
                        continue;
                    }
                    let pair = Pair::new(first, second, first_part, second_part);
                    for manifold in manifolds.drain(..) {
                        contacts.push(solver::contact(
                            Detected {
                                pair,
                                poses,
                                manifold,
                            },
                            bodies,
                            cache,
                        ));
                    }
                }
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

    fn colliding(bodies: &[Body], first: usize, second: usize) -> bool {
        bodies[first].pushable()
            || bodies[second].pushable()
            || bodies[first].senses()
            || bodies[second].senses()
    }

    fn renew(
        &mut self,
        bodies: &[Body],
        jointed: &[(Entity, Entity)],
        parts: (usize, usize),
        touch: Touch,
        window: Window,
    ) -> bool {
        let manifolds = &mut self.manifolds;
        let (first, second) = parts;
        if jointed
            .binary_search(&contacts::key(bodies[first].entity, bodies[second].entity))
            .is_ok()
        {
            return false;
        }
        if !Self::colliding(bodies, first, second) {
            return false;
        }
        let margin = Vec3::splat(window.gap);
        let couple = touch.couple();
        let held_reaches = bodies[first].reaches();
        let other_reaches = bodies[second].reaches();
        for held in held_reaches {
            for other in other_reaches {
                if !held.filter.accepts(other.filter) || !held.reaches(other, margin) {
                    continue;
                }
                if (held.sensor || other.sensor) != touch.senses() {
                    continue;
                }
                let holding = if touch.senses() {
                    Touch::sensor(bodies, first, second, held, other, window, manifolds)
                } else {
                    Touch::solid(held, other, couple, window, manifolds)
                };
                if holding.is_some() {
                    return true;
                }
            }
        }
        false
    }

    fn contact_order(
        bodies: &[Body],
        levels: &[u32],
        contact: &Contact,
    ) -> (u32, contacts::PairKey, u64) {
        let feature = contact
            .points
            .iter()
            .map(|point| point.feature())
            .min()
            .unwrap_or(0);
        let pair = contact.pair;
        (
            levels[pair.first].min(levels[pair.second]),
            contacts::pair_key(
                bodies[pair.first].entity,
                bodies[pair.second].entity,
                bodies[pair.first].parts[pair.first_part].entity,
                bodies[pair.second].parts[pair.second_part].entity,
            ),
            feature,
        )
    }

    fn rebuild(&mut self, bodies: &[Body], levels: &[u32], remaining: usize) {
        let Detection {
            contacts,
            manifolds,
            retired,
            stale,
            ..
        } = self;
        stale.clear();
        for contact in contacts.iter() {
            let pair = contact.pair;
            let first = &bodies[pair.first];
            let second = &bodies[pair.second];
            if contacts::significant(
                first,
                second,
                pair.first_part,
                pair.second_part,
                contact.poses.first,
                contact.poses.second,
            ) && !stale.contains(&pair)
            {
                stale.push(pair);
            }
        }
        if stale.is_empty() {
            return;
        }
        let mut index = 0;
        while index < contacts.len() {
            if stale.contains(&contacts[index].pair) {
                retired.push(contacts.swap_remove(index));
            } else {
                index += 1;
            }
        }
        for stale in stale.drain(..) {
            let first = stale.first;
            let second = stale.second;
            let held = &bodies[first];
            let other = &bodies[second];
            let inflation = ((held.travel.linear - other.travel.linear).length()
                + held.travel.angular
                + other.travel.angular)
                * (remaining as f32 / solver::SUBSTEPS as f32)
                + contact::CONTACT_GAP;
            let held_solid = held.parts[stale.first_part].solid(held.position, held.rotation);
            let other_solid = other.parts[stale.second_part].solid(other.position, other.rotation);
            manifolds.clear();
            contact::collide(&held_solid, &other_solid, inflation, manifolds);
            let poses = Poses::new(
                (held.position, held.rotation),
                (other.position, other.rotation),
            );
            for manifold in manifolds.drain(..) {
                let mut fresh = solver::fresh(
                    Detected {
                        pair: stale,
                        poses,
                        manifold,
                    },
                    bodies,
                );
                for previous in retired.iter() {
                    if previous.pair == stale {
                        fresh.transfer(previous);
                    }
                }
                fresh.prepare_masses(bodies);
                contacts.push(fresh);
            }
        }
        retired.clear();
        contacts.sort_by_key(|held| Self::contact_order(bodies, levels, held));
    }

    fn touching(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.contacts
            .iter()
            .filter(|held| held.touching())
            .map(|held| (held.pair.first, held.pair.second))
    }

    fn remember(&mut self, bodies: &[Body]) {
        self.held.begin();
        for at in 0..self.contacts.len() {
            self.held.record(&self.contacts[at], bodies);
        }
        self.held.settle();
    }
}

use crate::adjacency::Adjacency;
use crate::body::Body;
use crate::broad_phase::BroadPhase;
use crate::contact;
use crate::contacts;
use crate::contacts::{Contacts, PairKey};
use crate::detection::{Detected, Pair, Poses};
use crate::scratch::Scratch;
use crate::solver::{self, Contact};
use crate::touch::{Touch, Window};
use dome_ecs::Entity;
use dome_math::Vec3;

#[derive(Default)]
pub(crate) struct Narrow {
    held: Contacts,
    contacts: Vec<Contact>,
    revived: Vec<Contact>,
    touched: Vec<Touch>,
    merged: Vec<Touch>,
    wakes: Vec<usize>,
    retired: Vec<Contact>,
    stale: Vec<Pair>,
    marks: Vec<bool>,
}

impl Narrow {
    pub(crate) fn forget(&mut self, teleported: &[Entity], rebuilt: &[Entity]) {
        for entity in teleported.iter().chain(rebuilt.iter()) {
            self.held.forget(*entity);
        }
    }

    pub(crate) fn gather(
        &mut self,
        broad: &BroadPhase,
        previous: &[Touch],
        gravity: Vec3,
        delta: f32,
        scratch: &mut Scratch,
    ) {
        let bodies = broad.bodies();
        let pairs = broad.pairs();
        let jointed = broad.jointed();
        let Narrow {
            contacts,
            revived,
            held: cache,
            touched,
            wakes,
            ..
        } = self;
        contacts.clear();
        touched.clear();
        wakes.clear();
        for (first, second) in pairs {
            let key = contacts::key(bodies[first].entity, bodies[second].entity);
            if jointed.linked(first, second) {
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
                                Touch::sensor(bodies, first, second, held, other, window, scratch)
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
                    revived.clear();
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
                            contacts::revive(
                                Pair::new(first, second, first_part, second_part),
                                bodies,
                                record,
                                !ordered,
                                window.gap,
                                revived,
                            );
                        }
                    }
                    if !revived.is_empty() {
                        touched.extend(Touch::revived(key, revived, bodies));
                        contacts.append(revived);
                        near = true;
                        continue;
                    }
                    let touch = Touch::solid(held, other, key, window, scratch);
                    if scratch.manifold.is_empty() {
                        continue;
                    }
                    near = true;
                    touched.extend(touch);
                    let mut poses = Poses::new(start_first, start_second);
                    if touch.is_none()
                        && let Some(struck) = crate::impact::impact(
                            &bodies[first],
                            &bodies[second],
                            Pair::new(first, second, first_part, second_part),
                            first_motion,
                            second_motion,
                            delta,
                            scratch,
                        )
                    {
                        let first_solid =
                            bodies[first].parts[first_part].solid(struck.first.0, struck.first.1);
                        let second_solid = bodies[second].parts[second_part]
                            .solid(struck.second.0, struck.second.1);
                        contact::collide(
                            &first_solid,
                            &second_solid,
                            contact::CONTACT_GAP,
                            scratch,
                        );
                        if scratch.manifold.is_empty() {
                            contact::collide(&held.solid, &other.solid, window.gap, scratch);
                        } else {
                            poses = Poses::new(struck.first, struck.second);
                        }
                    }
                    if scratch.manifold.is_empty() {
                        continue;
                    }
                    let pair = Pair::new(first, second, first_part, second_part);
                    for manifold in scratch.manifold.drain(..) {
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

    pub(crate) fn wakes(&self) -> &[usize] {
        &self.wakes
    }

    pub(crate) fn renewed(
        &mut self,
        bodies: &[Body],
        jointed: &Adjacency,
        previous: &[Touch],
        index: impl Fn(Entity) -> Option<usize>,
        delta: f32,
        scratch: &mut Scratch,
    ) {
        let Narrow {
            touched, merged, ..
        } = self;
        touched.sort_unstable();
        touched.dedup();
        merged.clear();
        let mut at = 0;
        for held in previous {
            while at < touched.len() && touched[at] < *held {
                merged.push(touched[at]);
                at += 1;
            }
            if touched.get(at) == Some(held) {
                merged.push(*held);
                at += 1;
                continue;
            }
            let (Some(first), Some(second)) = (index(held.first()), index(held.second())) else {
                continue;
            };
            let window = Window::of(bodies, first, second, delta);
            if renew(bodies, jointed, scratch, (first, second), *held, window) {
                merged.push(*held);
            }
        }
        merged.extend_from_slice(&touched[at..]);
        std::mem::swap(touched, merged);
    }

    pub(crate) fn order(&mut self, bodies: &[Body], levels: &[u32]) {
        self.contacts
            .sort_by_cached_key(|held| Self::contact_order(bodies, levels, held));
    }

    pub(crate) fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    pub(crate) fn contacts_mut(&mut self) -> &mut [Contact] {
        &mut self.contacts
    }

    pub(crate) fn touching(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.contacts
            .iter()
            .filter(|held| held.touching())
            .map(|held| (held.pair.first, held.pair.second))
    }

    pub(crate) fn remember(&mut self, bodies: &[Body]) {
        self.held.begin();
        for at in 0..self.contacts.len() {
            self.held.record(&self.contacts[at], bodies);
        }
        self.held.prune();
    }

    pub(crate) fn settled(&self) -> &[Touch] {
        &self.touched
    }

    fn colliding(bodies: &[Body], first: usize, second: usize) -> bool {
        bodies[first].pushable()
            || bodies[second].pushable()
            || bodies[first].senses()
            || bodies[second].senses()
    }

    fn contact_order(bodies: &[Body], levels: &[u32], contact: &Contact) -> (u32, PairKey, u64) {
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

    pub(crate) fn refine(
        &mut self,
        bodies: &[Body],
        levels: &[u32],
        remaining: usize,
        scratch: &mut Scratch,
    ) {
        let Narrow {
            contacts,
            retired,
            stale,
            marks,
            ..
        } = self;
        marks.clear();
        marks.resize(contacts.len(), false);
        let mut moved = false;
        for (at, contact) in contacts.iter().enumerate() {
            let pair = contact.pair;
            if contacts::significant(
                &bodies[pair.first],
                &bodies[pair.second],
                pair.first_part,
                pair.second_part,
                contact.poses.first,
                contact.poses.second,
            ) {
                marks[at] = true;
                moved = true;
            }
        }
        if !moved {
            return;
        }
        retired.clear();
        let mut index = 0;
        while index < contacts.len() {
            if marks[index] {
                retired.push(contacts.swap_remove(index));
                marks.swap_remove(index);
            } else {
                index += 1;
            }
        }
        stale.clear();
        stale.extend(retired.iter().map(|held| held.pair));
        stale.sort_unstable();
        stale.dedup();
        for pair in stale.iter().copied() {
            let first = pair.first;
            let second = pair.second;
            let held = &bodies[first];
            let other = &bodies[second];
            let inflation = ((held.travel.linear - other.travel.linear).length()
                + held.travel.angular
                + other.travel.angular)
                * (remaining as f32 / solver::SUBSTEPS as f32)
                + contact::CONTACT_GAP;
            let held_solid = held.parts[pair.first_part].solid(held.position, held.rotation);
            let other_solid = other.parts[pair.second_part].solid(other.position, other.rotation);
            contact::collide(&held_solid, &other_solid, inflation, scratch);
            let poses = Poses::new(
                (held.position, held.rotation),
                (other.position, other.rotation),
            );
            for manifold in scratch.manifold.drain(..) {
                let mut fresh = solver::fresh(
                    Detected {
                        pair,
                        poses,
                        manifold,
                    },
                    bodies,
                );
                for previous in retired.iter() {
                    if previous.pair == pair {
                        fresh.transfer(previous);
                    }
                }
                fresh.prepare_masses(bodies);
                contacts.push(fresh);
            }
        }
        retired.clear();
        contacts.sort_by_cached_key(|held| Self::contact_order(bodies, levels, held));
    }
}

fn renew(
    bodies: &[Body],
    jointed: &Adjacency,
    scratch: &mut Scratch,
    parts: (usize, usize),
    touch: Touch,
    window: Window,
) -> bool {
    let (first, second) = parts;
    if jointed.linked(first, second) {
        return false;
    }
    if !Narrow::colliding(bodies, first, second) {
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
                Touch::sensor(bodies, first, second, held, other, window, scratch)
            } else {
                Touch::solid(held, other, couple, window, scratch)
            };
            if holding.is_some() {
                return true;
            }
        }
    }
    false
}

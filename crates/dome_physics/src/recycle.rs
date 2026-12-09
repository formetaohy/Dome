use crate::Shape;
use crate::body::{Body, BodyKind};
use crate::contact::MANIFOLD_POINTS;
use crate::solver::{self, Contact, ContactPoint};
use arrayvec::ArrayVec;
use dome_ecs::Entity;
use dome_math::{Quat, Vec3};
use std::collections::HashMap;

const TRANSLATION_TOLERANCE: f32 = solver::LINEAR_SLOP * 2.0;
const ROTATION_TOLERANCE: f32 = solver::LINEAR_SLOP * 2.0;

pub(crate) type PairKey = (Entity, Entity, Entity, Entity);

pub(crate) fn pair_key(
    first: Entity,
    second: Entity,
    first_part: Entity,
    second_part: Entity,
) -> PairKey {
    if first <= second {
        (first, second, first_part, second_part)
    } else {
        (second, first, second_part, first_part)
    }
}

struct RecycledPoint {
    feature: u64,
    local_first: Vec3,
    local_second: Vec3,
    tangent: [Vec3; 2],
    separation: f32,
    normal_impulse: f32,
    tangent_impulse: [f32; 2],
}

struct RecycledManifold {
    part: u32,
    normal: Vec3,
    points: ArrayVec<RecycledPoint, MANIFOLD_POINTS>,
}

pub(crate) struct Recycled {
    first_shape: Shape,
    second_shape: Shape,
    pose_first: (Vec3, Quat),
    pose_second: (Vec3, Quat),
    manifolds: Vec<RecycledManifold>,
}

impl Recycled {
    fn capture(contact: &Contact, bodies: &[Body]) -> Self {
        let first = &bodies[contact.first];
        let second = &bodies[contact.second];
        let ordered = first.entity <= second.entity;
        let (lead, follow, lead_part, follow_part) = if ordered {
            (first, second, contact.first_part, contact.second_part)
        } else {
            (second, first, contact.second_part, contact.first_part)
        };
        let (pose_first, pose_second) = if ordered {
            (contact.pose_first, contact.pose_second)
        } else {
            (contact.pose_second, contact.pose_first)
        };
        Self {
            first_shape: lead.parts[lead_part].shape.clone(),
            second_shape: follow.parts[follow_part].shape.clone(),
            pose_first,
            pose_second,
            manifolds: vec![manifold_of(contact, ordered)],
        }
    }

    fn absorb(&mut self, contact: &Contact, bodies: &[Body]) {
        let ordered = bodies[contact.first].entity <= bodies[contact.second].entity;
        let (pose_first, pose_second) = if ordered {
            (contact.pose_first, contact.pose_second)
        } else {
            (contact.pose_second, contact.pose_first)
        };
        assert!(
            pose_first == self.pose_first && pose_second == self.pose_second,
            "the contacts of a part pair split their detection poses",
        );
        self.manifolds.push(manifold_of(contact, ordered));
    }

    pub(crate) fn matches(&self, first_shape: &Shape, second_shape: &Shape) -> bool {
        self.first_shape == *first_shape && self.second_shape == *second_shape
    }

    pub(crate) fn poses(&self) -> ((Vec3, Quat), (Vec3, Quat)) {
        (self.pose_first, self.pose_second)
    }
}

fn manifold_of(contact: &Contact, ordered: bool) -> RecycledManifold {
    let normal = if ordered {
        contact.normal
    } else {
        -contact.normal
    };
    let anchor = if ordered {
        contact.pose_first.1
    } else {
        contact.pose_second.1
    };
    let points = contact
        .points
        .iter()
        .map(|point| {
            let (local_first, local_second) = if ordered {
                (point.local_first, point.local_second)
            } else {
                (point.local_second, point.local_first)
            };
            RecycledPoint {
                feature: point.feature,
                local_first,
                local_second,
                tangent: [
                    anchor.inverse().rotate_vec3(point.tangent[0]),
                    anchor.inverse().rotate_vec3(point.tangent[1]),
                ],
                separation: point.separation,
                normal_impulse: point.normal_impulse,
                tangent_impulse: point.tangent_impulse,
            }
        })
        .collect();
    RecycledManifold {
        part: contact.part,
        normal: anchor.inverse().rotate_vec3(normal),
        points,
    }
}

pub(crate) fn capture_all(contacts: &[Contact], bodies: &[Body], recycled: &mut RecycledContacts) {
    recycled.clear();
    for contact in contacts {
        if contact.points.is_empty() {
            continue;
        }
        let first = &bodies[contact.first];
        let second = &bodies[contact.second];
        let key = pair_key(
            first.entity,
            second.entity,
            first.parts[contact.first_part].entity,
            second.parts[contact.second_part].entity,
        );
        recycled
            .entry(key)
            .and_modify(|record| record.absorb(contact, bodies))
            .or_insert_with(|| Recycled::capture(contact, bodies));
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn significant(
    first: &Body,
    second: &Body,
    first_part: usize,
    second_part: usize,
    pose_first: (Vec3, Quat),
    pose_second: (Vec3, Quat),
) -> bool {
    let translation =
        (first.position - pose_first.0).length() + (second.position - pose_second.0).length();
    if translation > TRANSLATION_TOLERANCE {
        return true;
    }
    let turn_first = (first.rotation * pose_first.1.inverse()).to_axis_angle().1;
    let turn_second = (second.rotation * pose_second.1.inverse())
        .to_axis_angle()
        .1;
    let extent = extent(first, first_part).max(extent(second, second_part));
    (turn_first + turn_second) * extent > ROTATION_TOLERANCE
}

fn extent(body: &Body, part: usize) -> f32 {
    if body.rigid.kind == BodyKind::Static {
        return 0.0;
    }
    body.parts[part].shape.radius()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn revive(
    first: usize,
    second: usize,
    first_part: usize,
    second_part: usize,
    bodies: &[Body],
    recycled: &Recycled,
    flipped: bool,
    gap: f32,
) -> Vec<Contact> {
    let held = &bodies[first];
    let other = &bodies[second];
    let first_collider = &held.parts[first_part].collider;
    let second_collider = &other.parts[second_part].collider;
    let friction = (first_collider.friction() * second_collider.friction()).sqrt();
    let restitution = first_collider
        .restitution()
        .max(second_collider.restitution());
    let (pose_first, pose_second) = if flipped {
        (recycled.pose_second, recycled.pose_first)
    } else {
        (recycled.pose_first, recycled.pose_second)
    };
    let anchor = if flipped {
        other.rotation
    } else {
        held.rotation
    };
    let mut contacts = Vec::with_capacity(recycled.manifolds.len());
    for manifold in &recycled.manifolds {
        let signed = if flipped {
            -manifold.normal
        } else {
            manifold.normal
        };
        let normal = anchor.rotate_vec3(signed);
        let mut points = ArrayVec::<ContactPoint, MANIFOLD_POINTS>::new();
        for point in &manifold.points {
            let (local_first, local_second) = if flipped {
                (point.local_second, point.local_first)
            } else {
                (point.local_first, point.local_second)
            };
            let world_first = held.position + held.rotation.rotate_vec3(local_first);
            let world_second = other.position + other.rotation.rotate_vec3(local_second);
            let live = (world_second - world_first).dot(normal) + point.separation;
            if live > gap {
                continue;
            }
            points.push(ContactPoint {
                feature: point.feature,
                local_first,
                local_second,
                separation: point.separation,
                tangent: solver::aligned(
                    [
                        anchor.rotate_vec3(point.tangent[0]),
                        anchor.rotate_vec3(point.tangent[1]),
                    ],
                    normal,
                ),
                normal_mass: 0.0,
                tangent_mass: [0.0; 2],
                normal_impulse: point.normal_impulse,
                tangent_impulse: point.tangent_impulse,
            });
        }
        if points.is_empty() {
            continue;
        }
        contacts.push(Contact::revived(
            first,
            second,
            first_part,
            second_part,
            manifold.part,
            normal,
            friction,
            restitution,
            points,
            pose_first,
            pose_second,
        ));
    }
    contacts
}

pub(crate) type RecycledContacts = HashMap<PairKey, Recycled>;

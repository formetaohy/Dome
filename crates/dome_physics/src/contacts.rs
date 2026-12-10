use crate::Shape;
use crate::body::{Body, BodyKind};
use crate::contact::MANIFOLD_POINTS;
use crate::detection::{Pair, Poses};
use crate::solver::{self, Contact, ContactPoint};
use arrayvec::ArrayVec;
use dome_ecs::Entity;
use dome_math::{Quat, Vec3};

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

pub(crate) fn key(first: Entity, second: Entity) -> (Entity, Entity) {
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}

pub(crate) struct Held {
    pair: PairKey,
    first_shape: Shape,
    second_shape: Shape,
    poses: Poses,
    epoch: u64,
    manifolds: Vec<Manifold>,
}

struct Manifold {
    part: u32,
    normal: Vec3,
    points: ArrayVec<Point, MANIFOLD_POINTS>,
}

struct Point {
    feature: u64,
    local_first: Vec3,
    local_second: Vec3,
    tangent: [Vec3; 2],
    separation: f32,
    normal_impulse: f32,
    tangent_impulse: [f32; 2],
    used: bool,
}

#[derive(Default)]
pub(crate) struct Contacts {
    held: Vec<Held>,
    epoch: u64,
}

impl Contacts {
    pub(crate) fn get(&self, pair: &PairKey) -> Option<&Held> {
        self.held
            .binary_search_by(|held| held.pair.cmp(pair))
            .ok()
            .map(|at| &self.held[at])
    }

    pub(crate) fn get_mut(&mut self, pair: &PairKey) -> Option<&mut Held> {
        self.held
            .binary_search_by(|held| held.pair.cmp(pair))
            .ok()
            .map(|at| &mut self.held[at])
    }

    pub(crate) fn forget(&mut self, entity: Entity) {
        self.held
            .retain(|held| held.pair.0 != entity && held.pair.1 != entity);
    }

    pub(crate) fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub(crate) fn record(&mut self, contact: &Contact, bodies: &[Body]) {
        if contact.points.is_empty() {
            return;
        }
        let pair = contact.pair;
        let first = &bodies[pair.first];
        let second = &bodies[pair.second];
        let key = pair_key(
            first.entity,
            second.entity,
            first.parts[pair.first_part].entity,
            second.parts[pair.second_part].entity,
        );
        let ordered = first.entity <= second.entity;
        let manifold = manifold_of(contact, ordered);
        let poses = if ordered {
            contact.poses
        } else {
            contact.poses.turned()
        };
        let (lead, follow, lead_part, follow_part) = if ordered {
            (first, second, pair.first_part, pair.second_part)
        } else {
            (second, first, pair.second_part, pair.first_part)
        };
        match self.held.binary_search_by(|held| held.pair.cmp(&key)) {
            Ok(at) => {
                let held = &mut self.held[at];
                if held.epoch == self.epoch {
                    assert!(
                        poses == held.poses,
                        "the contacts of a part pair split their detection poses",
                    );
                } else {
                    held.epoch = self.epoch;
                    held.poses = poses;
                    held.first_shape = lead.parts[lead_part].shape.clone();
                    held.second_shape = follow.parts[follow_part].shape.clone();
                    held.manifolds.clear();
                }
                held.manifolds.push(manifold);
            }
            Err(at) => {
                self.held.insert(
                    at,
                    Held {
                        pair: key,
                        first_shape: lead.parts[lead_part].shape.clone(),
                        second_shape: follow.parts[follow_part].shape.clone(),
                        poses,
                        epoch: self.epoch,
                        manifolds: vec![manifold],
                    },
                );
            }
        }
    }

    pub(crate) fn prune(&mut self) {
        let epoch = self.epoch;
        self.held.retain(|held| held.epoch == epoch);
    }

    pub(crate) fn take_impulse(
        &mut self,
        pair: PairKey,
        feature: u64,
        rotation: Quat,
        flipped: bool,
    ) -> Option<(Vec3, [Vec3; 2], f32, [f32; 2])> {
        let held = self.get_mut(&pair)?;
        for manifold in &mut held.manifolds {
            for point in &mut manifold.points {
                if point.feature == feature && !point.used {
                    point.used = true;
                    if point.normal_impulse <= 0.0
                        && point.tangent_impulse[0] == 0.0
                        && point.tangent_impulse[1] == 0.0
                    {
                        return None;
                    }
                    let signed = if flipped {
                        -manifold.normal
                    } else {
                        manifold.normal
                    };
                    let normal = rotation.rotate_vec3(signed);
                    let tangent = solver::aligned(
                        [
                            rotation.rotate_vec3(point.tangent[0]),
                            rotation.rotate_vec3(point.tangent[1]),
                        ],
                        normal,
                    );
                    return Some((normal, tangent, point.normal_impulse, point.tangent_impulse));
                }
            }
        }
        None
    }
}

impl Held {
    pub(crate) fn matches(&self, first_shape: &Shape, second_shape: &Shape) -> bool {
        self.first_shape == *first_shape && self.second_shape == *second_shape
    }

    pub(crate) fn poses(&self) -> Poses {
        self.poses
    }
}

fn manifold_of(contact: &Contact, ordered: bool) -> Manifold {
    let normal = if ordered {
        contact.normal
    } else {
        -contact.normal
    };
    let anchor = if ordered {
        contact.poses.first.1
    } else {
        contact.poses.second.1
    };
    let inverse = anchor.inverse();
    let points = contact
        .points
        .iter()
        .map(|point| {
            let (local_first, local_second) = if ordered {
                (point.local_first, point.local_second)
            } else {
                (point.local_second, point.local_first)
            };
            Point {
                feature: point.feature,
                local_first,
                local_second,
                tangent: [
                    inverse.rotate_vec3(point.tangent[0]),
                    inverse.rotate_vec3(point.tangent[1]),
                ],
                separation: point.separation,
                normal_impulse: point.normal_impulse,
                tangent_impulse: point.tangent_impulse,
                used: false,
            }
        })
        .collect();
    Manifold {
        part: contact.part,
        normal: inverse.rotate_vec3(normal),
        points,
    }
}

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

pub(crate) fn revive(
    pair: Pair,
    bodies: &[Body],
    held: &Held,
    flipped: bool,
    gap: f32,
    contacts: &mut Vec<Contact>,
) {
    let held_body = &bodies[pair.first];
    let other = &bodies[pair.second];
    let poses = if flipped {
        held.poses.turned()
    } else {
        held.poses
    };
    let anchor = if flipped {
        other.rotation
    } else {
        held_body.rotation
    };
    for manifold in &held.manifolds {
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
            let world_first = held_body.position + held_body.rotation.rotate_vec3(local_first);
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
            pair,
            manifold.part,
            normal,
            poses,
            points,
            bodies,
        ));
    }
}

use crate::Shape;
use crate::body::Body;
use crate::contact::MANIFOLD_POINTS;
use crate::detection::{Pair, Poses};
use crate::solver::{self, Contact, ContactPoint};
use crate::state::feed_pose;
use crate::tangent::Tangent;
use arrayvec::ArrayVec;
use dome_ecs::{Entity, State, StateHasher};
use dome_math::{Quat, Vec2, Vec3};

const DISPLACEMENT_TOLERANCE: f32 = solver::LINEAR_SLOP * 2.0;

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
    roll_impulse: Vec3,
    points: ArrayVec<Point, MANIFOLD_POINTS>,
}

struct Point {
    feature: u64,
    local_first: Vec3,
    local_second: Vec3,
    tangent: [Vec3; 2],
    separation: f32,
    normal_impulse: f32,
    tangent_impulse: Vec2,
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
    ) -> Option<(Vec3, [Vec3; 2], f32, Vec2)> {
        let held = self.get_mut(&pair)?;
        for manifold in &mut held.manifolds {
            for point in &mut manifold.points {
                if point.feature == feature && !point.used {
                    point.used = true;
                    if point.normal_impulse <= 0.0
                        && point.tangent_impulse.x == 0.0
                        && point.tangent_impulse.y == 0.0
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
                    let tangent_impulse = if flipped {
                        Vec2::new(-point.tangent_impulse.x, point.tangent_impulse.y)
                    } else {
                        point.tangent_impulse
                    };
                    return Some((normal, tangent, point.normal_impulse, tangent_impulse));
                }
            }
        }
        None
    }

    pub(crate) fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.epoch);
        state.feed_u64(self.held.len() as u64);
        for held in &self.held {
            state.feed_entity(held.pair.0);
            state.feed_entity(held.pair.1);
            state.feed_entity(held.pair.2);
            state.feed_entity(held.pair.3);
            held.first_shape.feed_state(state);
            held.second_shape.feed_state(state);
            feed_pose(held.poses.first.0, held.poses.first.1, state);
            feed_pose(held.poses.second.0, held.poses.second.1, state);
            state.feed_u64(held.epoch);
            state.feed_u64(held.manifolds.len() as u64);
            for manifold in &held.manifolds {
                state.feed_u32(manifold.part);
                state.feed_vec3(manifold.normal);
                state.feed_vec3(manifold.roll_impulse);
                state.feed_u64(manifold.points.len() as u64);
                for point in &manifold.points {
                    state.feed_u64(point.feature);
                    state.feed_vec3(point.local_first);
                    state.feed_vec3(point.local_second);
                    for axis in point.tangent {
                        state.feed_vec3(axis);
                    }
                    state.feed_f32(point.separation);
                    state.feed_f32(point.normal_impulse);
                    state.feed_f32(point.tangent_impulse.x);
                    state.feed_f32(point.tangent_impulse.y);
                    state.feed_bool(point.used);
                }
            }
        }
    }
}

impl Held {
    pub(crate) fn matches(&self, first_shape: &Shape, second_shape: &Shape) -> bool {
        self.first_shape == *first_shape && self.second_shape == *second_shape
    }

    pub(crate) fn moved(&self, lead: &Body, follow: &Body) -> bool {
        displaced(
            lead,
            follow,
            self.poses,
            self.manifolds.iter().flat_map(|held| {
                held.points
                    .iter()
                    .map(|point| (point.local_first, point.local_second))
            }),
        )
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
                    inverse.rotate_vec3(point.tangent.axes()[0]),
                    inverse.rotate_vec3(point.tangent.axes()[1]),
                ],
                separation: point.separation,
                normal_impulse: point.normal_impulse,
                tangent_impulse: point.tangent.impulse,
                used: false,
            }
        })
        .collect();
    Manifold {
        part: contact.part,
        normal: inverse.rotate_vec3(normal),
        roll_impulse: if ordered {
            contact.roll_impulse
        } else {
            -contact.roll_impulse
        },
        points,
    }
}

pub(crate) fn displaced(
    first: &Body,
    second: &Body,
    poses: Poses,
    points: impl Iterator<Item = (Vec3, Vec3)>,
) -> bool {
    points.into_iter().any(|(local_first, local_second)| {
        let held = first.position + first.rotation.rotate_vec3(local_first)
            - (poses.first.0 + poses.first.1.rotate_vec3(local_first));
        let other = second.position + second.rotation.rotate_vec3(local_second)
            - (poses.second.0 + poses.second.1.rotate_vec3(local_second));
        held.length() > DISPLACEMENT_TOLERANCE || other.length() > DISPLACEMENT_TOLERANCE
    })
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
                tangent: Tangent::revived(
                    solver::aligned(
                        [
                            anchor.rotate_vec3(point.tangent[0]),
                            anchor.rotate_vec3(point.tangent[1]),
                        ],
                        normal,
                    ),
                    if flipped {
                        Vec2::new(-point.tangent_impulse.x, point.tangent_impulse.y)
                    } else {
                        point.tangent_impulse
                    },
                ),
                normal_mass: 0.0,
                normal_impulse: point.normal_impulse,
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
            if flipped {
                -manifold.roll_impulse
            } else {
                manifold.roll_impulse
            },
            bodies,
        ));
    }
}

impl dome_ecs::State for Contacts {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        Contacts::feed_state(self, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::{StateHasher, World};
    use dome_math::{Quat, Vec3};

    fn digest(contacts: &Contacts) -> u64 {
        let mut state = StateHasher::new();
        contacts.feed_state(&mut state);
        state.finish()
    }

    fn sample_point() -> Point {
        Point {
            feature: 7,
            local_first: Vec3::new(0.5, 0.0, 0.0),
            local_second: Vec3::new(-0.5, 0.0, 0.0),
            tangent: [Vec3::X, Vec3::Z],
            separation: -0.01,
            normal_impulse: 2.0,
            tangent_impulse: dome_math::Vec2::new(0.1, 0.2),
            used: false,
        }
    }

    fn sample_manifold() -> Manifold {
        Manifold {
            part: 0,
            normal: Vec3::Y,
            roll_impulse: Vec3::ZERO,
            points: ArrayVec::from_iter([sample_point()]),
        }
    }

    fn cached_contacts() -> Contacts {
        let mut world = World::new();
        let a = world.spawn();
        let b = world.spawn();
        let c = world.spawn();
        let d = world.spawn();
        let manifold = sample_manifold();
        Contacts {
            held: vec![Held {
                pair: (a, b, c, d),
                first_shape: Shape::sphere(0.5),
                second_shape: Shape::sphere(0.5),
                poses: Poses::new(
                    (Vec3::ZERO, Quat::IDENTITY),
                    (Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY),
                ),
                epoch: 3,
                manifolds: vec![manifold],
            }],
            epoch: 4,
        }
    }

    fn assert_effect(name: &str, mutate: impl FnOnce(&mut Contacts)) {
        let base = cached_contacts();
        let before = digest(&base);
        let mut held = cached_contacts();
        mutate(&mut held);
        assert_ne!(before, digest(&held), "{name}");
    }

    #[test]
    fn contact_cache_impulses_reach_the_digest() {
        let mut contacts = cached_contacts();
        let rest = digest(&contacts);
        contacts.held[0].manifolds[0].points[0].normal_impulse = 4.0;
        assert_ne!(rest, digest(&contacts));
        contacts.held[0].manifolds[0].points[0].normal_impulse = 2.0;
        contacts.held[0].manifolds[0].points[0].tangent_impulse.x = 0.5;
        assert_ne!(rest, digest(&contacts));
        contacts.held[0].manifolds[0].points[0].tangent_impulse.x = 0.1;
        contacts.held[0].manifolds[0].roll_impulse = Vec3::X;
        assert_ne!(rest, digest(&contacts));
        contacts.held[0].manifolds[0].roll_impulse = Vec3::ZERO;
        contacts.held[0].poses.first.0 = Vec3::new(0.0, 0.5, 0.0);
        assert_ne!(rest, digest(&contacts));
    }

    #[test]
    fn every_contact_cache_field_reaches_the_digest() {
        assert_effect("contacts epoch", |contacts| {
            contacts.epoch = contacts.epoch.wrapping_add(1);
        });
        assert_effect("contacts held", |contacts| {
            let mut other = cached_contacts();
            contacts.held.push(other.held.pop().unwrap());
        });
        assert_effect("held pair", |contacts| {
            let held = &mut contacts.held[0];
            held.pair = (held.pair.1, held.pair.0, held.pair.3, held.pair.2);
        });
        assert_effect("held first_shape", |contacts| {
            contacts.held[0].first_shape = Shape::cuboid(Vec3::ONE);
        });
        assert_effect("held second_shape", |contacts| {
            contacts.held[0].second_shape = Shape::cuboid(Vec3::ONE);
        });
        assert_effect("held poses", |contacts| {
            contacts.held[0].poses.first.0 = Vec3::X;
        });
        assert_effect("held epoch", |contacts| {
            contacts.held[0].epoch = contacts.held[0].epoch.wrapping_add(1);
        });
        assert_effect("held manifolds", |contacts| {
            contacts.held[0].manifolds.push(sample_manifold());
        });
        assert_effect("manifold part", |contacts| {
            contacts.held[0].manifolds[0].part = 1;
        });
        assert_effect("manifold normal", |contacts| {
            contacts.held[0].manifolds[0].normal = Vec3::X;
        });
        assert_effect("manifold roll_impulse", |contacts| {
            contacts.held[0].manifolds[0].roll_impulse = Vec3::X;
        });
        assert_effect("manifold points", |contacts| {
            contacts.held[0].manifolds[0].points.push(sample_point());
        });
        assert_effect("point feature", |contacts| {
            contacts.held[0].manifolds[0].points[0].feature = 8;
        });
        assert_effect("point local_first", |contacts| {
            contacts.held[0].manifolds[0].points[0].local_first = Vec3::X;
        });
        assert_effect("point local_second", |contacts| {
            contacts.held[0].manifolds[0].points[0].local_second = Vec3::X;
        });
        assert_effect("point tangent", |contacts| {
            contacts.held[0].manifolds[0].points[0].tangent[0] = Vec3::Y;
        });
        assert_effect("point separation", |contacts| {
            contacts.held[0].manifolds[0].points[0].separation = -0.02;
        });
        assert_effect("point normal_impulse", |contacts| {
            contacts.held[0].manifolds[0].points[0].normal_impulse = 3.0;
        });
        assert_effect("point tangent_impulse", |contacts| {
            contacts.held[0].manifolds[0].points[0].tangent_impulse.y = 0.3;
        });
        assert_effect("point used", |contacts| {
            contacts.held[0].manifolds[0].points[0].used = true;
        });
    }
}

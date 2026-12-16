use crate::body::Body;
use crate::contact::MANIFOLD_POINTS;
use crate::contacts::Contacts;
use crate::detection::{Detected, Pair, Poses};
use crate::tangent::{self, Tangent};
use arrayvec::ArrayVec;
use dome_ecs::{State, StateHasher};
use dome_math::{Mat3, Vec2, Vec3};

pub(crate) const SUBSTEPS: usize = 8;
pub(crate) const SOLVE_ITERATIONS: usize = 4;
pub(crate) const LINEAR_SLOP: f32 = 0.005;
pub(crate) const MAX_CORRECTION: f32 = 0.2;
const CORRECTION_RATE: f32 = 0.2;
const RESTITUTION_VELOCITY: f32 = 1.0;
const CACHE_ALIGNMENT: f32 = 0.98;

pub(crate) struct Contact {
    pub pair: Pair,
    pub part: u32,
    pub normal: Vec3,
    pub friction: f32,
    pub rolling: f32,
    pub roll_radius: f32,
    pub restitution: f32,
    pub points: ArrayVec<ContactPoint, MANIFOLD_POINTS>,
    pub poses: Poses,
    pub roll_impulse: Vec3,
    bounce: Option<Bounce>,
}

#[derive(Clone, Copy)]
struct Bounce {
    local_first: Vec3,
    local_second: Vec3,
    target: f32,
}

pub(crate) struct ContactPoint {
    pub(crate) feature: u64,
    pub(crate) local_first: Vec3,
    pub(crate) local_second: Vec3,
    pub(crate) separation: f32,
    pub(crate) tangent: Tangent,
    pub(crate) normal_mass: f32,
    pub(crate) normal_impulse: f32,
}

impl ContactPoint {
    pub(crate) fn feature(&self) -> u64 {
        self.feature
    }
}

impl Contact {
    pub(crate) fn revived(
        pair: Pair,
        part: u32,
        normal: Vec3,
        poses: Poses,
        points: ArrayVec<ContactPoint, MANIFOLD_POINTS>,
        roll_impulse: Vec3,
        bodies: &[Body],
    ) -> Self {
        let held = &bodies[pair.first];
        let other = &bodies[pair.second];
        let held_collider = &held.parts[pair.first_part].collider;
        let other_collider = &other.parts[pair.second_part].collider;
        let rolling = (held_collider.rolling_friction() * other_collider.rolling_friction()).sqrt();
        let mut roll_radius = f32::INFINITY;
        for point in &points {
            roll_radius =
                roll_radius.min(point.local_first.length().min(point.local_second.length()));
        }
        let roll_radius = if roll_radius.is_finite() {
            roll_radius
        } else {
            0.0
        };
        Self {
            pair,
            part,
            normal,
            friction: (held_collider.friction() * other_collider.friction()).sqrt(),
            rolling,
            roll_radius,
            restitution: held_collider
                .restitution()
                .max(other_collider.restitution()),
            points,
            poses,
            roll_impulse,
            bounce: None,
        }
    }

    pub(crate) fn transfer(&mut self, stale: &Contact) {
        let normal = self.normal;
        if stale.normal.dot(normal) < CACHE_ALIGNMENT {
            return;
        }
        for point in &mut self.points {
            for old in &stale.points {
                if old.feature == point.feature {
                    point.tangent.set_axes(aligned(old.tangent.axes(), normal));
                    point.normal_impulse = old.normal_impulse;
                    point.tangent.set_impulse(old.tangent.impulse);
                    break;
                }
            }
        }
        self.roll_impulse = stale.roll_impulse;
        if self.bounce.is_none() {
            self.bounce = stale.bounce;
        }
    }

    pub(crate) fn moved(&self, bodies: &[Body]) -> bool {
        crate::contacts::displaced(
            &bodies[self.pair.first],
            &bodies[self.pair.second],
            self.poses,
            self.points
                .iter()
                .map(|point| (point.local_first, point.local_second)),
        )
    }

    fn separation(&self, bodies: &[Body], point: &ContactPoint) -> f32 {
        let first = &bodies[self.pair.first];
        let second = &bodies[self.pair.second];
        let offset_first = first.rotation.rotate_vec3(point.local_first);
        let offset_second = second.rotation.rotate_vec3(point.local_second);
        (second.position + offset_second - first.position - offset_first).dot(self.normal)
            + point.separation
    }

    pub(crate) fn live_touching(&self, bodies: &[Body]) -> bool {
        self.points
            .iter()
            .any(|point| self.separation(bodies, point) <= LINEAR_SLOP)
    }

    pub(crate) fn live_separation(&self, bodies: &[Body], point: &ContactPoint) -> f32 {
        self.separation(bodies, point)
    }
}

pub(crate) fn contact(detected: Detected, bodies: &[Body], held: &mut Contacts) -> Contact {
    let pair = detected.pair;
    let held_body = &bodies[pair.first];
    let other = &bodies[pair.second];
    let ordered = held_body.entity <= other.entity;
    let lead_rotation = if ordered {
        held_body.rotation
    } else {
        other.rotation
    };
    let mut contact = fresh(detected, bodies);
    let pair = crate::contacts::pair_key(
        held_body.entity,
        other.entity,
        held_body.parts[pair.first_part].entity,
        other.parts[pair.second_part].entity,
    );
    for point in &mut contact.points {
        let Some((normal, axes, normal_impulse, tangent_impulse)) =
            held.take_impulse(pair, point.feature, lead_rotation, !ordered)
        else {
            continue;
        };
        if normal.dot(contact.normal) < CACHE_ALIGNMENT {
            continue;
        }
        point.tangent.set_axes(axes);
        point.normal_impulse = normal_impulse;
        point.tangent.set_impulse(tangent_impulse);
    }
    contact
}

pub(crate) fn fresh(detected: Detected, bodies: &[Body]) -> Contact {
    let Detected {
        pair,
        poses,
        manifold,
    } = detected;
    let part = manifold.part;
    let tangent = tangent_basis(manifold.normal);
    let points: ArrayVec<ContactPoint, MANIFOLD_POINTS> = manifold
        .points
        .into_iter()
        .map(|point| {
            debug_assert_eq!(
                point.feature >> 32,
                u64::from(part),
                "a manifold point of feature {:x} escapes the part {part} its manifold carries",
                point.feature,
            );
            let local_first = poses
                .first
                .1
                .inverse()
                .rotate_vec3(point.position - poses.first.0);
            let local_second = poses
                .second
                .1
                .inverse()
                .rotate_vec3(point.position - poses.second.0);
            ContactPoint {
                feature: point.feature,
                local_first,
                local_second,
                separation: point.separation,
                tangent: Tangent::new(tangent),
                normal_mass: 0.0,
                normal_impulse: 0.0,
            }
        })
        .collect();
    Contact::revived(
        pair,
        part,
        manifold.normal,
        poses,
        points,
        Vec3::ZERO,
        bodies,
    )
}

impl Contact {
    pub(crate) fn prepare_masses(&mut self, bodies: &[Body]) {
        let normal = self.normal;
        let (first, second) = (&bodies[self.pair.first], &bodies[self.pair.second]);
        for point in &mut self.points {
            let offset_first = first.rotation.rotate_vec3(point.local_first);
            let offset_second = second.rotation.rotate_vec3(point.local_second);
            point.normal_mass = effective_mass(first, second, offset_first, offset_second, normal);
            point
                .tangent
                .prepare(first, second, offset_first, offset_second);
        }
    }
}

pub(crate) fn prepare(bodies: &[Body], contacts: &mut [Contact]) {
    for contact in contacts.iter_mut() {
        contact.prepare_masses(bodies);
        let normal = contact.normal;
        let restitution = contact.restitution;
        let (first, second) = (&bodies[contact.pair.first], &bodies[contact.pair.second]);
        let mut centroid = (Vec3::ZERO, Vec3::ZERO);
        let mut approach = f32::INFINITY;
        for point in &contact.points {
            let offset_first = first.rotation.rotate_vec3(point.local_first);
            let offset_second = second.rotation.rotate_vec3(point.local_second);
            centroid.0 += point.local_first;
            centroid.1 += point.local_second;
            let velocity = (second.point_velocity(offset_second)
                - first.point_velocity(offset_first))
            .dot(normal);
            approach = approach.min(velocity);
        }
        let count = contact.points.len() as f32;
        contact.bounce = (approach < -RESTITUTION_VELOCITY).then(|| Bounce {
            local_first: centroid.0 / count,
            local_second: centroid.1 / count,
            target: -restitution * approach,
        });
    }
}

pub(crate) fn warm_start(bodies: &mut [Body], contacts: &mut [Contact]) {
    for contact in contacts.iter_mut() {
        if resting(bodies, contact) {
            continue;
        }
        let (first, second) = (contact.pair.first, contact.pair.second);
        let normal = contact.normal;
        for index in 0..contact.points.len() {
            let separation = {
                let contact_ref = &*contact;
                contact_ref.live_separation(bodies, &contact_ref.points[index])
            };
            let point = &mut contact.points[index];
            if separation > LINEAR_SLOP {
                point.normal_impulse = 0.0;
                point.tangent.set_impulse(Vec2::ZERO);
                continue;
            }
            let impulse = normal * point.normal_impulse + point.tangent.world_impulse();
            if impulse.length_squared() <= 0.0 {
                continue;
            }
            let offset_first = bodies[first].rotation.rotate_vec3(point.local_first);
            let offset_second = bodies[second].rotation.rotate_vec3(point.local_second);
            let (held, other) = pair_mut(bodies, first, second);
            held.apply_impulse(offset_first, -impulse);
            other.apply_impulse(offset_second, impulse);
        }
    }
}

pub(crate) fn impact(bodies: &mut [Body], contacts: &mut [Contact], delta: f32) {
    for contact in contacts.iter_mut() {
        if resting(bodies, contact) || contact.points.is_empty() {
            continue;
        }
        let normal = contact.normal;
        let first = &bodies[contact.pair.first];
        let second = &bodies[contact.pair.second];
        let count = contact.points.len() as f32;
        let mut offset_first = Vec3::ZERO;
        let mut offset_second = Vec3::ZERO;
        let mut separation = 0.0;
        for point in &contact.points {
            offset_first += first.rotation.rotate_vec3(point.local_first);
            offset_second += second.rotation.rotate_vec3(point.local_second);
            separation += point.separation;
        }
        offset_first /= count;
        offset_second /= count;
        separation /= count;
        separation += (second.position + offset_second - first.position - offset_first).dot(normal);
        let target = if separation > 0.0 {
            -separation / delta
        } else {
            0.0
        };
        let velocity =
            (second.point_velocity(offset_second) - first.point_velocity(offset_first)).dot(normal);
        if velocity >= target {
            continue;
        }
        let mass = effective_mass(first, second, offset_first, offset_second, normal);
        if mass <= 0.0 {
            continue;
        }
        let impulse = (target - velocity) * mass;
        let share = impulse / count;
        for point in &mut contact.points {
            point.normal_impulse += share;
        }
        let (first, second) = pair_mut(bodies, contact.pair.first, contact.pair.second);
        first.apply_impulse(offset_first, normal * -impulse);
        second.apply_impulse(offset_second, normal * impulse);
    }
}

pub(crate) fn solve(bodies: &mut [Body], contacts: &mut [Contact], delta: f32, forward: bool) {
    for contact in contacts.iter_mut() {
        if resting(bodies, contact) {
            continue;
        }
        let (first, second) = (contact.pair.first, contact.pair.second);
        let normal = contact.normal;
        let friction = contact.friction;
        for step in 0..contact.points.len() {
            let index = if forward {
                step
            } else {
                contact.points.len() - 1 - step
            };
            let point = &mut contact.points[index];
            let offset_first = bodies[first].rotation.rotate_vec3(point.local_first);
            let offset_second = bodies[second].rotation.rotate_vec3(point.local_second);
            let separation =
                (bodies[second].position + offset_second - bodies[first].position - offset_first)
                    .dot(normal)
                    + point.separation;
            let target = if separation > 0.0 {
                -separation / delta
            } else {
                0.0
            };
            let velocity = (bodies[second].point_velocity(offset_second)
                - bodies[first].point_velocity(offset_first))
            .dot(normal);
            let total = (point.normal_impulse + (target - velocity) * point.normal_mass).max(0.0);
            let applied = total - point.normal_impulse;
            point.normal_impulse = total;
            let (held, other) = pair_mut(bodies, first, second);
            held.apply_impulse(offset_first, normal * -applied);
            other.apply_impulse(offset_second, normal * applied);
        }
        for step in 0..contact.points.len() {
            let index = if forward {
                step
            } else {
                contact.points.len() - 1 - step
            };
            let point = &mut contact.points[index];
            let offset_first = bodies[first].rotation.rotate_vec3(point.local_first);
            let offset_second = bodies[second].rotation.rotate_vec3(point.local_second);
            let (held, other) = pair_mut(bodies, first, second);
            let relative = other.point_velocity(offset_second) - held.point_velocity(offset_first);
            let impulse = point
                .tangent
                .solve(relative, friction * point.normal_impulse);
            held.apply_impulse(offset_first, -impulse);
            other.apply_impulse(offset_second, impulse);
        }
        roll(bodies, contact);
    }
}

fn roll(bodies: &mut [Body], contact: &mut Contact) {
    let normal: f32 = contact
        .points
        .iter()
        .map(|point| point.normal_impulse)
        .sum();
    let Some(mass) = angular_mass(&bodies[contact.pair.first], &bodies[contact.pair.second])
        .filter(|_| normal > 0.0 && contact.rolling > 0.0)
    else {
        contact.roll_impulse = Vec3::ZERO;
        return;
    };
    let relative = bodies[contact.pair.second].angular_velocity()
        - bodies[contact.pair.first].angular_velocity();
    let limit = contact.rolling * normal * contact.roll_radius;
    let total = clamp_length(contact.roll_impulse - mass.mul_vec3(relative), limit);
    let applied = total - contact.roll_impulse;
    contact.roll_impulse = total;
    let (first, second) = pair_mut(bodies, contact.pair.first, contact.pair.second);
    first.apply_angular_impulse(-applied);
    second.apply_angular_impulse(applied);
}

fn angular_mass(first: &Body, second: &Body) -> Option<Mat3> {
    let mut response = Mat3::from_diagonal(Vec3::ZERO);
    if first.movable() {
        response = add(response, first.inverse_inertia);
    }
    if second.movable() {
        response = add(response, second.inverse_inertia);
    }
    let determinant = response.determinant();
    (determinant > f32::MIN_POSITIVE && determinant.is_finite()).then(|| response.inverse())
}

fn add(left: Mat3, right: Mat3) -> Mat3 {
    Mat3::from_cols(
        left.col(0) + right.col(0),
        left.col(1) + right.col(1),
        left.col(2) + right.col(2),
    )
}

fn clamp_length(vector: Vec3, limit: f32) -> Vec3 {
    let length = vector.length();
    if length > limit {
        vector * (limit / length)
    } else {
        vector
    }
}

pub(crate) fn bounce(bodies: &mut [Body], contacts: &[Contact]) {
    for contact in contacts {
        let Some(bounce) = &contact.bounce else {
            continue;
        };
        if resting(bodies, contact) {
            continue;
        }
        let touching = contact
            .points
            .iter()
            .any(|point| contact.separation(bodies, point) <= LINEAR_SLOP);
        if !touching {
            continue;
        }
        let (offset_first, offset_second, mass, velocity) = {
            let first = &bodies[contact.pair.first];
            let second = &bodies[contact.pair.second];
            let offset_first = first.rotation.rotate_vec3(bounce.local_first);
            let offset_second = second.rotation.rotate_vec3(bounce.local_second);
            let velocity = (second.point_velocity(offset_second)
                - first.point_velocity(offset_first))
            .dot(contact.normal);
            let mass = effective_mass(first, second, offset_first, offset_second, contact.normal);
            (offset_first, offset_second, mass, velocity)
        };
        let impulse = ((bounce.target - velocity) * mass).max(0.0);
        if impulse <= 0.0 {
            continue;
        }
        let (first, second) = pair_mut(bodies, contact.pair.first, contact.pair.second);
        first.apply_impulse(offset_first, contact.normal * -impulse);
        second.apply_impulse(offset_second, contact.normal * impulse);
    }
}

pub(crate) fn separate(bodies: &mut [Body], contacts: &[Contact], budget: f32) {
    for contact in contacts {
        if resting(bodies, contact) {
            continue;
        }
        let normal = contact.normal;
        for point in &contact.points {
            let first = &bodies[contact.pair.first];
            let second = &bodies[contact.pair.second];
            let offset_first = first.rotation.rotate_vec3(point.local_first);
            let offset_second = second.rotation.rotate_vec3(point.local_second);
            let separation = (second.position + offset_second - first.position - offset_first)
                .dot(normal)
                + point.separation;
            let overlap = -(separation + LINEAR_SLOP);
            if overlap <= 0.0 {
                continue;
            }
            let mass = effective_mass(first, second, offset_first, offset_second, normal);
            if mass <= 0.0 {
                continue;
            }
            let mut impulse = (overlap * CORRECTION_RATE).min(budget) * mass;
            let reach = impulse * (first.inverse_mass + second.inverse_mass);
            if reach > budget {
                impulse *= budget / reach;
            }
            let (first, second) = pair_mut(bodies, contact.pair.first, contact.pair.second);
            first.apply_position_impulse(offset_first, normal * -impulse);
            second.apply_position_impulse(offset_second, normal * impulse);
        }
    }
}

pub(crate) fn aligned(tangent: [Vec3; 2], normal: Vec3) -> [Vec3; 2] {
    let first = (tangent[0] - normal * tangent[0].dot(normal)).normalize();
    [first, normal.cross(first)]
}

pub(crate) fn effective_mass(
    first: &Body,
    second: &Body,
    offset_first: Vec3,
    offset_second: Vec3,
    axis: Vec3,
) -> f32 {
    let mass = tangent::coupling(first, second, offset_first, offset_second, axis, axis);
    if mass > 0.0 { 1.0 / mass } else { 0.0 }
}

pub(crate) fn tangent_basis(normal: Vec3) -> [Vec3; 2] {
    let reference = if normal.x.abs() < 0.577 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let first = normal.cross(reference).normalize();
    [first, normal.cross(first)]
}

fn resting(bodies: &[Body], contact: &Contact) -> bool {
    !bodies[contact.pair.first].active() && !bodies[contact.pair.second].active()
}

pub(crate) fn pair_mut<T>(items: &mut [T], first: usize, second: usize) -> (&mut T, &mut T) {
    assert_ne!(first, second, "a contact joins two bodies");
    if first < second {
        let (low, high) = items.split_at_mut(second);
        (&mut low[first], &mut high[0])
    } else {
        let (low, high) = items.split_at_mut(first);
        (&mut high[0], &mut low[second])
    }
}

impl State for Contact {
    fn feed_state(&self, state: &mut StateHasher) {
        self.pair.feed_state(state);
        state.feed_u32(self.part);
        state.feed_vec3(self.normal);
        state.feed_f32(self.friction);
        state.feed_f32(self.rolling);
        state.feed_f32(self.roll_radius);
        state.feed_f32(self.restitution);
        state.feed_u64(self.points.len() as u64);
        for point in &self.points {
            point.feed_state(state);
        }
        self.poses.feed_state(state);
        state.feed_vec3(self.roll_impulse);
        self.bounce.feed_state(state);
    }
}

impl State for Bounce {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.local_first);
        state.feed_vec3(self.local_second);
        state.feed_f32(self.target);
    }
}

impl State for ContactPoint {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.feature);
        state.feed_vec3(self.local_first);
        state.feed_vec3(self.local_second);
        state.feed_f32(self.separation);
        self.tangent.feed_state(state);
        state.feed_f32(self.normal_mass);
        state.feed_f32(self.normal_impulse);
    }
}

#[cfg(test)]
pub(crate) mod state_tests {
    use super::*;
    use crate::state::digest_state;

    fn sample_point() -> ContactPoint {
        ContactPoint {
            feature: 1,
            local_first: Vec3::ZERO,
            local_second: Vec3::ZERO,
            separation: 0.1,
            tangent: Tangent::revived([Vec3::X, Vec3::Z], Vec2::ZERO),
            normal_mass: 1.0,
            normal_impulse: 2.0,
        }
    }

    pub(crate) fn sample_contact() -> Contact {
        let mut points = ArrayVec::new();
        points.push(sample_point());
        Contact {
            pair: Pair::new(0, 1, 0, 0),
            part: 0,
            normal: Vec3::Y,
            friction: 0.5,
            rolling: 0.1,
            roll_radius: 0.2,
            restitution: 0.3,
            points,
            poses: Poses::new(
                (Vec3::ZERO, dome_math::Quat::IDENTITY),
                (Vec3::new(0.0, 1.0, 0.0), dome_math::Quat::IDENTITY),
            ),
            roll_impulse: Vec3::ZERO,
            bounce: Some(Bounce {
                local_first: Vec3::ZERO,
                local_second: Vec3::ZERO,
                target: 0.0,
            }),
        }
    }

    #[test]
    fn every_contact_field_reaches_the_digest() {
        let before = digest_state(&sample_contact());
        let mut held = sample_contact();
        held.pair = Pair::new(1, 2, 0, 0);
        assert_ne!(before, digest_state(&held), "pair");
        let mut held = sample_contact();
        held.part = 1;
        assert_ne!(before, digest_state(&held), "part");
        let mut held = sample_contact();
        held.normal = Vec3::X;
        assert_ne!(before, digest_state(&held), "normal");
        let mut held = sample_contact();
        held.friction = 0.7;
        assert_ne!(before, digest_state(&held), "friction");
        let mut held = sample_contact();
        held.rolling = 0.3;
        assert_ne!(before, digest_state(&held), "rolling");
        let mut held = sample_contact();
        held.roll_radius = 0.4;
        assert_ne!(before, digest_state(&held), "roll_radius");
        let mut held = sample_contact();
        held.restitution = 0.5;
        assert_ne!(before, digest_state(&held), "restitution");
        let mut held = sample_contact();
        held.points.push(sample_point());
        assert_ne!(before, digest_state(&held), "points");
        let mut held = sample_contact();
        held.poses = Poses::new(
            (Vec3::X, dome_math::Quat::IDENTITY),
            (Vec3::new(0.0, 1.0, 0.0), dome_math::Quat::IDENTITY),
        );
        assert_ne!(before, digest_state(&held), "poses");
        let mut held = sample_contact();
        held.roll_impulse = Vec3::X;
        assert_ne!(before, digest_state(&held), "roll_impulse");
        let mut held = sample_contact();
        held.bounce = None;
        assert_ne!(before, digest_state(&held), "bounce");
    }

    #[test]
    fn contact_point_and_bounce_fields_reach_the_digest() {
        let before = digest_state(&sample_point());
        let mut held = sample_point();
        held.feature = 2;
        assert_ne!(before, digest_state(&held), "feature");
        let mut held = sample_point();
        held.local_first = Vec3::X;
        assert_ne!(before, digest_state(&held), "local_first");
        let mut held = sample_point();
        held.local_second = Vec3::X;
        assert_ne!(before, digest_state(&held), "local_second");
        let mut held = sample_point();
        held.separation = 0.2;
        assert_ne!(before, digest_state(&held), "separation");
        let mut held = sample_point();
        held.tangent.set_impulse(Vec2::new(1.0, 0.0));
        assert_ne!(before, digest_state(&held), "tangent");
        let mut held = sample_point();
        held.normal_mass = 2.0;
        assert_ne!(before, digest_state(&held), "normal_mass");
        let mut held = sample_point();
        held.normal_impulse = 3.0;
        assert_ne!(before, digest_state(&held), "normal_impulse");

        let bounce = Bounce {
            local_first: Vec3::ZERO,
            local_second: Vec3::ZERO,
            target: 0.0,
        };
        let before = digest_state(&bounce);
        assert_ne!(
            before,
            digest_state(&Bounce {
                local_first: Vec3::X,
                ..bounce
            }),
            "local_first"
        );
        assert_ne!(
            before,
            digest_state(&Bounce {
                local_second: Vec3::X,
                ..bounce
            }),
            "local_second"
        );
        assert_ne!(
            before,
            digest_state(&Bounce {
                target: 1.0,
                ..bounce
            }),
            "target"
        );
    }
}

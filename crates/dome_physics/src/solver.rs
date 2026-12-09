use crate::body::Body;
use crate::contact::{MANIFOLD_POINTS, Manifold};
use crate::contacts::Contacts;
use arrayvec::ArrayVec;
use dome_math::{Quat, Vec3};

pub(crate) const SUBSTEPS: usize = 8;
pub(crate) const SOLVE_ITERATIONS: usize = 4;
pub(crate) const LINEAR_SLOP: f32 = 0.005;
pub(crate) const MAX_CORRECTION: f32 = 0.2;
const CORRECTION_RATE: f32 = 0.2;
const RESTITUTION_VELOCITY: f32 = 1.0;
const CACHE_ALIGNMENT: f32 = 0.98;

pub(crate) struct Contact {
    pub first: usize,
    pub second: usize,
    pub first_part: usize,
    pub second_part: usize,
    pub part: u32,
    pub normal: Vec3,
    pub friction: f32,
    pub rolling: f32,
    pub roll_radius: f32,
    pub restitution: f32,
    pub points: ArrayVec<ContactPoint, MANIFOLD_POINTS>,
    pub pose_first: (Vec3, Quat),
    pub pose_second: (Vec3, Quat),
    bounce: Option<Bounce>,
}

#[derive(Clone, Copy)]
struct Bounce {
    offset_first: Vec3,
    offset_second: Vec3,
    mass: f32,
    target: f32,
}

pub(crate) struct ContactPoint {
    pub(crate) feature: u64,
    pub(crate) local_first: Vec3,
    pub(crate) local_second: Vec3,
    pub(crate) separation: f32,
    pub(crate) tangent: [Vec3; 2],
    pub(crate) normal_mass: f32,
    pub(crate) tangent_mass: [f32; 2],
    pub(crate) normal_impulse: f32,
    pub(crate) tangent_impulse: [f32; 2],
}

impl ContactPoint {
    pub(crate) fn feature(&self) -> u64 {
        self.feature
    }
}

impl Contact {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn revived(
        first: usize,
        second: usize,
        first_part: usize,
        second_part: usize,
        part: u32,
        normal: Vec3,
        friction: f32,
        rolling: f32,
        roll_radius: f32,
        restitution: f32,
        points: ArrayVec<ContactPoint, MANIFOLD_POINTS>,
        pose_first: (Vec3, Quat),
        pose_second: (Vec3, Quat),
    ) -> Self {
        Self {
            first,
            second,
            first_part,
            second_part,
            part,
            normal,
            friction,
            rolling,
            roll_radius,
            restitution,
            points,
            pose_first,
            pose_second,
            bounce: None,
        }
    }

    pub(crate) fn key(&self) -> (usize, usize, usize, usize) {
        (self.first, self.second, self.first_part, self.second_part)
    }

    pub(crate) fn transfer(&mut self, stale: &Contact) {
        let normal = self.normal;
        if stale.normal.dot(normal) < CACHE_ALIGNMENT {
            return;
        }
        for point in &mut self.points {
            for old in &stale.points {
                if old.feature == point.feature {
                    point.tangent = aligned(old.tangent, normal);
                    point.normal_impulse = old.normal_impulse;
                    point.tangent_impulse = old.tangent_impulse;
                    break;
                }
            }
        }
        if self.bounce.is_none() {
            self.bounce = stale.bounce;
        }
    }

    pub(crate) fn touching(&self) -> bool {
        self.points
            .iter()
            .any(|point| point.separation <= LINEAR_SLOP)
    }

    fn separation(&self, bodies: &[Body], point: &ContactPoint) -> f32 {
        let first = &bodies[self.first];
        let second = &bodies[self.second];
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn contact(
    first: usize,
    second: usize,
    first_part: usize,
    second_part: usize,
    manifold: Manifold,
    bodies: &[Body],
    first_pose: (Vec3, Quat),
    second_pose: (Vec3, Quat),
    held_contacts: &mut Contacts,
) -> Contact {
    let held_body = &bodies[first];
    let other = &bodies[second];
    let ordered = held_body.entity <= other.entity;
    let lead_rotation = if ordered {
        held_body.rotation
    } else {
        other.rotation
    };
    let mut contact = fresh(
        first,
        second,
        first_part,
        second_part,
        manifold,
        bodies,
        first_pose,
        second_pose,
    );
    let pair = crate::contacts::pair_key(
        held_body.entity,
        other.entity,
        held_body.parts[first_part].entity,
        other.parts[second_part].entity,
    );
    for point in &mut contact.points {
        let Some((normal, tangent, normal_impulse, tangent_impulse)) =
            held_contacts.take_impulse(pair, point.feature, lead_rotation, !ordered)
        else {
            continue;
        };
        if normal.dot(contact.normal) < CACHE_ALIGNMENT {
            continue;
        }
        point.tangent = tangent;
        point.normal_impulse = normal_impulse;
        point.tangent_impulse = tangent_impulse;
    }
    contact
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fresh(
    first: usize,
    second: usize,
    first_part: usize,
    second_part: usize,
    manifold: Manifold,
    bodies: &[Body],
    first_pose: (Vec3, Quat),
    second_pose: (Vec3, Quat),
) -> Contact {
    let held = &bodies[first];
    let other = &bodies[second];
    let held_collider = &held.parts[first_part].collider;
    let other_collider = &other.parts[second_part].collider;
    let friction = (held_collider.friction() * other_collider.friction()).sqrt();
    let (rolling, roll_radius) = rolling_pair(
        held_collider,
        other_collider,
        &held.parts[first_part].shape,
        &other.parts[second_part].shape,
    );
    let restitution = held_collider
        .restitution()
        .max(other_collider.restitution());
    let tangent = tangent_basis(manifold.normal);
    let part = manifold.part;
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
            let local_first = first_pose
                .1
                .inverse()
                .rotate_vec3(point.position - first_pose.0);
            let local_second = second_pose
                .1
                .inverse()
                .rotate_vec3(point.position - second_pose.0);
            ContactPoint {
                feature: point.feature,
                local_first,
                local_second,
                separation: point.separation,
                tangent,
                normal_mass: 0.0,
                tangent_mass: [0.0; 2],
                normal_impulse: 0.0,
                tangent_impulse: [0.0; 2],
            }
        })
        .collect();
    Contact {
        first,
        second,
        first_part,
        second_part,
        part,
        normal: manifold.normal,
        friction,
        rolling,
        roll_radius,
        restitution,
        points,
        pose_first: first_pose,
        pose_second: second_pose,
        bounce: None,
    }
}

pub(crate) fn rolling_pair(
    first: &crate::Collider,
    second: &crate::Collider,
    first_shape: &crate::Shape,
    second_shape: &crate::Shape,
) -> (f32, f32) {
    (
        (first.rolling_friction() * second.rolling_friction()).sqrt(),
        first_shape.radius().min(second_shape.radius()),
    )
}

impl Contact {
    pub(crate) fn prepare_masses(&mut self, bodies: &[Body]) {
        let normal = self.normal;
        let (first, second) = (&bodies[self.first], &bodies[self.second]);
        for point in &mut self.points {
            let offset_first = first.rotation.rotate_vec3(point.local_first);
            let offset_second = second.rotation.rotate_vec3(point.local_second);
            point.normal_mass = effective_mass(first, second, offset_first, offset_second, normal);
            for axis in 0..2 {
                point.tangent_mass[axis] = effective_mass(
                    first,
                    second,
                    offset_first,
                    offset_second,
                    point.tangent[axis],
                );
            }
        }
    }
}

pub(crate) fn prepare(bodies: &[Body], contacts: &mut [Contact]) {
    for contact in contacts.iter_mut() {
        contact.prepare_masses(bodies);
        let normal = contact.normal;
        let restitution = contact.restitution;
        let (first, second) = (&bodies[contact.first], &bodies[contact.second]);
        let mut centroid = (Vec3::ZERO, Vec3::ZERO);
        let mut approach = f32::INFINITY;
        for point in &contact.points {
            let offset_first = first.rotation.rotate_vec3(point.local_first);
            let offset_second = second.rotation.rotate_vec3(point.local_second);
            centroid.0 += offset_first;
            centroid.1 += offset_second;
            let velocity = (second.point_velocity(offset_second)
                - first.point_velocity(offset_first))
            .dot(normal);
            approach = approach.min(velocity);
        }
        let count = contact.points.len() as f32;
        centroid.0 /= count;
        centroid.1 /= count;
        contact.bounce = (approach < -RESTITUTION_VELOCITY).then(|| Bounce {
            offset_first: centroid.0,
            offset_second: centroid.1,
            mass: effective_mass(first, second, centroid.0, centroid.1, normal),
            target: -restitution * approach,
        });
    }
}

pub(crate) fn warm_start(bodies: &mut [Body], contacts: &mut [Contact]) {
    for contact in contacts.iter_mut() {
        if resting(bodies, contact) {
            continue;
        }
        let (first, second) = (contact.first, contact.second);
        let normal = contact.normal;
        for index in 0..contact.points.len() {
            let separation = {
                let contact_ref = &*contact;
                contact_ref.live_separation(bodies, &contact_ref.points[index])
            };
            let point = &mut contact.points[index];
            if separation > LINEAR_SLOP {
                point.normal_impulse = 0.0;
                point.tangent_impulse = [0.0; 2];
                continue;
            }
            let impulse = normal * point.normal_impulse
                + point.tangent[0] * point.tangent_impulse[0]
                + point.tangent[1] * point.tangent_impulse[1];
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
        let first = &bodies[contact.first];
        let second = &bodies[contact.second];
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
        let (first, second) = pair_mut(bodies, contact.first, contact.second);
        first.apply_impulse(offset_first, normal * -impulse);
        second.apply_impulse(offset_second, normal * impulse);
    }
}

pub(crate) fn solve(bodies: &mut [Body], contacts: &mut [Contact], delta: f32, forward: bool) {
    for contact in contacts.iter_mut() {
        if resting(bodies, contact) {
            continue;
        }
        let (first, second) = (contact.first, contact.second);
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
            for axis in 0..2 {
                let tangent = point.tangent[axis];
                let velocity = (other.point_velocity(offset_second)
                    - held.point_velocity(offset_first))
                .dot(tangent);
                let limit = friction * point.normal_impulse;
                let total = (point.tangent_impulse[axis] - velocity * point.tangent_mass[axis])
                    .clamp(-limit, limit);
                let applied = total - point.tangent_impulse[axis];
                point.tangent_impulse[axis] = total;
                held.apply_impulse(offset_first, tangent * -applied);
                other.apply_impulse(offset_second, tangent * applied);
            }
        }
        roll(bodies, contact);
    }
}

fn roll(bodies: &mut [Body], contact: &Contact) {
    let normal: f32 = contact
        .points
        .iter()
        .map(|point| point.normal_impulse)
        .sum();
    if normal <= 0.0 || contact.rolling <= 0.0 {
        return;
    }
    let limit = contact.rolling * normal * contact.roll_radius;
    let (first, second) = pair_mut(bodies, contact.first, contact.second);
    let relative = second.angular_velocity() - first.angular_velocity();
    for axis in tangent_basis(contact.normal)
        .into_iter()
        .chain([contact.normal])
    {
        let mass = angular_mass(first, second, axis);
        if mass <= 0.0 {
            continue;
        }
        let speed = relative.dot(axis);
        if speed == 0.0 {
            continue;
        }
        let impulse = (-speed * mass).clamp(-limit, limit);
        first.apply_angular_impulse(axis * -impulse);
        second.apply_angular_impulse(axis * impulse);
    }
}

fn angular_mass(first: &Body, second: &Body, axis: Vec3) -> f32 {
    let mut inverse = 0.0;
    if first.movable() {
        inverse += axis.dot(first.inverse_inertia.mul_vec3(axis));
    }
    if second.movable() {
        inverse += axis.dot(second.inverse_inertia.mul_vec3(axis));
    }
    if inverse > 0.0 { 1.0 / inverse } else { 0.0 }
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
        let (first, second) = pair_mut(bodies, contact.first, contact.second);
        let velocity = (second.point_velocity(bounce.offset_second)
            - first.point_velocity(bounce.offset_first))
        .dot(contact.normal);
        let impulse = ((bounce.target - velocity) * bounce.mass).max(0.0);
        if impulse <= 0.0 {
            continue;
        }
        first.apply_impulse(bounce.offset_first, contact.normal * -impulse);
        second.apply_impulse(bounce.offset_second, contact.normal * impulse);
    }
}

pub(crate) fn separate(bodies: &mut [Body], contacts: &[Contact], budget: f32) {
    for contact in contacts {
        if resting(bodies, contact) {
            continue;
        }
        let normal = contact.normal;
        for point in &contact.points {
            let first = &bodies[contact.first];
            let second = &bodies[contact.second];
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
            let (first, second) = pair_mut(bodies, contact.first, contact.second);
            first.apply_position_impulse(offset_first, normal * -impulse);
            second.apply_position_impulse(offset_second, normal * impulse);
        }
    }
}

pub(crate) fn errors(bodies: &[Body], contacts: &[Contact], error: &mut [f32]) {
    for held in error.iter_mut() {
        *held = 0.0;
    }
    for contact in contacts {
        for point in &contact.points {
            let separation = contact.separation(bodies, point);
            if separation < error[contact.first] {
                error[contact.first] = separation;
            }
            if separation < error[contact.second] {
                error[contact.second] = separation;
            }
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
    let mut mass = first.inverse_mass + second.inverse_mass;
    if first.movable() {
        mass += axis.dot(
            first
                .inverse_inertia
                .mul_vec3(offset_first.cross(axis))
                .cross(offset_first),
        );
    }
    if second.movable() {
        mass += axis.dot(
            second
                .inverse_inertia
                .mul_vec3(offset_second.cross(axis))
                .cross(offset_second),
        );
    }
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
    !bodies[contact.first].active() && !bodies[contact.second].active()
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

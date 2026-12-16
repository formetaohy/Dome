use crate::body::Body;
use crate::joint::{
    AXES, Axes, COORDINATES, Coordinate, Joint, JointCache, JointKind, Limit, Motor, axes,
};
use crate::solver::{MAX_CORRECTION, effective_mass, pair_mut};
use dome_ecs::{State, StateHasher};
use dome_math::{Mat3, Quat, Vec3};
use std::f32::consts::{PI, TAU};

const LINEAR_SLOP: f32 = 1e-4;
const ANGULAR_SLOP: f32 = 1e-4;
const REGULARIZATION: f32 = 1e-6;
const PIVOT_RATIO: f32 = 1e-6;

pub(crate) struct JointConstraint {
    first: usize,
    second: usize,
    kind: JointKind,
    anchor: Vec3,
    other_anchor: Vec3,
    axis: Vec3,
    other_axis: Vec3,
    reference: Quat,
    linear: Block,
    angular: Block,
    drives: [Option<Drive>; COORDINATES],
    cache: JointCache,
}

#[derive(Clone, Copy)]
struct Drive {
    coordinate: Coordinate,
    limit: Option<Limit>,
    motor: Option<Motor>,
}

struct Block {
    axes: Axes,
    angular: bool,
    offset_first: Vec3,
    offset_second: Vec3,
    mass: [[f32; AXES]; AXES],
}

#[derive(Clone, Copy)]
struct Push {
    axis: Vec3,
    angular: bool,
    offset_first: Vec3,
    offset_second: Vec3,
}

#[derive(Clone, Copy)]
struct Row {
    target: f32,
    lower: f32,
    upper: f32,
}

#[derive(Clone, Copy)]
struct Pose {
    push: Push,
    mass: f32,
    value: f32,
}

impl Push {
    fn angular(axis: Vec3) -> Self {
        Self {
            axis,
            angular: true,
            offset_first: Vec3::ZERO,
            offset_second: Vec3::ZERO,
        }
    }

    fn linear(axis: Vec3, offset_first: Vec3, offset_second: Vec3) -> Self {
        Self {
            axis,
            angular: false,
            offset_first,
            offset_second,
        }
    }

    fn flipped(self) -> Self {
        Self {
            axis: -self.axis,
            ..self
        }
    }
}

impl Block {
    fn new(
        axes: Axes,
        angular: bool,
        offset_first: Vec3,
        offset_second: Vec3,
        first: &Body,
        second: &Body,
    ) -> Self {
        let base = if angular {
            add(first.inverse_inertia, second.inverse_inertia)
        } else {
            let mut base =
                Mat3::from_diagonal(Vec3::splat(first.inverse_mass + second.inverse_mass));
            for (body, offset) in [(first, offset_first), (second, offset_second)] {
                let skew = skew(offset);
                base = add(base, skew * body.inverse_inertia * skew.transpose());
            }
            base
        };
        let mut mass = [[0.0; AXES]; AXES];
        let mut scale = 0.0f32;
        for (row, axis) in axes.iter().enumerate() {
            let held = base.mul_vec3(*axis);
            for (column, other_axis) in axes.iter().enumerate() {
                mass[row][column] = other_axis.dot(held);
                scale = scale.max(mass[row][column].abs());
            }
        }
        let soft = REGULARIZATION * scale;
        for (index, _) in axes.iter().enumerate() {
            mass[index][index] += soft;
        }
        Self {
            axes,
            angular,
            offset_first,
            offset_second,
            mass,
        }
    }

    fn push(&self, index: usize) -> Push {
        Push {
            axis: self.axes[index],
            angular: self.angular,
            offset_first: self.offset_first,
            offset_second: self.offset_second,
        }
    }

    fn apply(&self, first: &mut Body, second: &mut Body, index: usize, impulse: f32) {
        apply(first, second, self.push(index), impulse);
    }
}

impl JointConstraint {
    pub(crate) fn cache(&self) -> JointCache {
        self.cache
    }

    fn pose(&self, coordinate: Coordinate, first: &Body, second: &Body) -> Pose {
        match coordinate {
            Coordinate::Twist => {
                let axis = first.rotation.rotate_vec3(self.axis);
                let measured = twist(self.relative(first, second), self.axis);
                Pose {
                    push: Push::angular(axis),
                    mass: angular_mass(first, second, axis),
                    value: continued(
                        coordinate,
                        self.cache.drives[coordinate.slot()].value,
                        measured,
                    ),
                }
            }
            Coordinate::Swing => {
                let (direction, value) = swing(self.relative(first, second), self.axis);
                let axis = first.rotation.rotate_vec3(direction);
                Pose {
                    push: Push::angular(axis),
                    mass: angular_mass(first, second, axis),
                    value,
                }
            }
            Coordinate::Slide => {
                let axis = first.rotation.rotate_vec3(self.axis);
                let offset_first = first.anchor_offset(self.anchor);
                let offset_second = second.anchor_offset(self.other_anchor);
                let span = second.position + offset_second - first.position - offset_first;
                Pose {
                    push: Push::linear(axis, offset_first, offset_second),
                    mass: effective_mass(first, second, offset_first, offset_second, axis),
                    value: span.dot(axis),
                }
            }
            Coordinate::Span => {
                let offset_first = first.anchor_offset(self.anchor);
                let offset_second = second.anchor_offset(self.other_anchor);
                let span = second.position + offset_second - first.position - offset_first;
                let reach = span.length();
                let axis = if reach > 1e-6 {
                    span / reach
                } else {
                    first.rotation.rotate_vec3(self.axis)
                };
                Pose {
                    push: Push::linear(axis, offset_first, offset_second),
                    mass: effective_mass(first, second, offset_first, offset_second, axis),
                    value: reach,
                }
            }
        }
    }

    fn relative(&self, first: &Body, second: &Body) -> Quat {
        first.rotation.inverse() * second.rotation * self.reference.inverse()
    }
}

pub(crate) fn prepare(
    first: usize,
    second: usize,
    joint: Joint,
    bodies: &[Body],
) -> JointConstraint {
    let held = &bodies[first];
    let other = &bodies[second];
    let offset_first = held.anchor_offset(joint.anchor());
    let offset_second = other.anchor_offset(joint.other_anchor());
    let axis_first = held.rotation.rotate_vec3(joint.axis());
    let basis = perpendicular_basis(joint.axis()).map(|axis| held.rotation.rotate_vec3(axis));
    let (linear_axes, angular_axes) = match joint.kind() {
        JointKind::Fixed => (
            axes([Vec3::X, Vec3::Y, Vec3::Z]),
            axes([Vec3::X, Vec3::Y, Vec3::Z]),
        ),
        JointKind::Spherical => (axes([Vec3::X, Vec3::Y, Vec3::Z]), axes([])),
        JointKind::Hinge => (axes([Vec3::X, Vec3::Y, Vec3::Z]), axes(basis)),
        JointKind::Prismatic => (axes(basis), axes([basis[0], basis[1], axis_first])),
        JointKind::Distance => (axes([]), axes([])),
    };
    let mut drives = [None; COORDINATES];
    for coordinate in joint.kind().coordinates() {
        let limit = match (joint.limit(*coordinate), coordinate) {
            (Some(limit), _) => Some(limit),
            (None, Coordinate::Span) => Some(Limit::new(joint.rest_length(), joint.rest_length())),
            (None, _) => None,
        };
        let motor = joint.motor(*coordinate);
        if limit.is_some() || motor.is_some() {
            drives[coordinate.slot()] = Some(Drive {
                coordinate: *coordinate,
                limit,
                motor,
            });
        }
    }
    let mut constraint = JointConstraint {
        first,
        second,
        kind: joint.kind(),
        anchor: joint.anchor(),
        other_anchor: joint.other_anchor(),
        axis: joint.axis(),
        other_axis: joint.other_axis(),
        reference: joint.reference(),
        linear: Block::new(linear_axes, false, offset_first, offset_second, held, other),
        angular: Block::new(angular_axes, true, Vec3::ZERO, Vec3::ZERO, held, other),
        drives,
        cache: joint.cache(),
    };
    for coordinate in constraint.kind.coordinates() {
        let value = constraint.pose(*coordinate, held, other).value;
        constraint.cache.drives[coordinate.slot()].value = value;
    }
    constraint
}

pub(crate) fn warm_start(bodies: &mut [Body], constraints: &[JointConstraint]) {
    for constraint in constraints {
        let (first, second) = pair_mut(bodies, constraint.first, constraint.second);
        for block in [&constraint.linear, &constraint.angular] {
            let held = if block.angular {
                constraint.cache.angular
            } else {
                constraint.cache.linear
            };
            for (index, _) in block.axes.iter().enumerate() {
                if held[index] != 0.0 {
                    block.apply(first, second, index, held[index]);
                }
            }
        }
        for slot in 0..COORDINATES {
            let Some(drive) = constraint.drives[slot] else {
                continue;
            };
            let cache = constraint.cache.drives[slot];
            let pose = constraint.pose(drive.coordinate, first, second);
            if drive.limit.is_some() {
                if cache.limit[0] != 0.0 {
                    apply(first, second, pose.push.flipped(), cache.limit[0]);
                }
                if cache.limit[1] != 0.0 {
                    apply(first, second, pose.push, cache.limit[1]);
                }
            }
            if drive.motor.is_some() && cache.motor != 0.0 {
                apply(first, second, pose.push, cache.motor);
            }
        }
    }
}

pub(crate) fn solve_velocity(bodies: &mut [Body], constraints: &mut [JointConstraint], delta: f32) {
    for constraint in constraints {
        let (first, second) = pair_mut(bodies, constraint.first, constraint.second);
        for slot in 0..COORDINATES {
            let Some(drive) = constraint.drives[slot] else {
                continue;
            };
            let pose = constraint.pose(drive.coordinate, first, second);
            let cache = &mut constraint.cache.drives[slot];
            if let Some(limit) = drive.limit {
                let lower = Row {
                    target: ((pose.value - limit.lower()) / delta).max(-MAX_CORRECTION / delta),
                    lower: f32::NEG_INFINITY,
                    upper: 0.0,
                };
                solve_row(
                    first,
                    second,
                    pose.push.flipped(),
                    pose.mass,
                    lower,
                    &mut cache.limit[0],
                );
                let upper = Row {
                    target: ((limit.upper() - pose.value) / delta).max(-MAX_CORRECTION / delta),
                    lower: f32::NEG_INFINITY,
                    upper: 0.0,
                };
                solve_row(
                    first,
                    second,
                    pose.push,
                    pose.mass,
                    upper,
                    &mut cache.limit[1],
                );
            }
            if let Some(motor) = drive.motor {
                let bound = motor.force() * delta;
                let row = Row {
                    target: motor.speed(),
                    lower: -bound,
                    upper: bound,
                };
                solve_row(first, second, pose.push, pose.mass, row, &mut cache.motor);
            }
        }
        solve_block(
            first,
            second,
            &constraint.linear,
            &mut constraint.cache.linear,
        );
        solve_block(
            first,
            second,
            &constraint.angular,
            &mut constraint.cache.angular,
        );
    }
}

pub(crate) fn settle(bodies: &mut [Body], constraints: &mut [JointConstraint], budget: f32) {
    for constraint in constraints {
        let (first, second) = pair_mut(bodies, constraint.first, constraint.second);
        for block in [&constraint.linear, &constraint.angular] {
            for (index, axis) in block.axes.iter().enumerate() {
                let mass = reciprocal(block.mass[index][index]);
                if block.angular {
                    let error = angular_error(constraint, first, second, index, *axis);
                    correct(first, second, block.push(index), error, mass, budget);
                } else {
                    let offset_first = first.anchor_offset(constraint.anchor);
                    let offset_second = second.anchor_offset(constraint.other_anchor);
                    let span = second.position + offset_second - first.position - offset_first;
                    let push = Push::linear(*axis, offset_first, offset_second);
                    correct(first, second, push, span.dot(*axis), mass, budget);
                }
            }
        }
        for slot in 0..COORDINATES {
            let Some(drive) = constraint.drives[slot] else {
                continue;
            };
            let Some(limit) = drive.limit else {
                continue;
            };
            let pose = constraint.pose(drive.coordinate, first, second);
            let error = if pose.value > limit.upper() {
                pose.value - limit.upper()
            } else if pose.value < limit.lower() {
                pose.value - limit.lower()
            } else {
                continue;
            };
            correct(first, second, pose.push, error, pose.mass, budget);
        }
        for coordinate in constraint.kind.coordinates() {
            let value = constraint.pose(*coordinate, first, second).value;
            constraint.cache.drives[coordinate.slot()].value = value;
        }
    }
}

fn solve_row(
    first: &mut Body,
    second: &mut Body,
    push: Push,
    mass: f32,
    row: Row,
    impulse: &mut f32,
) {
    let velocity = if push.angular {
        (second.angular_velocity() - first.angular_velocity()).dot(push.axis)
    } else {
        (second.point_velocity(push.offset_second) - first.point_velocity(push.offset_first))
            .dot(push.axis)
    };
    let total = (*impulse + (row.target - velocity) * mass).clamp(row.lower, row.upper);
    let applied = total - *impulse;
    *impulse = total;
    apply(first, second, push, applied);
}

fn solve_block(first: &mut Body, second: &mut Body, block: &Block, impulses: &mut [f32; AXES]) {
    let count = block.axes.len();
    if count == 0 {
        return;
    }
    let relative = if block.angular {
        second.angular_velocity() - first.angular_velocity()
    } else {
        second.point_velocity(block.offset_second) - first.point_velocity(block.offset_first)
    };
    let mut rhs = [0.0; AXES];
    for (index, axis) in block.axes.iter().enumerate() {
        rhs[index] = -axis.dot(relative);
    }
    let Some(delta) = solve_mass(&block.mass, count, rhs) else {
        return;
    };
    for index in 0..count {
        let total = impulses[index] + delta[index];
        let applied = total - impulses[index];
        impulses[index] = total;
        block.apply(first, second, index, applied);
    }
}

fn solve_mass(mass: &[[f32; AXES]; AXES], count: usize, rhs: [f32; AXES]) -> Option<[f32; AXES]> {
    let mut scale = 0.0f32;
    for held in mass.iter().take(count) {
        for value in held.iter().take(count) {
            scale = scale.max(value.abs());
        }
    }
    if scale <= 0.0 || !scale.is_finite() {
        return None;
    }
    let threshold = PIVOT_RATIO * scale;
    let mut matrix = *mass;
    let mut solution = rhs;
    for column in 0..count {
        let mut pivot = column;
        for row in column + 1..count {
            if matrix[row][column].abs() > matrix[pivot][column].abs() {
                pivot = row;
            }
        }
        let held = matrix[pivot][column];
        if !held.is_finite() || held.abs() <= threshold {
            return None;
        }
        matrix.swap(pivot, column);
        solution.swap(pivot, column);
        let row = matrix[column];
        let value = solution[column];
        for other in column + 1..count {
            let factor = matrix[other][column] / row[column];
            for (entry, held) in matrix[other][column..].iter_mut().enumerate() {
                *held -= factor * row[column + entry];
            }
            solution[other] -= factor * value;
        }
    }
    let mut result = [0.0; AXES];
    for column in (0..count).rev() {
        let row = matrix[column];
        for (entry, held) in row[column + 1..count].iter().enumerate() {
            result[column] -= held * result[column + 1 + entry];
        }
        result[column] += solution[column];
        result[column] /= row[column];
    }
    Some(result)
}

fn apply(first: &mut Body, second: &mut Body, push: Push, impulse: f32) {
    if push.angular {
        first.apply_angular_impulse(push.axis * -impulse);
        second.apply_angular_impulse(push.axis * impulse);
    } else {
        first.apply_impulse(push.offset_first, push.axis * -impulse);
        second.apply_impulse(push.offset_second, push.axis * impulse);
    }
}

fn correct(first: &mut Body, second: &mut Body, push: Push, error: f32, mass: f32, budget: f32) {
    let slop = if push.angular {
        ANGULAR_SLOP
    } else {
        LINEAR_SLOP
    };
    let magnitude = error.abs() - slop;
    if magnitude <= 0.0 {
        return;
    }
    let error = magnitude.min(budget).copysign(error);
    let impulse = -error * mass;
    if push.angular {
        first.apply_angular_position_impulse(push.axis * -impulse);
        second.apply_angular_position_impulse(push.axis * impulse);
    } else {
        first.apply_position_impulse(push.offset_first, push.axis * -impulse);
        second.apply_position_impulse(push.offset_second, push.axis * impulse);
    }
}

fn twist(relative: Quat, axis: Vec3) -> f32 {
    let projected = Vec3::new(relative.x, relative.y, relative.z).dot(axis);
    2.0 * projected.atan2(relative.w)
}

fn swing(relative: Quat, axis: Vec3) -> (Vec3, f32) {
    let projected = Vec3::new(relative.x, relative.y, relative.z).dot(axis);
    let held = Quat::new(
        axis.x * projected,
        axis.y * projected,
        axis.z * projected,
        relative.w,
    );
    let held = if held.length() > 1e-6 {
        held.normalize()
    } else {
        Quat::IDENTITY
    };
    let swing = relative * held.inverse();
    let swing = if swing.w < 0.0 {
        Quat::new(-swing.x, -swing.y, -swing.z, -swing.w)
    } else {
        swing
    };
    let angle = 2.0 * swing.w.clamp(-1.0, 1.0).acos();
    let sine = (1.0 - swing.w * swing.w).max(0.0).sqrt();
    let direction = if sine > 1e-6 {
        Vec3::new(swing.x, swing.y, swing.z) / sine
    } else {
        Vec3::ZERO
    };
    (direction, angle)
}

fn continued(coordinate: Coordinate, cached: f32, measured: f32) -> f32 {
    match coordinate {
        Coordinate::Twist => cached + wrap(measured - cached),
        Coordinate::Swing | Coordinate::Slide | Coordinate::Span => measured,
    }
}

fn wrap(angle: f32) -> f32 {
    let wrapped = angle - TAU * ((angle + PI) / TAU).floor();
    if wrapped > PI { wrapped - TAU } else { wrapped }
}

fn angular_mass(first: &Body, second: &Body, axis: Vec3) -> f32 {
    reciprocal(
        axis.dot(first.inverse_inertia.mul_vec3(axis))
            + axis.dot(second.inverse_inertia.mul_vec3(axis)),
    )
}

fn angular_error(
    constraint: &JointConstraint,
    first: &Body,
    second: &Body,
    index: usize,
    axis: Vec3,
) -> f32 {
    match constraint.kind {
        JointKind::Hinge | JointKind::Prismatic if index < 2 => {
            axis_error(first, second, constraint).dot(axis)
        }
        JointKind::Fixed | JointKind::Hinge | JointKind::Prismatic => {
            rotation_error(first.rotation, second.rotation, constraint.reference).dot(axis)
        }
        JointKind::Spherical | JointKind::Distance => 0.0,
    }
}

fn axis_error(first: &Body, second: &Body, constraint: &JointConstraint) -> Vec3 {
    let held = first.rotation.rotate_vec3(constraint.axis);
    let other = second.rotation.rotate_vec3(constraint.other_axis);
    held.cross(other)
}

fn rotation_error(first: Quat, second: Quat, reference: Quat) -> Vec3 {
    let relative = first.inverse() * second;
    let error = relative * reference.inverse();
    let (axis, angle) = logarithm(error);
    first.rotate_vec3(axis * angle)
}

fn logarithm(rotation: Quat) -> (Vec3, f32) {
    let rotation = if rotation.w < 0.0 {
        Quat::new(-rotation.x, -rotation.y, -rotation.z, -rotation.w)
    } else {
        rotation
    };
    let angle = 2.0 * rotation.w.clamp(-1.0, 1.0).acos();
    let scale = 1.0 - rotation.w * rotation.w;
    if scale <= 1e-12 {
        return (Vec3::ZERO, 0.0);
    }
    (
        Vec3::new(rotation.x, rotation.y, rotation.z) / scale.sqrt(),
        angle,
    )
}

fn skew(offset: Vec3) -> Mat3 {
    Mat3::from_cols(
        Vec3::new(0.0, offset.z, -offset.y),
        Vec3::new(-offset.z, 0.0, offset.x),
        Vec3::new(offset.y, -offset.x, 0.0),
    )
}

fn add(left: Mat3, right: Mat3) -> Mat3 {
    Mat3::from_cols(
        left.col(0) + right.col(0),
        left.col(1) + right.col(1),
        left.col(2) + right.col(2),
    )
}

fn reciprocal(value: f32) -> f32 {
    if value > 0.0 { 1.0 / value } else { 0.0 }
}

fn perpendicular_basis(axis: Vec3) -> [Vec3; 2] {
    let reference = if axis.x.abs() < 0.577 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let first = axis.cross(reference).normalize();
    [first, axis.cross(first)]
}

impl State for JointConstraint {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.first as u64);
        state.feed_u64(self.second as u64);
        self.kind.feed_state(state);
        state.feed_vec3(self.anchor);
        state.feed_vec3(self.other_anchor);
        state.feed_vec3(self.axis);
        state.feed_vec3(self.other_axis);
        state.feed_quat(self.reference);
        self.linear.feed_state(state);
        self.angular.feed_state(state);
        self.drives.feed_state(state);
        self.cache.feed_state(state);
    }
}

impl State for Drive {
    fn feed_state(&self, state: &mut StateHasher) {
        self.coordinate.feed_state(state);
        self.limit.feed_state(state);
        self.motor.feed_state(state);
    }
}

impl State for Block {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.axes.len() as u64);
        for axis in &self.axes {
            state.feed_vec3(*axis);
        }
        state.feed_bool(self.angular);
        state.feed_vec3(self.offset_first);
        state.feed_vec3(self.offset_second);
        self.mass.feed_state(state);
    }
}

#[cfg(test)]
pub(crate) mod state_tests {
    use super::*;
    use crate::state::digest_state;
    use arrayvec::ArrayVec;

    fn block() -> Block {
        Block {
            axes: ArrayVec::new(),
            angular: false,
            offset_first: Vec3::ZERO,
            offset_second: Vec3::ZERO,
            mass: [[0.0; AXES]; AXES],
        }
    }

    pub(crate) fn sample_constraint() -> JointConstraint {
        JointConstraint {
            first: 0,
            second: 1,
            kind: JointKind::Fixed,
            anchor: Vec3::ZERO,
            other_anchor: Vec3::ZERO,
            axis: Vec3::Y,
            other_axis: Vec3::Y,
            reference: Quat::IDENTITY,
            linear: block(),
            angular: block(),
            drives: [None; COORDINATES],
            cache: JointCache::default(),
        }
    }

    #[test]
    fn every_joint_constraint_field_reaches_the_digest() {
        let before = digest_state(&sample_constraint());
        let mut held = sample_constraint();
        held.first = 1;
        assert_ne!(before, digest_state(&held), "first");
        let mut held = sample_constraint();
        held.second = 2;
        assert_ne!(before, digest_state(&held), "second");
        let mut held = sample_constraint();
        held.kind = JointKind::Hinge;
        assert_ne!(before, digest_state(&held), "kind");
        let mut held = sample_constraint();
        held.anchor.x = 1.0;
        assert_ne!(before, digest_state(&held), "anchor");
        let mut held = sample_constraint();
        held.other_anchor.x = 1.0;
        assert_ne!(before, digest_state(&held), "other_anchor");
        let mut held = sample_constraint();
        held.axis = Vec3::X;
        assert_ne!(before, digest_state(&held), "axis");
        let mut held = sample_constraint();
        held.other_axis = Vec3::X;
        assert_ne!(before, digest_state(&held), "other_axis");
        let mut held = sample_constraint();
        held.reference = Quat::new(0.0, 0.0, 0.0, -1.0);
        assert_ne!(before, digest_state(&held), "reference");
        let mut held = sample_constraint();
        held.linear.angular = true;
        assert_ne!(before, digest_state(&held), "linear");
        let mut held = sample_constraint();
        held.angular.angular = true;
        assert_ne!(before, digest_state(&held), "angular");
        let mut held = sample_constraint();
        held.drives[0] = Some(Drive {
            coordinate: Coordinate::Twist,
            limit: None,
            motor: None,
        });
        assert_ne!(before, digest_state(&held), "drives");
        let mut held = sample_constraint();
        held.cache.linear[0] = 1.0;
        assert_ne!(before, digest_state(&held), "cache");
    }

    #[test]
    fn joint_constraint_block_fields_reach_the_digest() {
        let base = block();
        let before = digest_state(&base);
        let mut held = block();
        held.axes.push(Vec3::X);
        assert_ne!(before, digest_state(&held), "axes");
        let mut held = block();
        held.angular = true;
        assert_ne!(before, digest_state(&held), "angular");
        let mut held = block();
        held.offset_first.x = 1.0;
        assert_ne!(before, digest_state(&held), "offset_first");
        let mut held = block();
        held.offset_second.x = 1.0;
        assert_ne!(before, digest_state(&held), "offset_second");
        let mut held = block();
        held.mass[0][0] = 1.0;
        assert_ne!(before, digest_state(&held), "mass");
    }

    #[test]
    fn joint_constraint_drive_and_cache_fields_reach_the_digest() {
        let drive = Drive {
            coordinate: Coordinate::Twist,
            limit: None,
            motor: None,
        };
        let before = digest_state(&drive);
        let mut held = Drive {
            coordinate: Coordinate::Twist,
            limit: None,
            motor: None,
        };
        held.coordinate = Coordinate::Swing;
        assert_ne!(before, digest_state(&held), "coordinate");
        let mut held = Drive {
            coordinate: Coordinate::Twist,
            limit: Some(Limit::new(-1.0, 1.0)),
            motor: None,
        };
        assert_ne!(before, digest_state(&held), "limit");
        held = Drive {
            coordinate: Coordinate::Twist,
            limit: None,
            motor: Some(Motor::new(1.0, 1.0)),
        };
        assert_ne!(before, digest_state(&held), "motor");

        let cache = JointCache::default();
        let before = digest_state(&cache);
        let mut held = JointCache::default();
        held.linear[0] = 1.0;
        assert_ne!(before, digest_state(&held), "linear");
        let mut held = JointCache::default();
        held.angular[0] = 1.0;
        assert_ne!(before, digest_state(&held), "angular");
        let mut held = JointCache::default();
        held.drives[0].limit[0] = 1.0;
        assert_ne!(before, digest_state(&held), "drive limit");
        let mut held = JointCache::default();
        held.drives[0].motor = 1.0;
        assert_ne!(before, digest_state(&held), "drive motor");
        let mut held = JointCache::default();
        held.drives[0].value = 1.0;
        assert_ne!(before, digest_state(&held), "drive value");

        let limit = crate::Limit::new(-1.0, 1.0);
        let before = digest_state(&limit);
        assert_ne!(before, digest_state(&crate::Limit::new(-2.0, 1.0)));
        assert_ne!(before, digest_state(&crate::Limit::new(-1.0, 2.0)));
        let motor = crate::Motor::new(1.0, 1.0);
        let before = digest_state(&motor);
        assert_ne!(before, digest_state(&crate::Motor::new(2.0, 1.0)));
        assert_ne!(before, digest_state(&crate::Motor::new(1.0, 2.0)));
    }
}

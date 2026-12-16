use crate::island::{SLEEP_ANGULAR, SLEEP_LINEAR};
use crate::node::{NONE, Node};
use crate::part::{Part, Reach};
use crate::state::{feed_aabb, feed_mat3};
use crate::{Collider, Joint};
use dome_ecs::{EffectiveHidden, Entity, LocalTransform, Parent, WorldTransform, WorldView};
use dome_ecs::{State, StateHasher};
use dome_math::{Aabb, Mat3, Mat4, Quat, Transform, Vec3};

const DEFAULT_MASS: f32 = 1.0;
const CARRIED_TURN: f32 = std::f32::consts::FRAC_PI_2;
const CARRIED_SPEED: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    Static,
    Dynamic,
    Kinematic,
}

impl BodyKind {
    pub const ALL: [Self; 3] = [Self::Static, Self::Dynamic, Self::Kinematic];
    pub const NAMES: &'static [&'static str] = &Self::names();

    const fn names() -> [&'static str; 3] {
        let all = Self::ALL;
        let mut names = [""; 3];
        let mut index = 0;
        while index < 3 {
            names[index] = all[index].name();
            index += 1;
        }
        names
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Dynamic => "dynamic",
            Self::Kinematic => "kinematic",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidBody {
    pub(crate) kind: BodyKind,
    pub(crate) mass: f32,
    pub(crate) gravity_scale: f32,
    pub(crate) linear_damping: f32,
    pub(crate) angular_damping: f32,
    pub(crate) linear_velocity: Vec3,
    pub(crate) angular_velocity: Vec3,
    pub(crate) force: Vec3,
    pub(crate) torque: Vec3,
    pub(crate) can_sleep: bool,
    pub(crate) sleeping: bool,
    pub(crate) sleep_time: f32,
}

impl RigidBody {
    pub fn new(kind: BodyKind) -> Self {
        Self {
            kind,
            mass: DEFAULT_MASS,
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            force: Vec3::ZERO,
            torque: Vec3::ZERO,
            can_sleep: true,
            sleeping: false,
            sleep_time: 0.0,
        }
    }

    pub fn kind(&self) -> BodyKind {
        self.kind
    }

    pub fn set_kind(&mut self, kind: BodyKind) {
        self.kind = kind;
        if kind == BodyKind::Static {
            self.linear_velocity = Vec3::ZERO;
            self.angular_velocity = Vec3::ZERO;
        }
        self.wake();
    }

    pub fn mass(&self) -> f32 {
        self.mass
    }

    pub fn set_mass(&mut self, mass: f32) {
        assert!(
            mass.is_finite() && mass > 0.0,
            "a rigid body of mass {mass} carries no inertia",
        );
        self.mass = mass;
    }

    pub fn gravity_scale(&self) -> f32 {
        self.gravity_scale
    }

    pub fn set_gravity_scale(&mut self, scale: f32) {
        assert!(
            scale.is_finite(),
            "a rigid body of gravity scale {scale} falls nowhere",
        );
        self.gravity_scale = scale;
    }

    pub fn linear_damping(&self) -> f32 {
        self.linear_damping
    }

    pub fn set_linear_damping(&mut self, damping: f32) {
        assert!(
            damping.is_finite() && damping >= 0.0,
            "a rigid body of linear damping {damping} gains speed",
        );
        self.linear_damping = damping;
    }

    pub fn angular_damping(&self) -> f32 {
        self.angular_damping
    }

    pub fn set_angular_damping(&mut self, damping: f32) {
        assert!(
            damping.is_finite() && damping >= 0.0,
            "a rigid body of angular damping {damping} spins faster",
        );
        self.angular_damping = damping;
    }

    pub fn linear_velocity(&self) -> Vec3 {
        self.linear_velocity
    }

    pub fn set_linear_velocity(&mut self, velocity: Vec3) {
        assert!(
            velocity.x.is_finite() && velocity.y.is_finite() && velocity.z.is_finite(),
            "a rigid body of linear velocity {velocity:?} moves nowhere",
        );
        self.linear_velocity = velocity;
        self.wake();
    }

    pub fn angular_velocity(&self) -> Vec3 {
        self.angular_velocity
    }

    pub fn set_angular_velocity(&mut self, velocity: Vec3) {
        assert!(
            velocity.x.is_finite() && velocity.y.is_finite() && velocity.z.is_finite(),
            "a rigid body of angular velocity {velocity:?} spins nowhere",
        );
        self.angular_velocity = velocity;
        self.wake();
    }

    pub fn apply_force(&mut self, force: Vec3) {
        assert!(
            force.x.is_finite() && force.y.is_finite() && force.z.is_finite(),
            "a rigid body of force {force:?} pushes nowhere",
        );
        self.force += force;
        self.wake();
    }

    pub fn apply_torque(&mut self, torque: Vec3) {
        assert!(
            torque.x.is_finite() && torque.y.is_finite() && torque.z.is_finite(),
            "a rigid body of torque {torque:?} turns nowhere",
        );
        self.torque += torque;
        self.wake();
    }

    pub fn can_sleep(&self) -> bool {
        self.can_sleep
    }

    pub fn set_can_sleep(&mut self, can_sleep: bool) {
        self.can_sleep = can_sleep;
        if !can_sleep {
            self.wake();
        }
    }

    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    pub fn set_sleeping(&mut self, sleeping: bool) {
        self.sleeping = sleeping && self.can_sleep;
        self.sleep_time = 0.0;
        if self.sleeping {
            self.linear_velocity = Vec3::ZERO;
            self.angular_velocity = Vec3::ZERO;
            self.force = Vec3::ZERO;
            self.torque = Vec3::ZERO;
        }
    }

    pub(crate) fn sleep_time(&self) -> f32 {
        self.sleep_time
    }

    pub(crate) fn set_sleep_time(&mut self, sleep_time: f32) {
        self.sleep_time = sleep_time;
    }

    pub fn wake(&mut self) {
        self.sleeping = false;
        self.sleep_time = 0.0;
    }

    pub(crate) fn clear_accumulators(&mut self) {
        self.force = Vec3::ZERO;
        self.torque = Vec3::ZERO;
    }
}

impl Default for RigidBody {
    fn default() -> Self {
        Self::new(BodyKind::Dynamic)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Travel {
    pub linear: Vec3,
    pub angular: f32,
}

impl Travel {
    pub(crate) const STILL: Self = Self {
        linear: Vec3::ZERO,
        angular: 0.0,
    };
}

#[derive(Clone, Copy)]
pub(crate) struct Velocity {
    pub linear: Vec3,
    pub angular: Vec3,
}

impl Velocity {
    pub(crate) const STILL: Self = Self {
        linear: Vec3::ZERO,
        angular: Vec3::ZERO,
    };

    pub(crate) fn between(previous: (Vec3, Quat), current: (Vec3, Quat), delta: f32) -> Self {
        assert!(
            delta > 0.0 && delta.is_finite(),
            "a velocity spans the {delta} seconds a step holds",
        );
        let relative = current.1 * previous.1.inverse();
        let (axis, angle) = relative.to_axis_angle();
        Self {
            linear: (current.0 - previous.0) / delta,
            angular: axis * (angle / delta),
        }
    }

    pub(crate) fn moves(self) -> bool {
        self.linear.length_squared() > 1e-8 || self.angular.length_squared() > 1e-6
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nodes {
    Stable,
    Moved,
    Invalid,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refresh {
    Stable,
    Rebuilt,
    Carried,
    Rewritten,
}

impl Refresh {
    pub(crate) fn rebuilt(self) -> bool {
        matches!(self, Self::Rebuilt | Self::Rewritten)
    }

    pub(crate) fn rewritten(self) -> bool {
        matches!(self, Self::Rewritten)
    }
}

pub(crate) struct Body {
    pub entity: Entity,
    pub rigid: RigidBody,
    pub published: Option<RigidBody>,
    pub has_body: bool,
    pub nodes: Vec<Node>,
    pub parts: Vec<Part>,
    reaches: Vec<Reach>,
    reach_pose: Option<(Vec3, Quat)>,
    pub position: Vec3,
    pub rotation: Quat,
    pub center_offset: Vec3,
    pub transform: Transform,
    pub local: Transform,
    pub parent: Option<Entity>,
    pub frame: Option<Transform>,
    pub carried: Velocity,
    pub travel: Travel,
    pub swept: Option<Aabb>,
    pub origin: Vec3,
    pub origin_rotation: Quat,
    pub displacement: f32,
    pub turned: f32,
    pub inverse_mass: f32,
    pub inverse_inertia: Mat3,
    local_inverse_inertia: Mat3,
}

impl Body {
    pub(crate) fn assemble(world: &WorldView, entity: Entity) -> Option<Self> {
        let held = world.get::<RigidBody>(entity).copied();
        let parent = world.get::<Parent>(entity).map(Parent::entity);
        let frame = parent.map(|held| {
            assert!(
                !under_body(world, held),
                "the body of entity {} sits under another body",
                entity.index(),
            );
            frame_transform(world, held)
        });
        let local = local_transform(world, entity);
        let transform = match frame {
            Some(frame) => frame.compose(local),
            None => local,
        };
        let mut rigid = held.unwrap_or_else(|| RigidBody::new(BodyKind::Static));
        still(&mut rigid);
        let mut body = Self {
            entity,
            has_body: held.is_some(),
            rigid,
            published: held,
            nodes: Vec::new(),
            parts: Vec::new(),
            reaches: Vec::new(),
            reach_pose: None,
            position: transform.translation,
            rotation: transform.rotation.normalize(),
            center_offset: Vec3::ZERO,
            transform,
            local,
            parent,
            frame,
            carried: Velocity::STILL,
            travel: Travel::STILL,
            swept: None,
            origin: transform.translation,
            origin_rotation: transform.rotation.normalize(),
            displacement: 0.0,
            turned: 0.0,
            inverse_mass: 0.0,
            inverse_inertia: Mat3::from_diagonal(Vec3::ZERO),
            local_inverse_inertia: Mat3::from_diagonal(Vec3::ZERO),
        };
        body.rebuild(world);
        if body.inert() {
            return None;
        }
        Some(body)
    }

    pub(crate) fn rebuild(&mut self, world: &WorldView) {
        self.nodes.clear();
        self.parts.clear();
        let root_scale = self.transform.scale;
        let mut pruned = false;
        let mut stack = vec![(self.entity, NONE, 0usize)];
        while let Some((entity, parent, depth)) = stack.pop() {
            assert!(
                depth <= world.len(),
                "the body of entity {} closes its hierarchy into a cycle",
                self.entity.index(),
            );
            if entity != self.entity {
                assert!(
                    !world.contains::<RigidBody>(entity),
                    "the body of entity {} holds the body of entity {}",
                    self.entity.index(),
                    entity.index(),
                );
                assert!(
                    !world.contains::<Joint>(entity),
                    "the body of entity {} holds the joint of entity {}",
                    self.entity.index(),
                    entity.index(),
                );
            }
            if world.contains::<EffectiveHidden>(entity) {
                pruned = true;
                continue;
            }
            let local = if entity == self.entity {
                self.local
            } else {
                world
                    .get::<LocalTransform>(entity)
                    .unwrap_or_else(|| {
                        panic!(
                            "the node of entity {} holds no local transform",
                            entity.index(),
                        )
                    })
                    .0
            };
            let relative = match parent {
                NONE => Transform::IDENTITY,
                parent => uniform_transform(
                    self.nodes[parent as usize].relative.matrix() * local.matrix(),
                    entity,
                ),
            };
            let at = self.nodes.len() as u32;
            self.nodes.push(Node::new(entity, local, relative, parent));
            if let Some(collider) = world.get::<Collider>(entity) {
                let part = self.parts.len() as u32;
                self.parts
                    .push(Part::new(entity, collider.clone(), relative, root_scale));
                self.nodes[at as usize].part = part;
            }
            for child in world.children(entity) {
                stack.push((*child, at, depth + 1));
            }
        }
        self.derive(pruned);
        self.place();
        self.reach_pose = None;
    }

    fn derive(&mut self, pruned: bool) {
        let dynamic = self.rigid.kind == BodyKind::Dynamic;
        if dynamic && self.parts.is_empty() {
            assert!(
                pruned,
                "the dynamic body of entity {} holds no collider",
                self.entity.index()
            );
            self.center_offset = Vec3::ZERO;
            self.local_inverse_inertia = Mat3::from_diagonal(Vec3::ZERO);
            self.inverse_mass = 0.0;
            self.turn(self.rotation);
            return;
        }
        if dynamic {
            assert!(
                !self.parts.is_empty(),
                "the dynamic body of entity {} holds no collider",
                self.entity.index(),
            );
            let (center, inverse) = mass_properties(&self.parts, self.rigid.mass);
            self.center_offset = center;
            self.local_inverse_inertia = inverse;
            for part in &mut self.parts {
                part.offset -= center;
            }
        } else {
            self.center_offset = Vec3::ZERO;
            self.local_inverse_inertia = Mat3::from_diagonal(Vec3::ZERO);
        }
        self.inverse_mass = if dynamic { 1.0 / self.rigid.mass } else { 0.0 };
        self.turn(self.rotation);
    }

    fn place(&mut self) {
        let rotation = self.transform.rotation.normalize();
        self.position = self.transform.translation + rotation.rotate_vec3(self.center_offset);
        self.turn(rotation);
    }

    pub(crate) fn refresh(&mut self, world: &WorldView, delta: f32) -> Refresh {
        let rigid = world.get::<RigidBody>(self.entity).copied();
        let mut rebuilt = false;
        if rigid != self.published {
            self.has_body = rigid.is_some();
            let held = rigid.unwrap_or_else(|| RigidBody::new(BodyKind::Static));
            rebuilt = held.mass != self.rigid.mass || held.kind != self.rigid.kind;
            self.rigid = held;
            still(&mut self.rigid);
        }
        let parent = world.get::<Parent>(self.entity).map(Parent::entity);
        let reparented = parent != self.parent;
        if reparented {
            if let Some(held) = parent {
                assert!(
                    !under_body(world, held),
                    "the body of entity {} sits under another body",
                    self.entity.index(),
                );
            }
            self.parent = parent;
        }
        let frame = self.parent.map(|held| frame_transform(world, held));
        let local = local_transform(world, self.entity);
        let transform = match frame {
            Some(frame) => frame.compose(local),
            None => local,
        };
        let mut status = Refresh::Stable;
        if transform != self.transform || local != self.local {
            let authored = local != self.local;
            let dynamic = self.rigid.kind == BodyKind::Dynamic;
            let rewritten = authored && dynamic;
            let held = (self.position, self.rotation);
            rebuilt |= transform.scale != self.transform.scale;
            self.transform = transform;
            self.local = local;
            self.place();
            let discontinuous = !self.continuous(held, delta);
            self.carried = if rewritten || discontinuous {
                Velocity::STILL
            } else {
                Velocity::between(held, (self.position, self.rotation), delta)
            };
            if rewritten {
                self.rigid.linear_velocity = Vec3::ZERO;
                self.rigid.angular_velocity = Vec3::ZERO;
                rebuilt = true;
            }
            if discontinuous {
                rebuilt = true;
            }
            self.rigid.wake();
            status = if rewritten {
                Refresh::Rewritten
            } else {
                Refresh::Carried
            };
        } else {
            self.carried = Velocity::STILL;
        }
        self.frame = frame;
        match self.nodes_changed(world) {
            Nodes::Invalid => rebuilt = true,
            Nodes::Moved => rebuilt |= self.recompose(),
            Nodes::Stable => {}
        }
        let rotation = self.rotation.normalize();
        if rotation != self.rotation {
            self.turn(rotation);
        }
        for at in 0..self.nodes.len() {
            let entity = self.nodes[at].entity;
            let part = self.nodes[at].part;
            if world.contains::<EffectiveHidden>(entity) {
                rebuilt = true;
                continue;
            }
            match (part, world.get::<Collider>(entity)) {
                (NONE, None) => {}
                (NONE, Some(_)) | (_, None) => rebuilt = true,
                (part, Some(collider)) => {
                    if *collider != self.parts[part as usize].collider {
                        rebuilt = true;
                    }
                }
            }
        }
        if rebuilt && !status.rebuilt() {
            status = Refresh::Rebuilt;
        }
        status
    }

    fn continuous(&self, previous: (Vec3, Quat), delta: f32) -> bool {
        let moved = (self.position - previous.0).length();
        let turned = (self.rotation.normalize() * previous.1.normalize().inverse())
            .to_axis_angle()
            .1;
        moved <= delta * CARRIED_SPEED && turned <= CARRIED_TURN
    }

    fn nodes_changed(&mut self, world: &WorldView) -> Nodes {
        let mut changed = false;
        for at in 0..self.nodes.len() {
            let entity = self.nodes[at].entity;
            let parent = self.nodes[at].parent;
            if parent != NONE {
                if !world.is_alive(entity) {
                    return Nodes::Invalid;
                }
                let expected = self.nodes[parent as usize].entity;
                if world.get::<Parent>(entity).map(Parent::entity) != Some(expected) {
                    return Nodes::Invalid;
                }
            }
            let local = if parent == NONE {
                self.local
            } else {
                match world.get::<LocalTransform>(entity) {
                    Some(held) => held.0,
                    None => return Nodes::Invalid,
                }
            };
            if local != self.nodes[at].local {
                self.nodes[at].local = local;
                changed = true;
            }
        }
        if changed { Nodes::Moved } else { Nodes::Stable }
    }

    fn recompose(&mut self) -> bool {
        for at in 0..self.nodes.len() {
            let parent = self.nodes[at].parent;
            let local = self.nodes[at].local;
            self.nodes[at].relative = match parent {
                NONE => Transform::IDENTITY,
                parent => uniform_transform(
                    self.nodes[parent as usize].relative.matrix() * local.matrix(),
                    self.nodes[at].entity,
                ),
            };
        }
        let mut changed = false;
        for at in 0..self.nodes.len() {
            let part = self.nodes[at].part;
            if part != NONE && self.parts[part as usize].relative != self.nodes[at].relative {
                changed = true;
            }
        }
        changed
    }

    fn turn(&mut self, rotation: Quat) {
        self.rotation = rotation;
        let matrix = rotation.to_mat3();
        self.inverse_inertia = matrix * self.local_inverse_inertia * matrix.transpose();
    }

    pub(crate) fn inert(&self) -> bool {
        self.rigid.kind == BodyKind::Dynamic && self.parts.is_empty()
    }

    pub(crate) fn root_held(&self, world: &WorldView) -> bool {
        world.contains::<RigidBody>(self.entity)
            || world.contains::<Collider>(self.entity)
            || world.contains::<Joint>(self.entity)
    }

    pub(crate) fn refresh_reaches(&mut self) {
        let pose = (self.position, self.rotation);
        if self.reach_pose == Some(pose) {
            return;
        }
        let parts = &self.parts;
        self.reaches.clear();
        self.reaches
            .extend(parts.iter().map(|part| part.reach(pose.0, pose.1)));
        self.reach_pose = Some(pose);
    }

    pub(crate) fn reaches_current(&self) -> bool {
        self.reach_pose == Some((self.position, self.rotation))
    }

    pub(crate) fn rest(&mut self) {
        self.travel = Travel::STILL;
    }

    pub(crate) fn reaches(&self) -> &[Reach] {
        assert_eq!(
            self.reaches.len(),
            self.parts.len(),
            "the body of entity {} reaches the colliders it collected",
            self.entity.index(),
        );
        &self.reaches
    }

    pub(crate) fn aabb(&self) -> Option<Aabb> {
        self.reaches()
            .iter()
            .map(|reach| reach.aabb)
            .reduce(Aabb::union)
    }

    pub(crate) fn swept_aabb(&mut self, gravity: Vec3, delta: f32) -> Option<(Aabb, Travel)> {
        self.swept = None;
        self.refresh_reaches();
        let aabb = self.aabb()?;
        let reach = (aabb.max - self.position)
            .abs()
            .max((aabb.min - self.position).abs())
            .length();
        let velocity = self.velocity();
        let mut linear = velocity.linear;
        let mut angular = velocity.angular;
        if self.rigid.kind == BodyKind::Dynamic && !self.rigid.sleeping {
            let acceleration =
                gravity * self.rigid.gravity_scale + self.rigid.force * self.inverse_mass;
            linear += acceleration * delta;
            angular += self.inverse_inertia.mul_vec3(self.rigid.torque) * delta;
        }
        let travel = Travel {
            linear: linear * delta,
            angular: angular.length().max(velocity.angular.length()) * reach * delta,
        };
        self.travel = travel;
        let margin = travel.linear.abs() + Vec3::splat(travel.angular);
        let swept = Aabb::new(aabb.min - margin, aabb.max + margin);
        self.swept = Some(swept);
        Some((swept, travel))
    }

    pub(crate) fn anchor_offset(&self, anchor: Vec3) -> Vec3 {
        let scale = self.transform.scale;
        let scaled = Vec3::new(anchor.x * scale.x, anchor.y * scale.y, anchor.z * scale.z);
        self.rotation.rotate_vec3(scaled - self.center_offset)
    }

    pub(crate) fn velocity(&self) -> Velocity {
        Velocity {
            linear: self.rigid.linear_velocity + self.carried.linear,
            angular: self.rigid.angular_velocity + self.carried.angular,
        }
    }

    pub(crate) fn motion(&self, gravity: Vec3, delta: f32) -> crate::motion::Motion {
        let velocity = self.velocity();
        let mut linear = velocity.linear;
        let mut angular = velocity.angular;
        if self.rigid.kind == BodyKind::Dynamic && !self.rigid.sleeping {
            let acceleration =
                gravity * self.rigid.gravity_scale + self.rigid.force * self.inverse_mass;
            linear += acceleration * delta;
            angular += self.inverse_inertia.mul_vec3(self.rigid.torque) * delta;
        }
        crate::motion::Motion {
            position: self.position,
            rotation: self.rotation,
            linear,
            angular,
        }
    }

    pub(crate) fn active(&self) -> bool {
        match self.rigid.kind {
            BodyKind::Static => self.moved(),
            BodyKind::Dynamic => !self.rigid.sleeping,
            BodyKind::Kinematic => self.velocity().moves(),
        }
    }

    pub(crate) fn moved(&self) -> bool {
        self.carried.moves()
    }

    pub(crate) fn moving(&self) -> bool {
        self.active() || self.moved()
    }

    pub(crate) fn pushable(&self) -> bool {
        self.rigid.kind == BodyKind::Dynamic
    }

    pub(crate) fn movable(&self) -> bool {
        self.rigid.kind != BodyKind::Static
    }

    pub(crate) fn senses(&self) -> bool {
        self.parts.iter().any(|part| part.collider.is_sensor())
    }

    pub(crate) fn sleeping(&self) -> bool {
        self.rigid.sleeping
    }

    pub(crate) fn wake(&mut self) {
        self.rigid.wake();
    }

    pub(crate) fn point_velocity(&self, offset: Vec3) -> Vec3 {
        self.rigid.linear_velocity
            + self.rigid.angular_velocity.cross(offset)
            + self.carried.linear
            + self.carried.angular.cross(offset)
    }

    pub(crate) fn angular_velocity(&self) -> Vec3 {
        self.rigid.angular_velocity + self.carried.angular
    }

    pub(crate) fn apply_impulse(&mut self, offset: Vec3, impulse: Vec3) {
        if self.rigid.kind == BodyKind::Static {
            return;
        }
        self.rigid.linear_velocity += impulse * self.inverse_mass;
        self.rigid.angular_velocity += self.inverse_inertia.mul_vec3(offset.cross(impulse));
    }

    pub(crate) fn apply_angular_impulse(&mut self, impulse: Vec3) {
        if self.rigid.kind == BodyKind::Static {
            return;
        }
        self.rigid.angular_velocity += self.inverse_inertia.mul_vec3(impulse);
    }

    pub(crate) fn apply_position_impulse(&mut self, offset: Vec3, impulse: Vec3) {
        if self.rigid.kind == BodyKind::Static {
            return;
        }
        self.position += impulse * self.inverse_mass;
        let turned = integrate_rotation(
            self.rotation,
            self.inverse_inertia.mul_vec3(offset.cross(impulse)),
        );
        self.turn(turned);
    }

    pub(crate) fn apply_angular_position_impulse(&mut self, impulse: Vec3) {
        if self.rigid.kind == BodyKind::Static {
            return;
        }
        let turned = integrate_rotation(self.rotation, self.inverse_inertia.mul_vec3(impulse));
        self.turn(turned);
    }

    pub(crate) fn integrate_velocities(&mut self, gravity: Vec3, delta: f32) {
        if self.rigid.kind == BodyKind::Dynamic && !self.rigid.sleeping {
            let acceleration =
                gravity * self.rigid.gravity_scale + self.rigid.force * self.inverse_mass;
            self.rigid.linear_velocity += acceleration * delta;
            self.rigid.angular_velocity += self.inverse_inertia.mul_vec3(self.rigid.torque) * delta;
            self.rigid.linear_velocity *= reciprocal(1.0 + self.rigid.linear_damping * delta);
            self.rigid.angular_velocity *= reciprocal(1.0 + self.rigid.angular_damping * delta);
        }
    }

    pub(crate) fn settle_accumulators(&mut self) {
        self.rigid.clear_accumulators();
    }

    pub(crate) fn settle_carried(&mut self) {
        self.carried = Velocity::STILL;
    }

    pub(crate) fn begin_step(&mut self) {
        self.origin = self.position;
        self.origin_rotation = self.rotation;
    }

    pub(crate) fn settle_motion(&mut self) {
        self.displacement = (self.position - self.origin).length();
        self.turned = (self.rotation.normalize() * self.origin_rotation.normalize().inverse())
            .to_axis_angle()
            .1
            .abs();
    }

    pub(crate) fn integrate_position(&mut self, delta: f32) {
        if self.rigid.kind == BodyKind::Dynamic && self.rigid.sleeping {
            return;
        }
        self.position += self.rigid.linear_velocity * delta;
        let turned = integrate_rotation(self.rotation, self.rigid.angular_velocity * delta);
        self.turn(turned);
    }

    pub(crate) fn slow(&self, delta: f32) -> bool {
        let velocity = self.velocity();
        velocity.linear.length_squared() <= SLEEP_LINEAR * SLEEP_LINEAR
            && velocity.angular.length_squared() <= SLEEP_ANGULAR * SLEEP_ANGULAR
            && self.displacement <= SLEEP_LINEAR * delta
            && self.turned <= SLEEP_ANGULAR * delta
    }

    pub(crate) fn sleep(&mut self) {
        if !self.rigid.can_sleep || self.rigid.kind != BodyKind::Dynamic {
            return;
        }
        self.rigid.sleeping = true;
        self.rigid.linear_velocity = Vec3::ZERO;
        self.rigid.angular_velocity = Vec3::ZERO;
        self.rigid.sleep_time = 0.0;
    }

    pub(crate) fn sync(&mut self, world: &mut WorldView) {
        if self.has_body && self.published != Some(self.rigid) {
            world.insert(self.entity, self.rigid);
        }
        self.published = self.has_body.then_some(self.rigid);
        if !self.has_body || self.rigid.kind == BodyKind::Static {
            return;
        }
        let mut transform = self.transform;
        transform.translation = self.position - self.rotation.rotate_vec3(self.center_offset);
        transform.rotation = self.rotation;
        let local = match self.frame {
            Some(frame) => frame.decompose(transform),
            None => transform,
        };
        if world.get::<LocalTransform>(self.entity) != Some(&LocalTransform(local)) {
            world.insert(self.entity, LocalTransform(local));
        }
        self.transform = transform;
        self.local = local;
    }
}

fn uniform_transform(matrix: Mat4, entity: Entity) -> Transform {
    let scale = matrix
        .uniform_scale()
        .unwrap_or_else(|| panic!("the node of entity {} shrinks unevenly", entity.index(),));
    Transform::from_scale_rotation_translation(
        Vec3::splat(scale),
        matrix.rotation(),
        matrix.translation(),
    )
}

fn frame_transform(world: &WorldView, entity: Entity) -> Transform {
    let matrix = world
        .get::<WorldTransform>(entity)
        .map(|held| held.0)
        .unwrap_or_else(|| {
            panic!(
                "the node of entity {} holds no world transform",
                entity.index(),
            )
        });
    uniform_transform(matrix, entity)
}

fn local_transform(world: &WorldView, entity: Entity) -> Transform {
    match world.get::<LocalTransform>(entity) {
        Some(held) => held.0,
        None => {
            assert!(
                world.get::<Parent>(entity).is_none(),
                "the body of entity {} follows a parent but holds no local transform",
                entity.index(),
            );
            world
                .get::<WorldTransform>(entity)
                .map(|held| uniform_transform(held.0, entity))
                .unwrap_or_else(|| {
                    panic!(
                        "the body of entity {} holds no local transform",
                        entity.index()
                    )
                })
        }
    }
}

pub(crate) fn under_body(world: &WorldView, entity: Entity) -> bool {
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
            || world.contains::<Joint>(held)
            || world.contains::<Collider>(held)
        {
            return true;
        }
        ancestor = world.get::<Parent>(held).map(Parent::entity);
    }
    false
}

fn mass_properties(parts: &[Part], mass: f32) -> (Vec3, Mat3) {
    for part in parts {
        assert!(
            !matches!(part.shape, crate::shape::Shape::Mesh { .. }),
            "a dynamic body simulates a triangle mesh part, which carries no volume",
        );
    }
    let total = parts.iter().map(|part| part.shape.volume()).sum::<f32>();
    assert!(total > 0.0, "a dynamic body holds colliders of no volume",);
    let center = parts.iter().fold(Vec3::ZERO, |held, part| {
        held + part.offset * (part.shape.volume() / total)
    });
    let mut columns = [Vec3::ZERO; 3];
    for part in parts {
        let share = mass * (part.shape.volume() / total);
        let inertia = part.shape.inertia(share);
        let matrix = part.rotation.to_mat3();
        let tensor = matrix * Mat3::from_diagonal(inertia) * matrix.transpose();
        let span = part.offset - center;
        let parallel = (Mat3::from_diagonal(Vec3::splat(span.dot(span)))
            - Mat3::from_cols(span * span.x, span * span.y, span * span.z))
            * share;
        for (axis, column) in columns.iter_mut().enumerate() {
            *column += tensor.col(axis) + parallel.col(axis);
        }
    }
    let inverse = Mat3::from_cols(columns[0], columns[1], columns[2]).inverse();
    (center, inverse)
}

pub(crate) fn integrate_rotation(rotation: Quat, velocity: Vec3) -> Quat {
    let angle = velocity.length();
    if angle <= 1e-9 {
        return rotation;
    }
    (Quat::from_axis_angle(velocity / angle, angle) * rotation).normalize()
}

fn reciprocal(value: f32) -> f32 {
    if value > 0.0 { 1.0 / value } else { 0.0 }
}

fn still(rigid: &mut RigidBody) {
    if rigid.kind == BodyKind::Static {
        rigid.linear_velocity = Vec3::ZERO;
        rigid.angular_velocity = Vec3::ZERO;
    }
}

impl State for Travel {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.linear);
        state.feed_f32(self.angular);
    }
}

impl State for Velocity {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.linear);
        state.feed_vec3(self.angular);
    }
}

impl State for Body {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_entity(self.entity);
        self.rigid.feed_state(state);
        self.published.feed_state(state);
        state.feed_bool(self.has_body);
        self.nodes.feed_state(state);
        self.parts.feed_state(state);
        self.reaches.feed_state(state);
        self.reach_pose.feed_state(state);
        state.feed_vec3(self.position);
        state.feed_quat(self.rotation);
        state.feed_vec3(self.center_offset);
        self.transform.feed_state(state);
        self.local.feed_state(state);
        self.parent.feed_state(state);
        self.frame.feed_state(state);
        self.carried.feed_state(state);
        self.travel.feed_state(state);
        match self.swept {
            Some(swept) => {
                state.feed_bool(true);
                feed_aabb(swept, state);
            }
            None => state.feed_bool(false),
        }
        state.feed_vec3(self.origin);
        state.feed_quat(self.origin_rotation);
        state.feed_f32(self.displacement);
        state.feed_f32(self.turned);
        state.feed_f32(self.inverse_mass);
        feed_mat3(self.inverse_inertia, state);
        feed_mat3(self.local_inverse_inertia, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Collider;
    use crate::filter::CollisionFilter;
    use crate::node::{NONE, Node};
    use crate::part::{Part, Reach};
    use crate::shape::Shape;
    use crate::solid::Solid;
    use crate::state::digest_state;
    use dome_math::Transform;

    fn sample() -> Body {
        let mut world = dome_ecs::World::new();
        let entity = world.spawn();
        let _other = world.spawn();
        let collider = Collider::new(Shape::sphere(0.5));
        let shape = collider.shape();
        let node = Node::new(entity, Transform::IDENTITY, Transform::IDENTITY, NONE);
        let part = Part {
            entity,
            collider: collider.clone(),
            shape: shape.clone(),
            offset: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            relative: Transform::IDENTITY,
        };
        let reach = Reach {
            solid: Solid::new(Vec3::ZERO, Quat::IDENTITY, shape),
            aabb: Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5)),
            filter: CollisionFilter::DEFAULT,
            sensor: false,
        };
        Body {
            entity,
            rigid: RigidBody::new(BodyKind::Dynamic),
            published: Some(RigidBody::new(BodyKind::Dynamic)),
            has_body: true,
            nodes: vec![node],
            parts: vec![part],
            reaches: vec![reach],
            reach_pose: Some((Vec3::ZERO, Quat::IDENTITY)),
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            center_offset: Vec3::ZERO,
            transform: Transform::IDENTITY,
            local: Transform::IDENTITY,
            parent: None,
            frame: None,
            carried: Velocity::STILL,
            travel: Travel::STILL,
            swept: None,
            origin: Vec3::ZERO,
            origin_rotation: Quat::IDENTITY,
            displacement: 0.0,
            turned: 0.0,
            inverse_mass: 1.0,
            inverse_inertia: Mat3::from_diagonal(Vec3::ONE),
            local_inverse_inertia: Mat3::from_diagonal(Vec3::ONE),
        }
    }

    fn assert_field(name: &str, mutate: impl FnOnce(&mut Body)) {
        let base = sample();
        let before = digest_state(&base);
        let mut held = sample();
        mutate(&mut held);
        assert_ne!(before, digest_state(&held), "{name}");
    }

    fn second_entity() -> dome_ecs::Entity {
        let mut world = dome_ecs::World::new();
        let _first = world.spawn();
        world.spawn()
    }

    #[test]
    fn every_body_field_reaches_the_digest() {
        let second = second_entity();
        assert_field("entity", |body| body.entity = second);
        assert_field("rigid", |body| body.rigid.set_mass(2.0));
        assert_field("published", |body| body.published = None);
        assert_field("has_body", |body| body.has_body = false);
        assert_field("nodes", |body| {
            body.nodes.push(Node::new(
                second,
                Transform::from_translation(Vec3::X),
                Transform::IDENTITY,
                NONE,
            ));
        });
        assert_field("parts", |body| body.parts[0].offset = Vec3::X);
        assert_field("reaches", |body| body.reaches[0].sensor = true);
        assert_field("reach_pose", |body| body.reach_pose = None);
        assert_field("position", |body| body.position = Vec3::X);
        assert_field("rotation", |body| {
            body.rotation = Quat::from_axis_angle(Vec3::Y, 0.5)
        });
        assert_field("center_offset", |body| body.center_offset = Vec3::X);
        assert_field("transform", |body| {
            body.transform = Transform::from_translation(Vec3::X)
        });
        assert_field("local", |body| {
            body.local = Transform::from_translation(Vec3::X)
        });
        assert_field("parent", |body| body.parent = Some(second));
        assert_field("frame", |body| {
            body.frame = Some(Transform::from_translation(Vec3::X))
        });
        assert_field("carried", |body| {
            body.carried = Velocity {
                linear: Vec3::X,
                angular: Vec3::ZERO,
            }
        });
        assert_field("travel", |body| {
            body.travel = Travel {
                linear: Vec3::X,
                angular: 1.0,
            }
        });
        assert_field("swept", |body| {
            body.swept = Some(Aabb::new(Vec3::ZERO, Vec3::ONE))
        });
        assert_field("origin", |body| body.origin = Vec3::X);
        assert_field("origin_rotation", |body| {
            body.origin_rotation = Quat::from_axis_angle(Vec3::Y, 0.5)
        });
        assert_field("displacement", |body| body.displacement = 1.0);
        assert_field("turned", |body| body.turned = 1.0);
        assert_field("inverse_mass", |body| body.inverse_mass = 0.5);
        assert_field("inverse_inertia", |body| {
            body.inverse_inertia = Mat3::from_diagonal(Vec3::splat(2.0))
        });
        assert_field("local_inverse_inertia", |body| {
            body.local_inverse_inertia = Mat3::from_diagonal(Vec3::splat(2.0))
        });
    }
}

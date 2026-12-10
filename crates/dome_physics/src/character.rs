use crate::Collider;
use crate::CollisionFilter;
use crate::Gravity;
use crate::Shape;
use crate::cast::{Probe, SKIN, pose};
use crate::contact;
use crate::scratch::Scratch;
use crate::solid::Solid;
use dome_ecs::{Entity, LocalTransform, Parent, World, children};
use dome_math::{Quat, Transform, Vec3};

const SLIDES: usize = 4;
const DEPENETRATIONS: usize = 2;
const STILL: f32 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Character {
    radius: f32,
    half_height: f32,
    step_height: f32,
    max_slope: f32,
    snap_distance: f32,
    velocity: Vec3,
    vertical: f32,
    grounded: bool,
    ground_normal: Vec3,
}

impl Character {
    pub fn new(radius: f32, half_height: f32) -> Self {
        let mut held = Self {
            radius: 0.0,
            half_height: 0.0,
            step_height: 0.3,
            max_slope: 50f32.to_radians(),
            snap_distance: 0.3,
            velocity: Vec3::ZERO,
            vertical: 0.0,
            grounded: false,
            ground_normal: Vec3::ZERO,
        };
        held.set_radius(radius);
        held.set_half_height(half_height);
        held
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    pub fn set_radius(&mut self, radius: f32) {
        assert!(
            radius.is_finite() && radius > 0.0,
            "a character of radius {radius} encloses no volume",
        );
        self.radius = radius;
    }

    pub fn half_height(&self) -> f32 {
        self.half_height
    }

    pub fn set_half_height(&mut self, half_height: f32) {
        assert!(
            half_height.is_finite() && half_height >= 0.0,
            "a character of half height {half_height} folds into its caps",
        );
        self.half_height = half_height;
    }

    pub fn height(&self) -> f32 {
        2.0 * (self.radius + self.half_height)
    }

    pub fn step_height(&self) -> f32 {
        self.step_height
    }

    pub fn set_step_height(&mut self, step_height: f32) {
        assert!(
            step_height.is_finite() && step_height >= 0.0,
            "a character of step height {step_height} climbs no step",
        );
        self.step_height = step_height;
    }

    pub fn max_slope(&self) -> f32 {
        self.max_slope
    }

    pub fn set_max_slope(&mut self, max_slope: f32) {
        assert!(
            max_slope.is_finite() && (0.0..=std::f32::consts::FRAC_PI_2).contains(&max_slope),
            "a character of slope {max_slope} rad stands nowhere",
        );
        self.max_slope = max_slope;
    }

    pub fn snap_distance(&self) -> f32 {
        self.snap_distance
    }

    pub fn set_snap_distance(&mut self, snap_distance: f32) {
        assert!(
            snap_distance.is_finite() && snap_distance >= 0.0,
            "a character of snap distance {snap_distance} holds no ground",
        );
        self.snap_distance = snap_distance;
    }

    pub fn velocity(&self) -> Vec3 {
        self.velocity
    }

    pub fn set_velocity(&mut self, velocity: Vec3) {
        assert!(
            velocity.x.is_finite() && velocity.y.is_finite() && velocity.z.is_finite(),
            "a character of velocity {velocity:?} moves nowhere",
        );
        self.velocity = velocity;
    }

    pub fn is_grounded(&self) -> bool {
        self.grounded
    }

    pub fn ground_normal(&self) -> Vec3 {
        self.ground_normal
    }

    pub fn shape(&self) -> Shape {
        Shape::capsule(self.radius, self.half_height)
    }

    fn walkable(&self) -> f32 {
        self.max_slope.cos()
    }
}

impl Default for Character {
    fn default() -> Self {
        Self::new(0.3, 0.6)
    }
}

#[derive(Default)]
pub(crate) struct Walk {
    character: Vec<Entity>,
    skip: Vec<Entity>,
    stack: Vec<Entity>,
}

impl Walk {
    pub(crate) fn advance(
        &mut self,
        world: &mut World,
        gravity: Gravity,
        delta: f32,
        scratch: &mut Scratch,
    ) {
        self.character.clear();
        self.character
            .extend(world.iter::<Character>().map(|(entity, _)| entity));
        self.character.sort_unstable();
        for at in 0..self.character.len() {
            let entity = self.character[at];
            let Some(held) = world.get::<Character>(entity).copied() else {
                continue;
            };
            let mut character = held;
            walk(world, entity, &mut character, gravity, delta, self, scratch);
            world.insert(entity, character);
        }
    }
}

fn walk(
    world: &mut World,
    entity: Entity,
    character: &mut Character,
    gravity: Gravity,
    delta: f32,
    buffers: &mut Walk,
    scratch: &mut Scratch,
) {
    let up = gravity.up();
    assert!(
        world.get::<Parent>(entity).is_none(),
        "the character of entity {} follows a parent",
        entity.index(),
    );
    let transform = *world.get::<LocalTransform>(entity).unwrap_or_else(|| {
        panic!(
            "the character of entity {} holds no local transform",
            entity.index(),
        )
    });
    let local = transform.0;
    let rotation = local.rotation.normalize();
    let shape = character.shape().scaled(local.scale.x);
    let filter = world
        .get::<Collider>(entity)
        .map(Collider::filter)
        .unwrap_or(CollisionFilter::DEFAULT);
    subtree(world, entity, buffers);
    let start = depart(
        world,
        &shape,
        local.translation,
        rotation,
        filter,
        buffers.skip.as_slice(),
        scratch,
    );
    let mut probe = Probe::new(&shape, filter, buffers.skip.as_slice(), scratch);
    let rise = character.velocity.dot(up);
    let mut vertical = if character.grounded {
        if rise > 0.0 { rise } else { 0.0 }
    } else {
        character.vertical - gravity.magnitude() * delta
    };
    let mut position = start;
    let mut motion = (character.velocity - up * rise + up * vertical) * delta;
    let mut slides = SLIDES;
    while motion.length_squared() > STILL * STILL && slides > 0 {
        slides -= 1;
        let reach = motion.length();
        let Some(hit) = probe.cast(world, position, rotation, motion, reach) else {
            position += motion;
            break;
        };
        let used = (hit.distance / reach).clamp(0.0, 1.0);
        position += motion * used;
        let leftover = motion * (1.0 - used);
        if character.step_height > 0.0
            && hit.normal.dot(up) < character.walkable()
            && let Some(climbed) = climb(
                &mut probe, world, position, rotation, leftover, character, up,
            )
        {
            position = climbed;
            motion = Vec3::ZERO;
            continue;
        }
        let closing = leftover.dot(hit.normal);
        let mut rest = if closing < 0.0 {
            leftover - hit.normal * closing
        } else {
            Vec3::ZERO
        };
        if hit.normal.dot(up) < character.walkable() {
            rest -= up * rest.dot(up).min(0.0);
        }
        motion = rest;
    }
    let mut landed = false;
    if vertical <= 0.0 {
        let reach = character.snap_distance + SKIN * 2.0;
        if let Some(hit) = probe.cast(world, position, rotation, -up, reach)
            && hit.distance <= character.snap_distance
            && hit.normal.dot(up) >= character.walkable()
        {
            position -= up * hit.distance;
            vertical = 0.0;
            character.ground_normal = hit.normal;
            landed = true;
        }
    }
    if !landed {
        character.ground_normal = Vec3::ZERO;
    }
    character.grounded = landed;
    character.vertical = vertical;
    let placed = Transform {
        translation: position,
        rotation,
        scale: local.scale,
    };
    world.insert(entity, LocalTransform(placed));
}

fn climb(
    probe: &mut Probe<'_>,
    world: &mut World,
    position: Vec3,
    rotation: Quat,
    forward: Vec3,
    character: &Character,
    up: Vec3,
) -> Option<Vec3> {
    let step = character.step_height;
    if probe.cast(world, position, rotation, up, step).is_some() {
        return None;
    }
    let level = forward - up * forward.dot(up);
    if level.length_squared() <= STILL * STILL {
        return None;
    }
    let direction = level.normalize();
    let reach = level.length().max(character.radius);
    let lifted = position + up * step;
    let used = probe
        .cast(world, lifted, rotation, direction, reach)
        .map_or(reach, |hit| hit.distance);
    if used <= STILL {
        return None;
    }
    let ahead = lifted + direction * used;
    let down = probe.cast(world, ahead, rotation, -up, step + SKIN * 2.0)?;
    if down.normal.dot(up) < character.walkable() {
        return None;
    }
    let landed = ahead - up * down.distance;
    ((landed - position).dot(up) >= 0.0).then_some(landed)
}

fn depart(
    world: &mut World,
    shape: &Shape,
    position: Vec3,
    rotation: Quat,
    filter: CollisionFilter,
    skip: &[Entity],
    scratch: &mut Scratch,
) -> Vec3 {
    let mut candidate = std::mem::take(&mut scratch.candidate);
    let mut position = position;
    for _ in 0..DEPENETRATIONS {
        let held = Solid::new(position, rotation, shape.clone());
        let reach = held.shape.aabb(position, rotation);
        let mut deepest: Option<(f32, Vec3)> = None;
        crate::broad::with_broad(world, |broad, _| broad.overlap(reach, &mut candidate));
        for entity in candidate.iter().copied() {
            let Some(collider) = world.get::<Collider>(entity) else {
                continue;
            };
            if collider.is_sensor() || !filter.accepts(collider.filter()) || skip.contains(&entity)
            {
                continue;
            }
            let (center, turn, scale) = pose(world, entity, collider);
            let shapes = collider.shape().scaled(scale);
            let other = shapes.aabb(center, turn);
            if other.min.x > reach.max.x
                || other.max.x < reach.min.x
                || other.min.y > reach.max.y
                || other.max.y < reach.min.y
                || other.min.z > reach.max.z
                || other.max.z < reach.min.z
            {
                continue;
            }
            let other = Solid::new(center, turn, shapes);
            contact::collide(&held, &other, 0.0, scratch);
            for manifold in &scratch.manifold {
                for point in &manifold.points {
                    if deepest.is_none_or(|(held, _)| point.separation < held) {
                        deepest = Some((point.separation, manifold.normal));
                    }
                }
            }
        }
        let Some((separation, normal)) = deepest.filter(|(separation, _)| *separation < 0.0) else {
            break;
        };
        position += normal * separation;
    }
    scratch.candidate = candidate;
    position
}

fn subtree(world: &World, entity: Entity, buffers: &mut Walk) {
    buffers.skip.clear();
    buffers.stack.clear();
    buffers.stack.push(entity);
    while let Some(at) = buffers.stack.pop() {
        if world.contains::<Collider>(at) {
            buffers.skip.push(at);
        }
        buffers.stack.extend(children(world, at).iter().copied());
    }
}

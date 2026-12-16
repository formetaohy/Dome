use crate::Collider;
use crate::CollisionFilter;
use crate::Gravity;
use crate::Shape;
use crate::broad::Broad;
use crate::cast::{Probe, SKIN};
use crate::scratch::Scratch;
use dome_ecs::{EffectiveHidden, Entity, LocalTransform, Parent, World, children, propagate_from};
use dome_ecs::{State, StateHasher};
use dome_math::{Quat, Transform, Vec3};

const SLIDES: usize = 4;
const STILL: f32 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Character {
    radius: f32,
    half_height: f32,
    step_height: f32,
    max_slope: f32,
    snap_distance: f32,
    velocity: Vec3,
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

    #[cfg(test)]
    pub(crate) fn with_ground(mut self, grounded: bool, ground_normal: Vec3) -> Self {
        self.grounded = grounded;
        self.ground_normal = ground_normal;
        self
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
        tree: &mut Broad,
        scratch: &mut Scratch,
    ) {
        self.character.clear();
        self.character.extend(
            world
                .iter::<Character>()
                .filter(|(entity, _)| !world.contains::<EffectiveHidden>(*entity))
                .map(|(entity, _)| entity),
        );
        self.character.sort_unstable();
        for at in 0..self.character.len() {
            let entity = self.character[at];
            let Some(held) = world.get::<Character>(entity).copied() else {
                continue;
            };
            let mut character = held;
            walk(
                world,
                entity,
                &mut character,
                &Fall::of(gravity, delta),
                tree,
                self,
                scratch,
            );
            world.insert(entity, character);
        }
    }
}

struct Fall {
    up: Vec3,
    magnitude: f32,
    delta: f32,
}

impl Fall {
    fn of(gravity: Gravity, delta: f32) -> Self {
        Self {
            up: gravity.up(),
            magnitude: gravity.magnitude(),
            delta,
        }
    }
}

fn walk(
    world: &mut World,
    entity: Entity,
    character: &mut Character,
    fall: &Fall,
    tree: &mut Broad,
    buffers: &mut Walk,
    scratch: &mut Scratch,
) {
    let up = fall.up;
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
    let mut probe = Probe::new(&shape, filter, &buffers.skip, tree, scratch);
    let start = probe.depart(world, local.translation, rotation);
    let mut velocity = character.velocity;
    if !character.grounded {
        velocity -= up * (fall.magnitude * fall.delta);
    }
    let rise = velocity.dot(up);
    let mut position = start;
    let mut motion = velocity * fall.delta;
    let mut slides = SLIDES;
    while motion.length_squared() > STILL * STILL && slides > 0 {
        slides -= 1;
        let reach = motion.length();
        let Some(hit) = probe.cast(world, position, rotation, motion, reach) else {
            position += motion;
            break;
        };
        let blocked = hit.normal.dot(up) < character.walkable();
        if blocked
            && character.step_height > 0.0
            && let Some(climbed) =
                climb(&mut probe, world, position, rotation, motion, character, up)
        {
            let used = climbed - position;
            if used.length_squared() <= STILL * STILL {
                velocity -= up * velocity.dot(up);
                break;
            }
            position = climbed;
            motion -= used;
            motion -= up * motion.dot(up);
            velocity -= up * velocity.dot(up);
            continue;
        }
        let used = (hit.distance / reach).clamp(0.0, 1.0);
        position += motion * used;
        let leftover = motion * (1.0 - used);
        let closing = leftover.dot(hit.normal);
        let mut rest = if closing < 0.0 {
            leftover - hit.normal * closing
        } else {
            Vec3::ZERO
        };
        if blocked {
            rest -= up * rest.dot(up).min(0.0);
        }
        motion = rest;
        let into = velocity.dot(hit.normal);
        if into < 0.0 {
            velocity -= hit.normal * into;
        }
        if blocked {
            velocity -= up * velocity.dot(up).min(0.0);
        }
    }
    let mut landed = false;
    let limit = if rise <= 0.0 {
        character.snap_distance
    } else {
        SKIN * 4.0
    };
    let reach = limit + SKIN * 2.0;
    if let Some(hit) = probe.cast(world, position, rotation, -up, reach)
        && hit.distance <= limit
        && hit.normal.dot(up) >= character.walkable()
    {
        position -= up * hit.distance;
        velocity -= up * velocity.dot(up).min(0.0);
        character.ground_normal = hit.normal;
        landed = true;
    }
    if !landed {
        character.ground_normal = Vec3::ZERO;
    }
    character.grounded = landed;
    character.velocity = velocity;
    let placed = Transform {
        translation: position,
        rotation,
        scale: local.scale,
    };
    world.insert(entity, LocalTransform(placed));
    propagate_from(world, entity);
    tree.upsert(world, entity);
}

fn climb(
    probe: &mut Probe<'_>,
    world: &World,
    position: Vec3,
    rotation: Quat,
    motion: Vec3,
    character: &Character,
    up: Vec3,
) -> Option<Vec3> {
    let step = character.step_height;
    let level = motion - up * motion.dot(up);
    if level.length_squared() <= STILL * STILL {
        return None;
    }
    if probe.cast(world, position, rotation, up, step).is_some() {
        return None;
    }
    let reach = level.length();
    let direction = level / reach;
    let lifted = position + up * step;
    let used = probe
        .cast(world, lifted, rotation, direction, reach)
        .map_or(reach, |hit| hit.distance);
    if used <= STILL {
        return None;
    }
    let ahead = lifted + direction * used;
    let down = probe.cast(world, ahead, rotation, -up, step + SKIN * 2.0)?;
    if down.normal.dot(up) < character.walkable()
        && probe
            .cast(
                world,
                ahead + direction * character.radius,
                rotation,
                -up,
                step + SKIN * 2.0,
            )
            .is_none_or(|beyond| beyond.normal.dot(up) < character.walkable())
    {
        return None;
    }
    let landed = ahead - up * down.distance;
    ((landed - position).dot(up) > STILL).then_some(landed)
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

impl State for Walk {
    fn feed_state(&self, state: &mut StateHasher) {
        self.character.feed_state(state);
        self.skip.feed_state(state);
        self.stack.feed_state(state);
    }
}

#[cfg(test)]
impl Walk {
    pub(crate) fn perturb(&mut self, entity: Entity) {
        self.skip.push(entity);
    }
}

#[cfg(test)]
mod tests {
    use crate::state::{digest_state, sample_entity};
    use crate::step::state_tests::{fixture, walk_of};

    #[test]
    fn every_walk_cache_field_reaches_the_digest() {
        let before = {
            let (_, mut simulation) = fixture();
            digest_state(walk_of(&mut simulation))
        };
        let entity = sample_entity();
        let (_, mut simulation) = fixture();
        walk_of(&mut simulation).character.push(entity);
        assert_ne!(before, digest_state(walk_of(&mut simulation)), "character");
        let (_, mut simulation) = fixture();
        walk_of(&mut simulation).skip.push(entity);
        assert_ne!(before, digest_state(walk_of(&mut simulation)), "skip");
        let (_, mut simulation) = fixture();
        walk_of(&mut simulation).stack.push(entity);
        assert_ne!(before, digest_state(walk_of(&mut simulation)), "stack");
    }
}

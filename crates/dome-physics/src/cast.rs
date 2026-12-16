use crate::Collider;
use crate::CollisionFilter;
use crate::Shape;
use crate::contact::{self, Manifold};
use crate::gjk::{self, Core};
use crate::mesh_contact;
use crate::scratch::Scratch;
use crate::solid::Solid;
use dome_ecs::{Entity, LocalTransform, WorldTransform, WorldView};
use dome_math::{Aabb, Quat, Vec3};

pub(crate) const SKIN: f32 = 1e-3;
const BLOCKING: f32 = 1e-5;
const DEPENETRATIONS: usize = 2;
const ITERATIONS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShapeHit {
    pub entity: Entity,
    pub distance: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

pub(crate) struct Probe<'a> {
    shape: &'a Shape,
    filter: CollisionFilter,
    skip: &'a [Entity],
    broad: &'a mut crate::broad::Broad,
    scratch: &'a mut Scratch,
}

impl<'a> Probe<'a> {
    pub(crate) fn new(
        shape: &'a Shape,
        filter: CollisionFilter,
        skip: &'a [Entity],
        broad: &'a mut crate::broad::Broad,
        scratch: &'a mut Scratch,
    ) -> Self {
        assert!(
            !matches!(shape, Shape::Mesh { .. }),
            "a probe moves where convex shapes sweep alone",
        );
        Self {
            shape,
            filter,
            skip,
            broad,
            scratch,
        }
    }

    pub(crate) fn cast(
        &mut self,
        world: &WorldView,
        position: Vec3,
        rotation: Quat,
        direction: Vec3,
        reach: f32,
    ) -> Option<ShapeHit> {
        assert!(
            direction.length_squared() > 1e-12 && reach.is_finite() && reach >= 0.0,
            "a probe sweeps {reach} along no direction",
        );
        let direction = direction.normalize();
        let held = self.shape.aabb(position, rotation);
        let margin = direction.abs() * reach + Vec3::splat(SKIN);
        let query = Query {
            position,
            rotation,
            direction,
            reach,
            swept: Aabb::new(held.min - margin, held.max + margin),
        };
        let mut candidates = std::mem::take(&mut self.scratch.candidate);
        self.broad.overlap(query.swept, &mut candidates);
        let mut best: Option<ShapeHit> = None;
        for entity in candidates.iter().copied() {
            let Some(collider) = world.get::<Collider>(entity) else {
                continue;
            };
            if collider.is_sensor()
                || !self.filter.accepts(collider.filter())
                || self.skip.contains(&entity)
            {
                continue;
            }
            let (center, turn, scale) = pose(world, entity, collider);
            let Some((distance, point, normal)) =
                self.obstacle(collider, center, turn, scale, &query)
            else {
                continue;
            };
            let held = ShapeHit {
                entity,
                distance,
                point,
                normal,
            };
            let ordered = match best {
                Some(before) => {
                    held.distance < before.distance
                        || (held.distance == before.distance
                            && key(held.entity) < key(before.entity))
                }
                None => true,
            };
            if ordered {
                best = Some(held);
            }
        }
        self.scratch.candidate = candidates;
        best
    }

    pub(crate) fn depart(&mut self, world: &WorldView, position: Vec3, rotation: Quat) -> Vec3 {
        let mut candidate = std::mem::take(&mut self.scratch.candidate);
        let mut position = position;
        for _ in 0..DEPENETRATIONS {
            let held = Solid::new(position, rotation, self.shape.clone());
            let reach = held.shape.aabb(position, rotation);
            let mut deepest: Option<(f32, Vec3)> = None;
            self.broad.overlap(reach, &mut candidate);
            for entity in candidate.iter().copied() {
                let Some(collider) = world.get::<Collider>(entity) else {
                    continue;
                };
                if collider.is_sensor()
                    || !self.filter.accepts(collider.filter())
                    || self.skip.contains(&entity)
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
                contact::collide(&held, &other, 0.0, self.scratch);
                for manifold in &self.scratch.manifold {
                    for point in &manifold.points {
                        if deepest.is_none_or(|(held, _)| point.separation < held) {
                            deepest = Some((point.separation, manifold.normal));
                        }
                    }
                }
            }
            let Some((separation, normal)) = deepest.filter(|(separation, _)| *separation < 0.0)
            else {
                break;
            };
            position += normal * separation;
        }
        self.scratch.candidate = candidate;
        position
    }

    fn obstacle(
        &mut self,
        collider: &Collider,
        center: Vec3,
        turn: Quat,
        scale: f32,
        query: &Query,
    ) -> Option<(f32, Vec3, Vec3)> {
        let shape = collider.shape().scaled(scale);
        match &shape {
            Shape::Mesh {
                mesh,
                scale: mesh_scale,
            } => self.mesh_obstacle(mesh, *mesh_scale, center, turn, query),
            _ => {
                let held = shape.aabb(center, turn);
                let margin = Vec3::splat(SKIN);
                if !Aabb::new(held.min - margin, held.max + margin).intersects(query.swept) {
                    return None;
                }
                let moving = Solid::new(query.position, query.rotation, self.shape.clone());
                let obstacle = Solid::new(center, turn, shape);
                if contact::intersects(&moving, &obstacle, self.scratch) {
                    return self.penetration(&moving, &obstacle, query);
                }
                let held = sweep(
                    &core(self.shape, query.position, query.rotation),
                    &core(&obstacle.shape, center, turn),
                    query.direction,
                    query.reach,
                );
                match held {
                    Swept::Hit(hit) => Some((hit.distance, hit.point, hit.normal)),
                    Swept::Clear => None,
                    Swept::Overlap => self.penetration(&moving, &obstacle, query),
                }
            }
        }
    }

    fn mesh_obstacle(
        &mut self,
        mesh: &crate::TriangleMesh,
        mesh_scale: f32,
        center: Vec3,
        turn: Quat,
        query: &Query,
    ) -> Option<(f32, Vec3, Vec3)> {
        let inverse = turn.inverse();
        let shape = self.shape.scaled(1.0 / mesh_scale);
        let position = inverse.rotate_vec3(query.position - center) / mesh_scale;
        let rotation = (inverse * query.rotation).normalize();
        let moving = core(&shape, position, rotation);
        let direction = inverse.rotate_vec3(query.direction);
        let reach = query.reach / mesh_scale;
        let bounds = swept_volume(&moving, direction, reach);
        let mut best: Option<(f32, Vec3, Vec3)> = None;
        let mut candidates = std::mem::take(&mut self.scratch.triangle);
        mesh.candidates(bounds, &mut candidates);
        for index in candidates.iter().copied() {
            let triangle = mesh.triangle(index);
            let held = match sweep(&moving, &Core::new(&triangle, 0.0), direction, reach) {
                Swept::Hit(hit) => Some((hit.distance, hit.point, hit.normal)),
                Swept::Clear => None,
                Swept::Overlap => {
                    let solid = Solid::new(position, rotation, shape.clone());
                    mesh_contact::convex_triangle(&solid, triangle, 0.0).and_then(|contact| {
                        facing(contact.manifold.normal, &contact.manifold, direction)
                            .map(|(point, normal)| (0.0, point, normal))
                            .or_else(|| {
                                contact
                                    .manifold
                                    .points
                                    .iter()
                                    .filter(|point| point.separation <= 0.0)
                                    .min_by(|left, right| {
                                        left.separation.total_cmp(&right.separation)
                                    })
                                    .map(|point| (0.0, point.position, contact.manifold.normal))
                            })
                    })
                }
            };
            let Some((distance, point, normal)) = held else {
                continue;
            };
            if best.is_none_or(|(held, _, _)| distance < held) {
                best = Some((distance, turn.rotate_vec3(point), turn.rotate_vec3(normal)));
            }
        }
        self.scratch.triangle = candidates;
        best.map(|(distance, point, normal)| {
            (distance * mesh_scale, center + point * mesh_scale, normal)
        })
    }

    fn penetration(
        &mut self,
        moving: &Solid,
        obstacle: &Solid,
        query: &Query,
    ) -> Option<(f32, Vec3, Vec3)> {
        contact::collide(moving, obstacle, 0.0, self.scratch);
        if let Some((point, normal)) = self
            .scratch
            .manifold
            .iter()
            .find_map(|manifold| facing(-manifold.normal, manifold, query.direction))
        {
            return Some((0.0, point, normal));
        }
        let deepest = self
            .scratch
            .manifold
            .iter()
            .flat_map(|manifold| {
                manifold
                    .points
                    .iter()
                    .filter(|point| point.separation <= 0.0)
                    .map(move |point| (point.separation, point.position, manifold.normal))
            })
            .min_by(|left, right| left.0.total_cmp(&right.0))?;
        Some((0.0, deepest.1, -deepest.2))
    }
}

fn facing(normal: Vec3, manifold: &Manifold, direction: Vec3) -> Option<(Vec3, Vec3)> {
    if normal.dot(direction) > -BLOCKING {
        return None;
    }
    manifold
        .points
        .iter()
        .filter(|point| point.separation <= 0.0)
        .min_by(|left, right| left.separation.total_cmp(&right.separation))
        .map(|point| (point.position, normal))
}

struct Query {
    position: Vec3,
    rotation: Quat,
    direction: Vec3,
    reach: f32,
    swept: Aabb,
}

struct Sweep {
    distance: f32,
    point: Vec3,
    normal: Vec3,
}

enum Swept {
    Clear,
    Overlap,
    Hit(Sweep),
}

fn sweep(moving: &Core, obstacle: &Core, direction: Vec3, reach: f32) -> Swept {
    let mut at = 0.0;
    let mut held: Option<(Vec3, Vec3)> = None;
    for step in 0..ITERATIONS {
        let placed = moving.translated(direction * at);
        let Some(pair) = gjk::distance(&placed, obstacle) else {
            if step == 0 {
                return Swept::Overlap;
            }
            let (point, normal) = held.expect("a sweep that clears steps from a witness");
            return Swept::Hit(Sweep {
                distance: at,
                point,
                normal,
            });
        };
        if step == 0 && pair.separation <= 0.0 {
            return Swept::Overlap;
        }
        let closing = direction.dot(pair.normal);
        if closing <= BLOCKING {
            return Swept::Clear;
        }
        if pair.separation <= SKIN {
            return Swept::Hit(Sweep {
                distance: at,
                point: pair.second,
                normal: -pair.normal,
            });
        }
        held = Some((pair.second, -pair.normal));
        at += pair.separation / closing;
        if at > reach {
            return Swept::Clear;
        }
    }
    let (point, normal) = held.expect("a sweep that advances steps from a witness");
    Swept::Hit(Sweep {
        distance: at.min(reach),
        point,
        normal,
    })
}

fn swept_volume(core: &Core, direction: Vec3, reach: f32) -> Aabb {
    let held = core.aabb();
    let margin = direction.abs() * reach + Vec3::splat(core.margin + SKIN);
    Aabb::new(held.min - margin, held.max + margin)
}

pub(crate) fn core(shape: &Shape, position: Vec3, rotation: Quat) -> Core {
    match shape {
        Shape::Sphere { radius } => Core::point(position, *radius),
        Shape::Capsule {
            radius,
            half_height,
        } => {
            let axis = rotation.rotate_vec3(Vec3::Y) * *half_height;
            Core::new(&[position - axis, position + axis], *radius)
        }
        Shape::Cuboid { half_extents } => {
            let mut points = [Vec3::ZERO; 8];
            for (at, point) in points.iter_mut().enumerate() {
                let side = Vec3::new(
                    if at & 1 == 0 { -1.0 } else { 1.0 },
                    if at & 2 == 0 { -1.0 } else { 1.0 },
                    if at & 4 == 0 { -1.0 } else { 1.0 },
                );
                *point = position + rotation.rotate_vec3(side * *half_extents);
            }
            Core::new(&points, 0.0)
        }
        Shape::Mesh { .. } => panic!("a mesh carries no support core"),
    }
}

pub(crate) fn pose(world: &WorldView, entity: Entity, collider: &Collider) -> (Vec3, Quat, f32) {
    let matrix = world
        .get::<WorldTransform>(entity)
        .map(|held| held.0)
        .or_else(|| {
            world
                .get::<LocalTransform>(entity)
                .map(|held| held.0.matrix())
        })
        .unwrap_or_else(|| {
            panic!(
                "the collider of entity {} holds no transform",
                entity.index(),
            )
        });
    let scale = matrix.uniform_scale().unwrap_or_else(|| {
        let lengths = Vec3::new(
            matrix.col(0).truncate().length(),
            matrix.col(1).truncate().length(),
            matrix.col(2).truncate().length(),
        );
        panic!("a collider of scale {lengths:?} shrinks its body unevenly")
    });
    let rotation = matrix.rotation();
    (
        matrix.translation() + rotation.rotate_vec3(collider.center() * scale),
        rotation,
        scale,
    )
}

fn key(entity: Entity) -> (u32, u64) {
    (entity.index(), entity.generation())
}

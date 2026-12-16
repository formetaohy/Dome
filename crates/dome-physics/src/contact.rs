use crate::Shape;
use crate::box_contact;
use crate::mesh_contact;
use crate::scratch::Scratch;
use crate::segment::{closest_point_segment, closest_segment_segment};
use crate::shape::capsule_segment;
use crate::solid::Solid;
use arrayvec::ArrayVec;
use dome_ecs::{State, StateHasher};
use dome_math::{Vec2, Vec3};

pub(crate) const CONTACT_GAP: f32 = 0.01;
const DISTANCE_EPSILON: f32 = 1e-6;
const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
pub(crate) const MANIFOLD_POINTS: usize = 4;
pub(crate) const MANIFOLD_CANDIDATES: usize = 8;

pub(crate) struct Manifold {
    pub normal: Vec3,
    pub part: u32,
    pub points: ArrayVec<ManifoldPoint, MANIFOLD_POINTS>,
}

pub(crate) struct ManifoldPoint {
    pub position: Vec3,
    pub separation: f32,
    pub feature: u64,
}

pub(crate) type RawPoint = (Vec3, f32, u64);
pub(crate) type Candidates = ArrayVec<RawPoint, MANIFOLD_CANDIDATES>;

pub(crate) fn candidate(position: Vec3, separation: f32, feature: u64) -> Candidates {
    let mut held = Candidates::new();
    held.push((position, separation, feature));
    held
}

impl Manifold {
    pub(crate) fn new(normal: Vec3, mut points: Candidates, gap: f32) -> Option<Self> {
        let length = normal.length();
        assert!(
            length > DISTANCE_EPSILON,
            "a contact manifold carries no direction",
        );
        let normal = normal / length;
        points.retain(|(_, separation, _)| *separation <= gap);
        points.sort_by(|left, right| lexicographic(left.0, right.0));
        dedup(&mut points);
        if points.is_empty() {
            return None;
        }
        let points = if points.len() > MANIFOLD_POINTS {
            spread(&points, normal)
        } else {
            points.iter().copied().collect()
        };
        Some(Self {
            normal,
            part: 0,
            points: points
                .into_iter()
                .map(|(position, separation, feature)| ManifoldPoint {
                    position,
                    separation,
                    feature,
                })
                .collect(),
        })
    }
}

fn dedup(points: &mut Candidates) {
    let mut kept = 0;
    for index in 0..points.len() {
        let held = points[index];
        if kept == 0 || (held.0 - points[kept - 1].0).length_squared() >= 1e-8 {
            points[kept] = held;
            kept += 1;
        }
    }
    points.truncate(kept);
}

fn spread(points: &[RawPoint], normal: Vec3) -> Candidates {
    assert!(
        points.len() <= MANIFOLD_CANDIDATES,
        "a contact manifold of {} points outruns the {MANIFOLD_CANDIDATES} a spread selects from",
        points.len(),
    );
    let basis = plane_basis(normal);
    let mut flat = [Vec2::ZERO; MANIFOLD_CANDIDATES];
    for (at, (position, _, _)) in points.iter().enumerate() {
        flat[at] = Vec2::new(basis.0.dot(*position), basis.1.dot(*position));
    }
    let mut chosen = [0usize; MANIFOLD_POINTS];
    chosen[0] = (0..points.len())
        .min_by(|left, right| points[*left].1.total_cmp(&points[*right].1))
        .expect("a spread manifold holds a point");
    let mut count = 1;
    while count < MANIFOLD_POINTS {
        let mut best = None;
        for index in 0..points.len() {
            if chosen[..count].contains(&index) {
                continue;
            }
            let area = covered(&flat, &chosen[..count], index);
            if best.is_none_or(|(_, held): (usize, f32)| area >= held) {
                best = Some((index, area));
            }
        }
        chosen[count] = best.expect("a spread manifold holds a spare point").0;
        count += 1;
    }
    let mut held = chosen
        .iter()
        .map(|index| points[*index])
        .collect::<Candidates>();
    held.sort_by(|left, right| lexicographic(left.0, right.0));
    held
}

fn covered(flat: &[Vec2], chosen: &[usize], candidate: usize) -> f32 {
    let mut sorted = [Vec2::ZERO; MANIFOLD_POINTS];
    for (at, index) in chosen.iter().enumerate() {
        sorted[at] = flat[*index];
    }
    let length = chosen.len() + 1;
    sorted[length - 1] = flat[candidate];
    for at in 1..length {
        let mut cursor = at;
        while cursor > 0 && lexicographic2(sorted[cursor], sorted[cursor - 1]).is_lt() {
            sorted.swap(cursor, cursor - 1);
            cursor -= 1;
        }
    }
    let mut hull = [Vec2::ZERO; MANIFOLD_CANDIDATES];
    let mut top = 0;
    for point in &sorted[..length] {
        while top >= 2 && turn(hull[top - 2], hull[top - 1], *point) <= 0.0 {
            top -= 1;
        }
        hull[top] = *point;
        top += 1;
    }
    let lower = top + 1;
    for point in sorted[..length].iter().rev().skip(1) {
        while top >= lower && turn(hull[top - 2], hull[top - 1], *point) <= 0.0 {
            top -= 1;
        }
        hull[top] = *point;
        top += 1;
    }
    top -= 1;
    if top < 3 {
        return 0.0;
    }
    let mut area = 0.0;
    for index in 0..top {
        let current = hull[index];
        let next = hull[(index + 1) % top];
        area += current.x * next.y - next.x * current.y;
    }
    area.abs() * 0.5
}

fn turn(first: Vec2, second: Vec2, third: Vec2) -> f32 {
    (second.x - first.x) * (third.y - first.y) - (second.y - first.y) * (third.x - first.x)
}

fn plane_basis(normal: Vec3) -> (Vec3, Vec3) {
    let reference = if normal.x.abs() < 0.577 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let first = normal.cross(reference).normalize();
    (first, normal.cross(first))
}

fn lexicographic(left: Vec3, right: Vec3) -> std::cmp::Ordering {
    left.x
        .total_cmp(&right.x)
        .then(left.y.total_cmp(&right.y))
        .then(left.z.total_cmp(&right.z))
}

fn lexicographic2(left: Vec2, right: Vec2) -> std::cmp::Ordering {
    left.x.total_cmp(&right.x).then(left.y.total_cmp(&right.y))
}

pub(crate) fn intersects(first: &Solid, second: &Solid, scratch: &mut Scratch) -> bool {
    match (&first.shape, &second.shape) {
        (Shape::Mesh { .. }, _) => mesh_contact::intersects(first, second, scratch),
        (_, Shape::Mesh { .. }) => mesh_contact::intersects(second, first, scratch),
        (Shape::Cuboid { .. }, Shape::Cuboid { .. }) => box_contact::overlap(first, second),
        (Shape::Sphere { radius: a }, Shape::Sphere { radius: b }) => {
            (first.position - second.position).length_squared() <= (a + b) * (a + b)
        }
        (Shape::Sphere { radius }, Shape::Cuboid { half_extents }) => {
            sphere_box_intersects(first, *radius, second, *half_extents)
        }
        (Shape::Cuboid { half_extents }, Shape::Sphere { radius }) => {
            sphere_box_intersects(second, *radius, first, *half_extents)
        }
        (
            Shape::Sphere { radius },
            Shape::Capsule {
                radius: capsule_radius,
                half_height,
            },
        ) => sphere_capsule_intersects(first, *radius, second, *capsule_radius, *half_height),
        (
            Shape::Capsule {
                radius: capsule_radius,
                half_height,
            },
            Shape::Sphere { radius },
        ) => sphere_capsule_intersects(second, *radius, first, *capsule_radius, *half_height),
        (Shape::Capsule { .. }, Shape::Capsule { .. }) => capsule_capsule_intersects(first, second),
        (
            Shape::Capsule {
                radius,
                half_height,
            },
            Shape::Cuboid { half_extents },
        ) => capsule_box_intersects(first, *radius, *half_height, second, *half_extents),
        (
            Shape::Cuboid { half_extents },
            Shape::Capsule {
                radius,
                half_height,
            },
        ) => capsule_box_intersects(second, *radius, *half_height, first, *half_extents),
    }
}

pub(crate) fn collide(first: &Solid, second: &Solid, gap: f32, scratch: &mut Scratch) {
    if matches!(&first.shape, Shape::Mesh { .. }) || matches!(&second.shape, Shape::Mesh { .. }) {
        mesh_contact::collide(first, second, gap, scratch);
        return;
    }
    scratch.manifold.clear();
    if let Some(manifold) = single(first, second, gap) {
        scratch.manifold.push(manifold);
    }
}

fn single(first: &Solid, second: &Solid, gap: f32) -> Option<Manifold> {
    match (&first.shape, &second.shape) {
        (Shape::Cuboid { .. }, Shape::Cuboid { .. }) => box_contact::box_box(first, second, gap),
        (Shape::Sphere { radius: a }, Shape::Sphere { radius: b }) => {
            sphere_sphere(first, *a, second, *b, gap)
        }
        (Shape::Sphere { radius }, Shape::Cuboid { half_extents }) => {
            sphere_box(first, *radius, second, *half_extents, gap, false)
        }
        (Shape::Cuboid { half_extents }, Shape::Sphere { radius }) => {
            sphere_box(second, *radius, first, *half_extents, gap, true)
        }
        (
            Shape::Sphere { radius },
            Shape::Capsule {
                radius: capsule_radius,
                half_height,
            },
        ) => sphere_capsule(
            first,
            *radius,
            second,
            *capsule_radius,
            *half_height,
            gap,
            false,
        ),
        (
            Shape::Capsule {
                radius: capsule_radius,
                half_height,
            },
            Shape::Sphere { radius },
        ) => sphere_capsule(
            second,
            *radius,
            first,
            *capsule_radius,
            *half_height,
            gap,
            true,
        ),
        (Shape::Capsule { .. }, Shape::Capsule { .. }) => capsule_capsule(first, second, gap),
        (
            Shape::Capsule {
                radius,
                half_height,
            },
            Shape::Cuboid { half_extents },
        ) => capsule_box(
            first,
            *radius,
            *half_height,
            second,
            *half_extents,
            gap,
            false,
        ),
        (
            Shape::Cuboid { half_extents },
            Shape::Capsule {
                radius,
                half_height,
            },
        ) => capsule_box(
            second,
            *radius,
            *half_height,
            first,
            *half_extents,
            gap,
            true,
        ),
        (Shape::Mesh { .. }, _) | (_, Shape::Mesh { .. }) => {
            panic!("a mesh pair dispatches its own contacts")
        }
    }
}

fn sphere_box_intersects(sphere: &Solid, radius: f32, cuboid: &Solid, half_extents: Vec3) -> bool {
    let local = cuboid.to_local(sphere.position);
    let closest = Vec3::new(
        local.x.clamp(-half_extents.x, half_extents.x),
        local.y.clamp(-half_extents.y, half_extents.y),
        local.z.clamp(-half_extents.z, half_extents.z),
    );
    (local - closest).length_squared() <= radius * radius
}

fn sphere_capsule_intersects(
    sphere: &Solid,
    radius: f32,
    capsule: &Solid,
    capsule_radius: f32,
    half_height: f32,
) -> bool {
    let segment = capsule_segment(capsule.position, capsule.rotation, half_height);
    let closest = closest_point_segment(sphere.position, segment);
    let reach = radius + capsule_radius;
    (closest - sphere.position).length_squared() <= reach * reach
}

fn capsule_capsule_intersects(first: &Solid, second: &Solid) -> bool {
    let (first_radius, first_height) = capsule_of(&first.shape);
    let (second_radius, second_height) = capsule_of(&second.shape);
    let first_segment = capsule_segment(first.position, first.rotation, first_height);
    let second_segment = capsule_segment(second.position, second.rotation, second_height);
    let (held, other) = closest_segment_segment(first_segment, second_segment);
    let reach = first_radius + second_radius;
    (held - other).length_squared() <= reach * reach
}

fn capsule_box_intersects(
    capsule: &Solid,
    radius: f32,
    half_height: f32,
    cuboid: &Solid,
    half_extents: Vec3,
) -> bool {
    let segment = capsule_segment(capsule.position, capsule.rotation, half_height);
    let local = (cuboid.to_local(segment.0), cuboid.to_local(segment.1));
    let (segment_point, box_point) =
        crate::segment::closest_segment_box(local.0, local.1 - local.0, half_extents);
    (segment_point - box_point).length_squared() <= radius * radius
}

fn sphere_sphere(
    first: &Solid,
    first_radius: f32,
    second: &Solid,
    second_radius: f32,
    gap: f32,
) -> Option<Manifold> {
    let delta = second.position - first.position;
    let distance = delta.length();
    let normal = if distance > DISTANCE_EPSILON {
        delta / distance
    } else {
        Vec3::Y
    };
    let separation = distance - first_radius - second_radius;
    let point = first.position + normal * (first_radius + separation * 0.5);
    Manifold::new(normal, candidate(point, separation, 0), gap)
}

fn sphere_box(
    sphere: &Solid,
    radius: f32,
    cuboid: &Solid,
    half_extents: Vec3,
    gap: f32,
    flip: bool,
) -> Option<Manifold> {
    let local = cuboid.to_local(sphere.position);
    let closest = Vec3::new(
        local.x.clamp(-half_extents.x, half_extents.x),
        local.y.clamp(-half_extents.y, half_extents.y),
        local.z.clamp(-half_extents.z, half_extents.z),
    );
    let (normal, separation, point) = if closest == local {
        let (distance, axis) = nearest_face(local, half_extents);
        let face = cuboid.rotation.rotate_vec3(axis);
        let normal = -face;
        let separation = -(distance + radius);
        let point = sphere.position + face * ((radius + distance) * 0.5);
        (normal, separation, point)
    } else {
        let delta = closest - local;
        let distance = delta.length();
        let normal = cuboid.rotation.rotate_vec3(delta / distance);
        let separation = distance - radius;
        let point = sphere.position + normal * (radius + separation * 0.5);
        (normal, separation, point)
    };
    Manifold::new(
        if flip { -normal } else { normal },
        candidate(point, separation, 0),
        gap,
    )
}

fn sphere_capsule(
    sphere: &Solid,
    radius: f32,
    capsule: &Solid,
    capsule_radius: f32,
    half_height: f32,
    gap: f32,
    flip: bool,
) -> Option<Manifold> {
    let (start, end) = capsule_segment(capsule.position, capsule.rotation, half_height);
    let closest = closest_point_segment(sphere.position, (start, end));
    let delta = closest - sphere.position;
    let distance = delta.length();
    let normal = if distance > DISTANCE_EPSILON {
        delta / distance
    } else {
        capsule.rotation.rotate_vec3(Vec3::Y)
    };
    let separation = distance - radius - capsule_radius;
    let point = sphere.position + normal * (radius + separation * 0.5);
    Manifold::new(
        if flip { -normal } else { normal },
        candidate(point, separation, 0),
        gap,
    )
}

fn capsule_capsule(first: &Solid, second: &Solid, gap: f32) -> Option<Manifold> {
    let (first_radius, first_height) = capsule_of(&first.shape);
    let (second_radius, second_height) = capsule_of(&second.shape);
    let first_segment = capsule_segment(first.position, first.rotation, first_height);
    let second_segment = capsule_segment(second.position, second.rotation, second_height);
    let (first_point, second_point) = closest_segment_segment(first_segment, second_segment);
    let delta = second_point - first_point;
    let distance = delta.length();
    let first_direction = first_segment.1 - first_segment.0;
    let second_direction = second_segment.1 - second_segment.0;
    let normal = if distance > DISTANCE_EPSILON {
        delta / distance
    } else {
        let cross = first_direction.cross(second_direction);
        if cross.length_squared() > 1e-12 {
            cross.normalize()
        } else if first_direction.length_squared() > 1e-12 {
            perpendicular(first_direction)
        } else {
            Vec3::Y
        }
    };
    let separation = distance - first_radius - second_radius;
    if separation > gap {
        return None;
    }
    let point = first_point + normal * (first_radius + separation * 0.5);
    let mut points = candidate(point, separation, 0);
    let parallel = first_direction.length_squared() > 1e-12
        && second_direction.length_squared() > 1e-12
        && first_direction.dot(second_direction).abs()
            > first_direction.length() * second_direction.length() * 0.999;
    if parallel {
        let axis = first_direction.normalize();
        for (at, endpoint) in [first_segment.0, first_segment.1].into_iter().enumerate() {
            let closest = closest_point_segment(endpoint, second_segment);
            let held = (closest - endpoint).length() - first_radius - second_radius;
            if held <= gap {
                points.push((
                    endpoint + normal * (first_radius + held * 0.5),
                    held,
                    1 + at as u64,
                ));
            }
        }
        for (at, endpoint) in [second_segment.0, second_segment.1].into_iter().enumerate() {
            let closest = closest_point_segment(endpoint, first_segment);
            let held = (closest - endpoint).length() - first_radius - second_radius;
            if held <= gap {
                points.push((
                    closest + normal * (first_radius + held * 0.5),
                    held,
                    3 + at as u64,
                ));
            }
        }
        if points.len() > 2 {
            points.sort_by(|left, right| {
                (left.0 - first_segment.0)
                    .dot(axis)
                    .total_cmp(&(right.0 - first_segment.0).dot(axis))
            });
            let high = *points.last().expect("a manifold holds a point");
            points.truncate(1);
            points.push(high);
        }
    }
    Manifold::new(normal, points, gap)
}

fn capsule_box(
    capsule: &Solid,
    radius: f32,
    half_height: f32,
    cuboid: &Solid,
    half_extents: Vec3,
    gap: f32,
    flip: bool,
) -> Option<Manifold> {
    let segment = capsule_segment(capsule.position, capsule.rotation, half_height);
    let local = (cuboid.to_local(segment.0), cuboid.to_local(segment.1));
    let (segment_point, box_point) =
        crate::segment::closest_segment_box(local.0, local.1 - local.0, half_extents);
    let distance = (segment_point - box_point).length();
    let (normal, point, separation, deep) = if distance > DISTANCE_EPSILON {
        let toward_box = cuboid
            .rotation
            .rotate_vec3((box_point - segment_point) / distance);
        let world = cuboid.to_world(segment_point);
        (
            toward_box,
            world + toward_box * (radius + (distance - radius) * 0.5),
            distance - radius,
            false,
        )
    } else {
        let escape = escape(local.0, local.1, half_extents, radius);
        let face = cuboid.rotation.rotate_vec3(escape.face);
        let normal = -face;
        let world = cuboid.to_world(escape.point);
        (
            normal,
            world + face * (escape.reach * 0.5),
            -escape.reach,
            true,
        )
    };
    if separation > gap {
        return None;
    }
    let mut points = candidate(point, separation, 0);
    if !deep {
        for (endpoint, id) in [(segment.0, 1u64), (segment.1, 2u64)] {
            let local = cuboid.to_local(endpoint);
            let closest = Vec3::new(
                local.x.clamp(-half_extents.x, half_extents.x),
                local.y.clamp(-half_extents.y, half_extents.y),
                local.z.clamp(-half_extents.z, half_extents.z),
            );
            let held = if closest == local {
                -(nearest_face(local, half_extents).0 + radius)
            } else {
                (closest - local).length() - radius
            };
            if held <= gap {
                points.push((endpoint + normal * (radius + held * 0.5), held, id));
            }
        }
        let direction = segment.1 - segment.0;
        if points.len() > 2 && direction.length_squared() > 1e-12 {
            let axis = direction.normalize();
            points.sort_by(|left, right| {
                (left.0 - segment.0)
                    .dot(axis)
                    .total_cmp(&(right.0 - segment.0).dot(axis))
            });
            let high = *points.last().expect("a manifold holds a point");
            points.truncate(1);
            points.push(high);
        }
    }
    Manifold::new(if flip { -normal } else { normal }, points, gap)
}

struct Escape {
    face: Vec3,
    reach: f32,
    point: Vec3,
}

fn escape(start: Vec3, end: Vec3, half_extents: Vec3, radius: f32) -> Escape {
    let start = start.to_array();
    let end = end.to_array();
    let extent = half_extents.to_array();
    let mut best: Option<Escape> = None;
    for (axis, &face) in AXES.iter().enumerate() {
        for sign in [1.0f32, -1.0] {
            let low = (start[axis] * sign).min(end[axis] * sign);
            let reach = extent[axis] + radius - low;
            if best.as_ref().is_none_or(|held| reach < held.reach) {
                let point = if start[axis] * sign <= end[axis] * sign {
                    start
                } else {
                    end
                };
                best = Some(Escape {
                    face: face * sign,
                    reach,
                    point: Vec3::from_array(point),
                });
            }
        }
    }
    best.expect("a capsule spanning a box leaves through one of its faces")
}

fn capsule_of(shape: &Shape) -> (f32, f32) {
    match shape {
        Shape::Capsule {
            radius,
            half_height,
        } => (*radius, *half_height),
        _ => panic!("a capsule collider holds a capsule"),
    }
}

fn nearest_face(point: Vec3, half_extents: Vec3) -> (f32, Vec3) {
    let distances = [
        half_extents.x - point.x.abs(),
        half_extents.y - point.y.abs(),
        half_extents.z - point.z.abs(),
    ];
    let axis = if distances[0] <= distances[1] && distances[0] <= distances[2] {
        0
    } else if distances[1] <= distances[2] {
        1
    } else {
        2
    };
    let direction = match axis {
        0 => Vec3::new(sign(point.x), 0.0, 0.0),
        1 => Vec3::new(0.0, sign(point.y), 0.0),
        _ => Vec3::new(0.0, 0.0, sign(point.z)),
    };
    (distances[axis], direction)
}

fn sign(value: f32) -> f32 {
    if value < 0.0 { -1.0 } else { 1.0 }
}

fn perpendicular(direction: Vec3) -> Vec3 {
    let axis = direction.normalize();
    let (x, y, z) = (axis.x.abs(), axis.y.abs(), axis.z.abs());
    let reference = if x <= y && x <= z {
        Vec3::X
    } else if y <= z {
        Vec3::Y
    } else {
        Vec3::Z
    };
    axis.cross(reference).normalize()
}

impl State for Manifold {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.normal);
        state.feed_u32(self.part);
        state.feed_u64(self.points.len() as u64);
        for point in &self.points {
            point.feed_state(state);
        }
    }
}

impl State for ManifoldPoint {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.position);
        state.feed_f32(self.separation);
        state.feed_u64(self.feature);
    }
}

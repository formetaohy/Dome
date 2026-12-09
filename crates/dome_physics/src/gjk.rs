use dome_math::Vec3;

const ITERATIONS: usize = 32;
const EPSILON: f32 = 1e-6;
const DEGENERATE: f32 = 1e-14;

#[derive(Clone, Copy)]
pub(crate) struct Core {
    points: [Vec3; 8],
    count: usize,
    pub margin: f32,
}

impl Core {
    pub(crate) fn new(points: &[Vec3], margin: f32) -> Self {
        assert!(
            !points.is_empty() && points.len() <= 8,
            "a support core of {} points carries no hull",
            points.len(),
        );
        assert!(
            margin.is_finite() && margin >= 0.0,
            "a support core of margin {margin} rounds no hull",
        );
        let mut held = [Vec3::ZERO; 8];
        held[..points.len()].copy_from_slice(points);
        Self {
            points: held,
            count: points.len(),
            margin,
        }
    }

    pub(crate) fn point(point: Vec3, margin: f32) -> Self {
        Self::new(&[point], margin)
    }

    pub(crate) fn translated(&self, offset: Vec3) -> Self {
        let mut held = *self;
        for at in 0..self.count {
            held.points[at] += offset;
        }
        held
    }

    fn support(&self, direction: Vec3) -> Vec3 {
        let mut best = self.points[0];
        let mut best_dot = best.dot(direction);
        for at in 1..self.count {
            let held = self.points[at];
            let dot = held.dot(direction);
            if dot > best_dot {
                best = held;
                best_dot = dot;
            }
        }
        best
    }

    pub(crate) fn aabb(&self) -> dome_math::Aabb {
        let low = Vec3::new(
            self.support(-Vec3::X).x,
            self.support(-Vec3::Y).y,
            self.support(-Vec3::Z).z,
        ) - Vec3::splat(self.margin);
        let high = Vec3::new(
            self.support(Vec3::X).x,
            self.support(Vec3::Y).y,
            self.support(Vec3::Z).z,
        ) + Vec3::splat(self.margin);
        dome_math::Aabb::new(low, high)
    }
}

pub(crate) struct Pair {
    pub separation: f32,
    pub normal: Vec3,
    pub second: Vec3,
}

pub(crate) fn distance(first: &Core, second: &Core) -> Option<Pair> {
    let held = first.support(Vec3::X);
    let other = second.support(-Vec3::X);
    let mut point = held - other;
    let mut witness = Witness {
        first: held,
        second: other,
    };
    let mut simplex = Simplex::new();
    for _ in 0..ITERATIONS {
        let held = first.support(-point);
        let other = second.support(point);
        let support = held - other;
        let reach = point.length_squared();
        if reach - point.dot(support) <= EPSILON * reach {
            break;
        }
        simplex.push(held, other);
        match simplex.closest() {
            Feature::Overlapping => return None,
            Feature::Separated {
                point: closest,
                first: on_first,
                second: on_second,
            } => {
                point = closest;
                witness = Witness {
                    first: on_first,
                    second: on_second,
                };
            }
        }
    }
    let reach = point.length();
    if reach <= DEGENERATE {
        return None;
    }
    let normal = (witness.second - witness.first) / reach;
    let separation = reach - first.margin - second.margin;
    Some(Pair {
        separation,
        normal,
        second: witness.second - normal * second.margin,
    })
}

#[derive(Clone, Copy, Default)]
struct Witness {
    first: Vec3,
    second: Vec3,
}

enum Feature {
    Overlapping,
    Separated {
        point: Vec3,
        first: Vec3,
        second: Vec3,
    },
}

struct Simplex {
    first: [Vec3; 4],
    second: [Vec3; 4],
    count: usize,
}

impl Simplex {
    fn new() -> Self {
        Self {
            first: [Vec3::ZERO; 4],
            second: [Vec3::ZERO; 4],
            count: 0,
        }
    }

    fn push(&mut self, first: Vec3, second: Vec3) {
        self.first[self.count] = first;
        self.second[self.count] = second;
        self.count += 1;
    }

    fn closest(&mut self) -> Feature {
        match self.count {
            1 => Feature::Separated {
                point: self.first[0] - self.second[0],
                first: self.first[0],
                second: self.second[0],
            },
            2 => self.segment(),
            3 => self.triangle(),
            _ => self.tetrahedron(),
        }
    }

    fn vertex(&self, at: usize) -> Vec3 {
        self.first[at] - self.second[at]
    }

    fn segment(&mut self) -> Feature {
        let held = self.vertex(0);
        let other = self.vertex(1);
        let (point, weights) = closest_segment(held, other);
        self.reduce(&[(0, weights[0]), (1, weights[1])], point)
    }

    fn triangle(&mut self) -> Feature {
        let held = self.vertex(0);
        let other = self.vertex(1);
        let third = self.vertex(2);
        let (point, weights) = closest_triangle(held, other, third);
        self.reduce(&[(0, weights[0]), (1, weights[1]), (2, weights[2])], point)
    }

    fn tetrahedron(&mut self) -> Feature {
        let held = [
            self.vertex(0),
            self.vertex(1),
            self.vertex(2),
            self.vertex(3),
        ];
        let mut best: Option<(Vec3, f32, [f32; 3], [usize; 3])> = None;
        for face in FACES {
            let normal = (held[face[1]] - held[face[0]]).cross(held[face[2]] - held[face[0]]);
            let to_origin = -held[face[0]];
            let to_opposite = held[face[3]] - held[face[0]];
            let height = normal.dot(to_opposite);
            if normal.length_squared() > DEGENERATE
                && height.abs() > 1e-6 * normal.length() * to_opposite.length()
                && normal.dot(to_origin) * height >= 0.0
            {
                continue;
            }
            let (point, weights) = closest_triangle(held[face[0]], held[face[1]], held[face[2]]);
            let reach = point.length_squared();
            if best.is_none_or(|(_, held_reach, _, _)| reach < held_reach) {
                best = Some((point, reach, weights, [face[0], face[1], face[2]]));
            }
        }
        let Some((point, _, weights, vertices)) = best else {
            return Feature::Overlapping;
        };
        self.reduce(
            &[
                (vertices[0], weights[0]),
                (vertices[1], weights[1]),
                (vertices[2], weights[2]),
            ],
            point,
        )
    }

    fn reduce(&mut self, weights: &[(usize, f32)], point: Vec3) -> Feature {
        let mut first = [Vec3::ZERO; 4];
        let mut second = [Vec3::ZERO; 4];
        let mut witness = Witness::default();
        let mut count = 0;
        for (at, weight) in weights {
            if *weight <= 0.0 {
                continue;
            }
            first[count] = self.first[*at];
            second[count] = self.second[*at];
            witness.first += self.first[*at] * *weight;
            witness.second += self.second[*at] * *weight;
            count += 1;
        }
        assert!(count > 0, "a simplex keeps the vertices it weighs");
        self.first = first;
        self.second = second;
        self.count = count;
        Feature::Separated {
            point,
            first: witness.first,
            second: witness.second,
        }
    }
}

const FACES: [[usize; 4]; 4] = [[0, 1, 2, 3], [0, 2, 3, 1], [0, 3, 1, 2], [1, 3, 2, 0]];

fn closest_segment(first: Vec3, second: Vec3) -> (Vec3, [f32; 2]) {
    let held = second - first;
    let length = held.length_squared();
    if length <= DEGENERATE {
        return (first, [1.0, 0.0]);
    }
    let at = (-first.dot(held) / length).clamp(0.0, 1.0);
    (first + held * at, [1.0 - at, at])
}

fn closest_triangle(first: Vec3, second: Vec3, third: Vec3) -> (Vec3, [f32; 3]) {
    let first_second = second - first;
    let first_third = third - first;
    let to_first = -first;
    let hold_second = first_second.dot(to_first);
    let hold_third = first_third.dot(to_first);
    if hold_second <= 0.0 && hold_third <= 0.0 {
        return (first, [1.0, 0.0, 0.0]);
    }
    let to_second = -second;
    let second_first = first_second.dot(to_second);
    let second_third = first_third.dot(to_second);
    if second_first >= 0.0 && second_third <= second_first {
        return (second, [0.0, 1.0, 0.0]);
    }
    let along_third = hold_second * second_third - second_first * hold_third;
    if along_third <= 0.0 && hold_second >= 0.0 && second_first <= 0.0 {
        let weight = hold_second / (hold_second - second_first);
        return (first + first_second * weight, [1.0 - weight, weight, 0.0]);
    }
    let to_third = -third;
    let third_first = first_second.dot(to_third);
    let third_second = first_third.dot(to_third);
    if third_second >= 0.0 && third_first <= third_second {
        return (third, [0.0, 0.0, 1.0]);
    }
    let along_second = third_first * hold_third - hold_second * third_second;
    if along_second <= 0.0 && hold_third >= 0.0 && third_second <= 0.0 {
        let weight = hold_third / (hold_third - third_second);
        return (first + first_third * weight, [1.0 - weight, 0.0, weight]);
    }
    let along_first = second_first * third_second - third_first * second_third;
    if along_first <= 0.0 && second_third - second_first >= 0.0 && third_first - third_second >= 0.0
    {
        let span = (second_third - second_first) + (third_first - third_second);
        let weight = (second_third - second_first) / span;
        return (
            second + (third - second) * weight,
            [0.0, 1.0 - weight, weight],
        );
    }
    let total = along_first + along_second + along_third;
    if total.abs() <= DEGENERATE {
        return (first, [1.0, 0.0, 0.0]);
    }
    let second_weight = along_second / total;
    let third_weight = along_third / total;
    (
        first + first_second * second_weight + first_third * third_weight,
        [
            1.0 - second_weight - third_weight,
            second_weight,
            third_weight,
        ],
    )
}

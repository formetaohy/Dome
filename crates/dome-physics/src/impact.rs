use crate::body::Body;
use crate::cast::core;
use crate::detection::Pair;
use crate::gjk::{self, Core};
use crate::motion::Motion;
use crate::part::Part;
use crate::scratch::Scratch;
use crate::shape::Shape;
use crate::solid::Solid;
use dome_math::{Aabb, Quat, Vec3};

pub(crate) const SKIN: f32 = 1e-3;
const ITERATIONS: usize = 24;
const STILL: f32 = 1e-9;

#[derive(Clone, Copy)]
pub(crate) struct Impact {
    pub first: (Vec3, Quat),
    pub second: (Vec3, Quat),
}

pub(crate) fn impact(
    first_body: &Body,
    second_body: &Body,
    pair: Pair,
    first_motion: Motion,
    second_motion: Motion,
    delta: f32,
    scratch: &mut Scratch,
) -> Option<Impact> {
    let held = &first_body.parts[pair.first_part];
    let other = &second_body.parts[pair.second_part];
    let first_mesh = matches!(held.shape, Shape::Mesh { .. });
    let second_mesh = matches!(other.shape, Shape::Mesh { .. });
    if first_mesh && second_mesh {
        return None;
    }
    if first_mesh || second_mesh {
        return mesh_impact(
            held,
            other,
            first_motion,
            second_motion,
            first_mesh,
            delta,
            scratch,
        );
    }
    let reach = angular_reach(held.offset.length(), held.shape.radius())
        + angular_reach(other.offset.length(), other.shape.radius());
    let closing = closing(first_motion, second_motion, reach, reach);
    if closing <= STILL {
        return None;
    }
    let mut at = 0.0;
    for _ in 0..ITERATIONS {
        let first_pose = first_motion.at(at);
        let second_pose = second_motion.at(at);
        let moving = core(
            &held.shape,
            held.world_position(first_pose.0, first_pose.1),
            held.world_rotation(first_pose.1),
        );
        let obstacle = core(
            &other.shape,
            other.world_position(second_pose.0, second_pose.1),
            other.world_rotation(second_pose.1),
        );
        let Some(pair) = gjk::distance(&moving, &obstacle) else {
            return (at > 0.0).then_some(Impact {
                first: first_pose,
                second: second_pose,
            });
        };
        if pair.separation <= SKIN {
            if at <= 0.0 {
                return None;
            }
            return Some(Impact {
                first: first_pose,
                second: second_pose,
            });
        }
        at += pair.separation / closing;
        if at >= delta {
            return None;
        }
    }
    None
}

fn mesh_impact(
    held: &Part,
    other: &Part,
    first_motion: Motion,
    second_motion: Motion,
    first_mesh: bool,
    delta: f32,
    scratch: &mut Scratch,
) -> Option<Impact> {
    let (mesh_part, convex_part, mesh_motion, convex_motion) = if first_mesh {
        (held, other, first_motion, second_motion)
    } else {
        (other, held, second_motion, first_motion)
    };
    let Shape::Mesh { mesh, scale } = &mesh_part.shape else {
        panic!("a mesh impact holds a mesh collider")
    };
    let scale = *scale;
    let inverse_scale = 1.0 / scale;
    let local_shape = convex_part.shape.scaled(inverse_scale);
    let mesh_reach = angular_reach(mesh_part.offset.length(), mesh_part.shape.radius());
    let convex_reach = angular_reach(convex_part.offset.length(), convex_part.shape.radius());
    let closing = closing(mesh_motion, convex_motion, mesh_reach, convex_reach) * inverse_scale;
    if closing <= STILL {
        return None;
    }
    let slack = (mesh_motion.angular.length() * mesh_reach
        + convex_motion.angular.length() * convex_reach)
        * delta
        * inverse_scale;
    let mut bounds: Option<Aabb> = None;
    for time in [0.0, delta] {
        let local = local_convex(
            mesh_motion,
            convex_motion,
            mesh_part,
            convex_part,
            &local_shape,
            time,
            inverse_scale,
        );
        let hull = core(&local.shape, local.position, local.rotation);
        let aabb = hull.aabb();
        bounds = Some(match bounds {
            Some(held) => held.union(aabb),
            None => aabb,
        });
    }
    let bounds = bounds.expect("a mesh impact sweeps its volume");
    let margin = Vec3::splat(slack + SKIN * inverse_scale * 2.0);
    let swept = Aabb::new(bounds.min - margin, bounds.max + margin);
    let skin = SKIN * inverse_scale;
    let mut best: Option<f32> = None;
    let Scratch {
        triangle: candidates,
        ..
    } = scratch;
    mesh.candidates(swept, candidates);
    for index in candidates.iter().copied() {
        let triangle = mesh.triangle(index);
        let obstacle = Core::new(&triangle, 0.0);
        let mut at = 0.0;
        for _ in 0..ITERATIONS {
            let local = local_convex(
                mesh_motion,
                convex_motion,
                mesh_part,
                convex_part,
                &local_shape,
                at,
                inverse_scale,
            );
            let moving = core(&local.shape, local.position, local.rotation);
            let Some(pair) = gjk::distance(&moving, &obstacle) else {
                if at > 0.0 {
                    best = Some(best.map_or(at, |held: f32| held.min(at)));
                }
                break;
            };
            if pair.separation <= skin {
                if at > 0.0 {
                    best = Some(best.map_or(at, |held: f32| held.min(at)));
                }
                break;
            }
            at += pair.separation / closing;
            if at >= delta {
                break;
            }
        }
    }
    let time = best?;
    if time >= delta {
        return None;
    }
    let mesh_pose = mesh_motion.at(time);
    let convex_pose = convex_motion.at(time);
    Some(if first_mesh {
        Impact {
            first: mesh_pose,
            second: convex_pose,
        }
    } else {
        Impact {
            first: convex_pose,
            second: mesh_pose,
        }
    })
}

fn local_convex(
    mesh_motion: Motion,
    convex_motion: Motion,
    mesh_part: &Part,
    convex_part: &Part,
    local_shape: &Shape,
    time: f32,
    inverse_scale: f32,
) -> Solid {
    let mesh_pose = mesh_motion.at(time);
    let convex_pose = convex_motion.at(time);
    let mesh_position = mesh_part.world_position(mesh_pose.0, mesh_pose.1);
    let mesh_rotation = mesh_part.world_rotation(mesh_pose.1);
    let convex_position = convex_part.world_position(convex_pose.0, convex_pose.1);
    let convex_rotation = convex_part.world_rotation(convex_pose.1);
    let inverse = mesh_rotation.inverse();
    Solid::new(
        inverse.rotate_vec3(convex_position - mesh_position) * inverse_scale,
        (inverse * convex_rotation).normalize(),
        local_shape.clone(),
    )
}

fn closing(first: Motion, second: Motion, first_reach: f32, second_reach: f32) -> f32 {
    (first.linear - second.linear).length()
        + first.angular.length() * first_reach
        + second.angular.length() * second_reach
}

fn angular_reach(offset: f32, radius: f32) -> f32 {
    offset + radius
}

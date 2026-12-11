use super::*;
use dome_ecs::{Column, PreviousTransform};

pub(super) fn posed_transform(
    transforms: Option<&Column<Transform>>,
    previous: Option<&Column<PreviousTransform>>,
    entity: Entity,
    phase: f32,
) -> Option<Transform> {
    assert!(
        phase.is_finite() && (0.0..=1.0).contains(&phase),
        "an entity poses at {phase} outside the span of its fixed step",
    );
    let current = *transforms?.get(entity)?;
    if phase >= 1.0 {
        return Some(current);
    }
    Some(match previous.and_then(|column| column.get(entity)) {
        Some(previous) => Transform::interpolate(previous.0, current, phase),
        None => current,
    })
}

pub(super) fn static_bounds(geometry: &crate::mesh::Geometry, transform: Transform) -> (Vec3, f32) {
    let reach = transform
        .scale
        .abs()
        .x
        .max(transform.scale.abs().y)
        .max(transform.scale.abs().z);
    (
        transform.transform_point(geometry.center),
        geometry.radius * reach,
    )
}

use super::*;
use dome_ecs::{Column, PreviousTransform, WorldTransform};

pub(super) fn posed_transform(
    transforms: Option<&Column<WorldTransform>>,
    previous: Option<&Column<PreviousTransform>>,
    entity: Entity,
    phase: f32,
) -> Option<Mat4> {
    assert!(
        phase.is_finite() && (0.0..=1.0).contains(&phase),
        "an entity poses at {phase} outside the span of its fixed step",
    );
    let current = transforms?.get(entity)?.0;
    if phase >= 1.0 {
        return Some(current);
    }
    Some(match previous.and_then(|column| column.get(entity)) {
        Some(previous) => Mat4::interpolate(previous.0, current, phase),
        None => current,
    })
}

pub(super) fn static_bounds(geometry: &crate::mesh::Geometry, model: Mat4) -> (Vec3, f32) {
    (
        model.transform_point(geometry.center),
        geometry.radius * model.max_scale(),
    )
}

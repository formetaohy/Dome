use dome_ecs::{
    ColorOverride, Entity, IntensityOverride, RangeOverride, SpotInnerOverride, SpotOuterOverride,
    World,
};
use dome_math::{Vec3, Vec4};

pub fn blend_f32(authored: f32, value: Option<(f32, f32)>) -> f32 {
    value.map_or(authored, |(held, weight)| {
        authored + (held - authored) * weight
    })
}

pub fn blend_vec3(authored: Vec3, value: Option<(Vec3, f32)>) -> Vec3 {
    value.map_or(authored, |(held, weight)| {
        authored + (held - authored) * weight
    })
}

pub fn blend_vec4(authored: Vec4, value: Option<(Vec4, f32)>) -> Vec4 {
    value.map_or(authored, |(held, weight)| {
        authored + (held - authored) * weight
    })
}

pub fn blend_distance(authored: f32, value: Option<(f32, f32)>) -> f32 {
    value.map_or(authored, |(held, weight)| {
        if weight >= 1.0 || !authored.is_finite() {
            held
        } else {
            authored + (held - authored) * weight
        }
    })
}

pub fn effective_radiance(
    world: &World,
    entity: Entity,
    color: Vec3,
    intensity: f32,
) -> (Vec3, f32) {
    let color = blend_vec3(
        color,
        world
            .get::<ColorOverride>(entity)
            .map(|held| (held.value, held.weight)),
    );
    let intensity = blend_f32(
        intensity,
        world
            .get::<IntensityOverride>(entity)
            .map(|held| (held.value, held.weight)),
    );
    (color, intensity)
}

pub fn effective_range(world: &World, entity: Entity, range: f32) -> f32 {
    blend_f32(
        range,
        world
            .get::<RangeOverride>(entity)
            .map(|held| (held.value, held.weight)),
    )
    .max(0.0001)
}

pub fn effective_cone(
    authored_inner: f32,
    authored_outer: f32,
    inner_override: Option<(f32, f32)>,
    outer_override: Option<(f32, f32)>,
) -> (f32, f32) {
    let outer = blend_f32(authored_outer, outer_override).max(0.0001);
    let inner = blend_f32(authored_inner, inner_override).min(outer);
    (inner, outer)
}

pub fn effective_spot_cone(world: &World, entity: Entity, inner: f32, outer: f32) -> (f32, f32) {
    effective_cone(
        inner,
        outer,
        world
            .get::<SpotInnerOverride>(entity)
            .map(|held| (held.value, held.weight)),
        world
            .get::<SpotOuterOverride>(entity)
            .map(|held| (held.value, held.weight)),
    )
}

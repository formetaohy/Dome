fn tap(
    held: texture_2d<f32>,
    held_sampler: sampler,
    at: vec2<f32>,
    step: vec2<f32>,
    x: f32,
    y: f32,
) -> vec4<f32> {
    return textureSample(
        held,
        held_sampler,
        vec2<f32>(at.x + step.x * x, at.y + step.y * y),
    );
}
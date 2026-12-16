@group(0) @binding(SKY_VIEW) var<storage, read> view: array<Sky>;
@group(1) @binding(SKY_RADIANCE) var radiance: texture_2d<f32>;
@group(1) @binding(SKY_SAMPLER) var radiance_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) screen: vec2<f32>,
};

struct FragmentIn {
    @location(0) at: vec2<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32) -> VertexOut {
    var x = -1.0;
    var y = -1.0;
    if vertex == 1u {
        x = 3.0;
    }
    if vertex == 2u {
        y = 3.0;
    }
    var output: VertexOut;
    output.position = vec4<f32>(x, y, 1.0, 1.0);
    output.screen = vec2<f32>(x, y);
    return output;
}

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let held = view[0u];
    let ray = input.at;
    let far = held.inverse0 * ray.x + held.inverse1 * ray.y + held.inverse2 + held.inverse3;
    let at = vec4<f32>(far.x / far.w, far.y / far.w, far.z / far.w, 1.0) - held.eye;
    let unit = turned(held.environment0, held.environment1, held.environment2, normalized(at));
    let held_radiance = textureSampleLevel(
        radiance,
        radiance_sampler,
        vec2<f32>(
            atan2(unit.x, -unit.z) * (1.0 / TAU) + 0.5,
            acos(clamped(unit.y, -1.0, 1.0)) * (1.0 / PI),
        ),
        0.0,
    );
    return vec4<f32>(
        held_radiance.x * held.intensity,
        held_radiance.y * held.intensity,
        held_radiance.z * held.intensity,
        0.0,
    );
}

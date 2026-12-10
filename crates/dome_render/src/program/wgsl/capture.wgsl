@group(0) @binding(CAPTURE_SETUP) var<storage, read> setup: array<Atlas>;
@group(1) @binding(CAPTURE_ATLAS) var atlas: texture_2d<f32>;
@group(1) @binding(CAPTURE_SAMPLER) var atlas_sampler: sampler;
@group(1) @binding(CAPTURE_DEPTH) var atlas_depth: texture_depth_2d;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec2<f32>,
};

struct FragmentIn {
    @location(0) at: vec2<f32>,
};

struct FragmentOut {
    @location(0) lit: vec4<f32>,
    @location(1) reach: f32,
};

fn face_of(direction: vec4<f32>, face: f32, texel: f32) -> vec2<f32> {
    let unit = normalized(direction);
    let across = abs(unit.x);
    let up = abs(unit.y);
    let forward = abs(unit.z);
    var index = 0.0;
    var horizontal = -unit.z;
    var vertical = -unit.y;
    var major = across;
    if across >= up && across >= forward {
        if unit.x < 0.0 {
            index = 1.0;
            horizontal = unit.z;
        }
    } else if up >= forward {
        major = up;
        index = 2.0;
        horizontal = unit.x;
        vertical = unit.z;
        if unit.y < 0.0 {
            index = 3.0;
            vertical = -unit.z;
        }
    } else {
        major = forward;
        index = 4.0;
        horizontal = unit.x;
        vertical = -unit.y;
        if unit.z < 0.0 {
            index = 5.0;
            horizontal = -unit.x;
        }
    }
    let span = max(major, 0.000001);
    let left = 0.5 + 0.5 * horizontal / span;
    let top = 0.5 - 0.5 * vertical / span;
    return vec2<f32>(
        (index + clamped(left, texel, 1.0 - texel)) * face,
        clamped(top, texel, 1.0 - texel),
    );
}

fn reach_at(at: vec2<f32>, held: Atlas) -> f32 {
    let extent = vec2<i32>(textureDimensions(atlas_depth));
    let texel = clamp(
        vec2<i32>(floor(at * vec2<f32>(extent))),
        vec2<i32>(0),
        extent - vec2<i32>(1),
    );
    let depth = textureLoad(atlas_depth, texel, 0);
    if depth >= 1.0 {
        return held.far;
    }
    let side = f32(extent.x) * held.face;
    let across = (f32(texel.x) - floor(f32(texel.x) / side) * side + 0.5) * 2.0 / side - 1.0;
    let down = 1.0 - (f32(texel.y) + 0.5) * 2.0 / side;
    let ray = vec2<f32>(across, down) * (1.0 / held.focal);
    let span = (held.far - held.near) * depth - held.far;
    return abs(held.far * held.near / span) * sqrt(1.0 + dot(ray, ray));
}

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
    output.position = vec4<f32>(x, y, 0.0, 1.0);
    output.surface = vec2<f32>(x, y);
    return output;
}

@fragment
fn fragment(input: FragmentIn) -> FragmentOut {
    let held = setup[0u];
    let at = vec2<f32>(input.at.x * 0.5 + 0.5, input.at.y * held.vertical + 0.5);
    let direction = ray(at);
    let held_at = face_of(direction, held.face, held.texel);
    let lit = textureSampleLevel(atlas, atlas_sampler, held_at, 0.0);
    var output: FragmentOut;
    output.lit = vec4<f32>(lit.x, lit.y, lit.z, 1.0);
    output.reach = reach_at(held_at, held);
    return output;
}

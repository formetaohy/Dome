@group(0) @binding(UPSAMPLE_SETTINGS) var<storage, read> settings: array<Upsample>;
@group(1) @binding(UPSAMPLE_SOURCE) var source: texture_2d<f32>;
@group(1) @binding(UPSAMPLE_COVER) var cover: texture_2d<f32>;
@group(1) @binding(UPSAMPLE_DEPTH) var depth: texture_depth_2d;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec2<f32>,
};

struct FragmentIn {
    @location(0) coverage: vec2<f32>,
};

fn cross3(left: vec4<f32>, right: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        left.y * right.z - left.z * right.y,
        left.z * right.x - left.x * right.z,
        left.x * right.y - left.y * right.x,
        0.0,
    );
}

fn held_texel(setup: Upsample, texel: vec2<i32>) -> vec2<i32> {
    return vec2<i32>(
        clamp(texel.x, 0, i32(setup.source_width) - 1),
        clamp(texel.y, 0, i32(setup.source_height) - 1),
    );
}

fn view_position(setup: Upsample, texel: vec2<i32>) -> vec4<f32> {
    let size = vec2<f32>(setup.source_width, setup.source_height);
    let held = held_texel(setup, texel);
    let uv = (vec2<f32>(f32(held.x), f32(held.y)) + 0.5) / size;
    let sampled = textureLoad(depth, held, 0);
    let span = max(setup.far - sampled * (setup.far - setup.near), 0.0001);
    let dist = setup.near * setup.far / span;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, (uv.y - 0.5) / setup.vertical);
    return vec4<f32>(
        ndc.x * dist * setup.tan_vertical * setup.aspect,
        ndc.y * dist * setup.tan_vertical,
        0.0 - dist,
        0.0,
    );
}

fn view_normal(setup: Upsample, texel: vec2<i32>, centre: vec4<f32>) -> vec4<f32> {
    let right = view_position(setup, texel + vec2<i32>(1, 0))
        - view_position(setup, texel - vec2<i32>(1, 0));
    let down = view_position(setup, texel + vec2<i32>(0, 1))
        - view_position(setup, texel - vec2<i32>(0, 1));
    let estimated = normalized(cross3(right, down));
    return select(estimated, vec4<f32>(0.0 - estimated.x, 0.0 - estimated.y, 0.0 - estimated.z, 0.0), dot3(estimated, centre) > 0.0);
}

@vertex
fn vertex(@builtin(vertex_index) vertex: u32) -> VertexOut {
    let setup = settings[0u];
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
    output.surface = vec2<f32>(x * 0.5 + 0.5, y * setup.vertical + 0.5);
    return output;
}

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let setup = settings[0u];
    let size = vec2<f32>(setup.source_width, setup.source_height);
    let point = input.coverage * size - 0.5;
    let guide = vec2<i32>(i32(floor(point.x + 0.5)), i32(floor(point.y + 0.5)));
    let centre = view_position(setup, guide);
    let guide_depth = -centre.z;
    let guide_normal = view_normal(setup, guide, centre);
    var total = vec4<f32>(0.0);
    var weight = 0.0;
    for (var row = -1; row <= 1; row = row + 1) {
        for (var shift = -1; shift <= 1; shift = shift + 1) {
            let tap = guide + vec2<i32>(shift, row);
            let offset = point - vec2<f32>(f32(tap.x), f32(tap.y));
            let spatial = max(0.0, 1.0 - abs(offset.x) * 0.5) * max(0.0, 1.0 - abs(offset.y) * 0.5);
            let seen = view_position(setup, tap);
            let reached = -seen.z;
            let relative = (reached - guide_depth) / max(guide_depth * UPSAMPLE_DEPTH_SIGMA, 0.0001);
            let ranged = exp(0.0 - relative * relative);
            let facing = pow(max(dot3(view_normal(setup, tap, seen), guide_normal), 0.0), UPSAMPLE_NORMAL_POWER);
            let held = spatial * ranged * facing;
            let clamped_tap = held_texel(setup, tap);
            let colour = textureLoad(source, clamped_tap, 0);
            let marked = textureLoad(cover, clamped_tap, 0).w;
            total += vec4<f32>(colour.x, colour.y, colour.z, marked) * held;
            weight += held;
        }
    }
    let averaged = total / max(weight, 0.000001);
    return vec4<f32>(averaged.x, averaged.y, averaged.z, averaged.w);
}

@group(0) @binding(TEMPORAL_FRAME) var<storage, read> frame: array<Temporal>;
@group(1) @binding(TEMPORAL_SOURCE) var source: texture_2d<f32>;
@group(1) @binding(TEMPORAL_HISTORY) var history: texture_2d<f32>;
@group(1) @binding(TEMPORAL_FILTER) var filtering_sampler: sampler;
@group(2) @binding(TEMPORAL_MOTION) var motion: texture_2d<f32>;
@group(2) @binding(TEMPORAL_PREVIOUS) var previous: texture_2d<f32>;
@group(2) @binding(TEMPORAL_NEAREST) var nearest_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec2<f32>,
};

struct FragmentIn {
    @location(0) coverage: vec2<f32>,
};

struct Reprojection {
    at: vec2<f32>,
    reach: f32,
    surface: bool,
};

struct Range {
    low: vec4<f32>,
    high: vec4<f32>,
};

fn lowest(left: vec4<f32>, right: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        min(left.x, right.x),
        min(left.y, right.y),
        min(left.z, right.z),
        0.0,
    );
}

fn highest(left: vec4<f32>, right: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        max(left.x, right.x),
        max(left.y, right.y),
        max(left.z, right.z),
        0.0,
    );
}

fn reprojected(setup: Temporal, held: vec4<f32>, at: vec2<f32>) -> Reprojection {
    let ndc_x = at.x * 2.0 - 1.0;
    let ndc_y = (at.y - 0.5) / setup.vertical;
    let head = column(
        setup.inverse0,
        setup.inverse1,
        setup.inverse2,
        setup.inverse3,
        vec4<f32>(ndc_x, ndc_y, 0.0, 1.0),
    );
    let tail = column(
        setup.inverse0,
        setup.inverse1,
        setup.inverse2,
        setup.inverse3,
        vec4<f32>(ndc_x, ndc_y, 1.0, 1.0),
    );
    let head_point = vec4<f32>(head.x / head.w, head.y / head.w, head.z / head.w, 1.0);
    let tail_point = vec4<f32>(tail.x / tail.w, tail.y / tail.w, tail.z / tail.w, 1.0);
    let ray = normalized(tail_point - head_point);
    var travel = setup.far;
    if held.w > 0.5 {
        travel = held.z / max(dot3(ray, setup.forward), 0.0001);
    }
    let world = vec4<f32>(
        setup.eye.x + ray.x * travel,
        setup.eye.y + ray.y * travel,
        setup.eye.z + ray.z * travel,
        1.0,
    );
    let previous_clip = column(
        setup.previous0,
        setup.previous1,
        setup.previous2,
        setup.previous3,
        world,
    );
    let inverse = 1.0 / max(previous_clip.w, WORLD_LENGTH_MIN);
    return Reprojection(
        vec2<f32>(
            previous_clip.x * inverse * 0.5 + 0.5,
            previous_clip.y * inverse * setup.vertical + 0.5,
        ),
        (world.x - setup.previous_eye.x) * setup.previous_forward.x
            + (world.y - setup.previous_eye.y) * setup.previous_forward.y
            + (world.z - setup.previous_eye.z) * setup.previous_forward.z,
        previous_clip.w > WORLD_LENGTH_MIN,
    );
}

fn mismatch(setup: Temporal, carried: vec4<f32>, reach: f32) -> f32 {
    let scale = max(reach, setup.near) * setup.tolerance;
    return clamped(abs(carried.z - reach) / scale, 0.0, 1.0);
}

fn searched(setup: Temporal, at: vec2<f32>, reach: f32) -> vec2<f32> {
    let step = vec2<f32>(1.0 / setup.width, 1.0 / setup.height);
    let radius = i32(setup.search);
    var best = at;
    var closest = 1.0;
    for (var row = -radius; row <= radius; row = row + 1) {
        for (var shift = -radius; shift <= radius; shift = shift + 1) {
            let candidate = at + vec2<f32>(f32(shift), f32(row)) * step;
            let carried = textureSample(previous, nearest_sampler, candidate);
            if carried.w < 0.5 {
                continue;
            }
            let error = mismatch(setup, carried, reach);
            if error < closest {
                closest = error;
                best = candidate;
            }
        }
    }
    return best;
}

fn clipped(setup: Temporal, at: vec2<f32>) -> Range {
    let step = vec2<f32>(1.0 / setup.width, 1.0 / setup.height);
    var total = vec4<f32>(0.0);
    var squared = vec4<f32>(0.0);
    var low = vec4<f32>(3.4e38);
    var high = vec4<f32>(-3.4e38);
    for (var row = -1; row <= 1; row = row + 1) {
        for (var shift = -1; shift <= 1; shift = shift + 1) {
            let sample = textureSample(
                source,
                filtering_sampler,
                at + vec2<f32>(f32(shift), f32(row)) * step,
            );
            total += sample;
            squared += sample * sample;
            low = lowest(low, sample);
            high = highest(high, sample);
        }
    }
    let mean = total * (1.0 / 9.0);
    let deviation = sqrt(max(squared * (1.0 / 9.0) - mean * mean, vec4<f32>(0.0)));
    return Range(
        max(mean - deviation * setup.variance, low),
        min(mean + deviation * setup.variance, high),
    );
}

@vertex
fn vertex(@builtin(vertex_index) vertex: u32) -> VertexOut {
    let held = frame[0u];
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
    output.surface = vec2<f32>(x * 0.5 + 0.5, y * held.vertical + 0.5);
    return output;
}

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let setup = frame[0u];
    let at = input.coverage;
    let recorded = textureSample(motion, nearest_sampler, at);
    let sky = recorded.w < 0.5;
    let reprojection = reprojected(setup, recorded, at);
    var history_at = at + vec2<f32>(recorded.x, recorded.y);
    if sky {
        history_at = reprojection.at;
    }
    var carried = textureSample(previous, nearest_sampler, history_at);
    var divergence = mismatch(setup, carried, reprojection.reach);
    if !sky && divergence >= 1.0 {
        history_at = searched(setup, history_at, reprojection.reach);
        carried = textureSample(previous, nearest_sampler, history_at);
        divergence = mismatch(setup, carried, reprojection.reach);
    }
    let inside = history_at.x > 0.0
        && history_at.x < 1.0
        && history_at.y > 0.0
        && history_at.y < 1.0
        && reprojection.surface;
    var valid = inside && divergence < 1.0;
    if sky {
        valid = inside && carried.w < 0.5;
    }
    let travelled = length(vec2<f32>(recorded.x * setup.width, recorded.y * setup.height));
    let chase = clamped(travelled / setup.motion, 0.0, 1.0);
    let convergence = 1.0 - max(select(divergence, 0.0, sky), chase);
    let current = textureSample(source, filtering_sampler, at);
    let held = textureSample(history, filtering_sampler, history_at);
    let range = clipped(setup, at);
    let bounded = vec4<f32>(
        clamped(held.x, range.low.x, range.high.x),
        clamped(held.y, range.low.y, range.high.y),
        clamped(held.z, range.low.z, range.high.z),
        1.0,
    );
    let weight = select(0.0, mix(setup.minimum, setup.maximum, convergence), valid);
    return vec4<f32>(
        bounded.x * weight + current.x * (1.0 - weight),
        bounded.y * weight + current.y * (1.0 - weight),
        bounded.z * weight + current.z * (1.0 - weight),
        1.0,
    );
}

@group(0) @binding(CULL_VIEW) var<storage, read> view: array<View>;
@group(0) @binding(CULL_INSTANCES) var<storage, read> instances: array<Instance>;
@group(0) @binding(CULL_VISIBLE) var<storage, read_write> visible: array<u32>;
@group(0) @binding(CULL_ARGUMENTS) var<storage, read_write> arguments: array<atomic<u32>>;
@group(0) @binding(CULL_HZB) var hzb: texture_2d<f32>;
@group(0) @binding(CULL_FILTER) var hzb_sampler: sampler;
@group(0) @binding(CULL_BASES) var<storage, read> batches: array<Batch>;
@group(0) @binding(CULL_STATS) var<storage, read_write> counted: array<atomic<u32>>;

struct CubeFaces {
    argument_words: u32,
    slot_words: u32,
};

@group(0) @binding(CUBE_CULL_VIEW) var<storage, read> cube_views: array<View>;
@group(0) @binding(CUBE_CULL_INSTANCES) var<storage, read> cube_instances: array<Instance>;
@group(0) @binding(CUBE_CULL_VISIBLE) var<storage, read_write> cube_visible: array<u32>;
@group(0) @binding(CUBE_CULL_ARGUMENTS) var<storage, read_write> cube_arguments: array<atomic<u32>>;
@group(0) @binding(CUBE_CULL_BASES) var<storage, read> cube_batches: array<Batch>;
@group(0) @binding(CUBE_CULL_STATS) var<storage, read_write> cube_counted: array<atomic<u32>>;
@group(0) @binding(CUBE_CULL_LAYOUT) var<storage, read> cube_layout: CubeFaces;

fn inside(plane: vec4<f32>, sphere: vec4<f32>) -> bool {
    return plane.x * sphere.x + plane.y * sphere.y + plane.z * sphere.z + plane.w > -sphere.w;
}

fn framed(held: View, bounds: vec4<f32>) -> bool {
    return inside(held.plane0, bounds)
        && inside(held.plane1, bounds)
        && inside(held.plane2, bounds)
        && inside(held.plane3, bounds)
        && inside(held.plane4, bounds)
        && inside(held.plane5, bounds);
}

fn occluder_radius(held: View) -> f32 {
    return (1.0 / held.clip0.x) * SHADOW_OCCLUDER_FRACTION;
}

fn emit(batch: u32, index: u32) {
    let slot = atomicAdd(&arguments[batch * ARGUMENT_WORDS + 1u], 1u);
    if slot == 0u {
        atomicStore(&arguments[batch * ARGUMENT_WORDS], batches[batch].index_count);
        atomicStore(&arguments[batch * ARGUMENT_WORDS + 4u], batches[batch].base);
        atomicAdd(&counted[0], 1u);
    }
    atomicAdd(&counted[1], 1u);
    atomicAdd(&counted[2], batches[batch].index_count / 3u);
    visible[batches[batch].base + slot] = index;
}

fn occluded(held: View, center: vec3<f32>, radius: f32) -> bool {
    if held.hzb_levels == 0u {
        return false;
    }
    var low = vec2<f32>(1.0, 1.0);
    var high = vec2<f32>(0.0, 0.0);
    var nearest = 1.0;
    var farthest = 0.0;
    for (var corner = 0u; corner < 8u; corner = corner + 1u) {
        let offset = vec3<f32>(
            select(-radius, radius, (corner & 1u) != 0u),
            select(-radius, radius, (corner & 2u) != 0u),
            select(-radius, radius, (corner & 4u) != 0u),
        );
        let local = vec4<f32>(center.x + offset.x, center.y + offset.y, center.z + offset.z, 1.0);
        let clip = column(held.clip0, held.clip1, held.clip2, held.clip3, local);
        if clip.w <= 0.0 {
            return false;
        }
        let inverse = 1.0 / clip.w;
        let at = vec2<f32>(
            clip.x * inverse * 0.5 + 0.5,
            clip.y * inverse * held.vertical + 0.5,
        );
        low = min(low, at);
        high = max(high, at);
        nearest = min(nearest, clip.z * inverse);
        farthest = max(farthest, clip.z * inverse);
    }
    if nearest < 0.0
        || farthest > 1.0
        || low.x < 0.0
        || low.y < 0.0
        || high.x > 1.0
        || high.y > 1.0
    {
        return false;
    }
    let base = vec2<f32>(
        floor((held.view_width + f32(HZB_SCALE) - 1.0) / f32(HZB_SCALE)),
        floor((held.view_height + f32(HZB_SCALE) - 1.0) / f32(HZB_SCALE)),
    );
    let pad = vec2<f32>(2.0 / held.view_width, 2.0 / held.view_height);
    let first = max(low - pad, vec2<f32>(0.0, 0.0));
    let last = min(high + pad, vec2<f32>(1.0, 1.0));
    let low_at = first * base;
    let high_at = last * base;
    var level = 0u;
    var factor = 1.0;
    var extent = max(high_at.x - low_at.x, high_at.y - low_at.y);
    while extent > f32(HZB_SCALE) && level + 1u < held.hzb_levels {
        extent = extent * 0.5;
        factor = factor * 2.0;
        level = level + 1u;
    }
    let chosen = vec2<f32>(
        max(floor(base.x / factor), 1.0),
        max(floor(base.y / factor), 1.0),
    );
    let first_x = min(max(floor(low_at.x / factor), 0.0), chosen.x - 1.0);
    let last_x = min(floor(high_at.x / factor), chosen.x - 1.0);
    let first_y = min(max(floor(low_at.y / factor), 0.0), chosen.y - 1.0);
    let last_y = min(floor(high_at.y / factor), chosen.y - 1.0);
    var deepest = 0.0;
    for (var y = u32(first_y); y < u32(last_y) + 1u; y = y + 1u) {
        for (var x = u32(first_x); x < u32(last_x) + 1u; x = x + 1u) {
            let at = vec2<f32>((f32(x) + 0.5) / chosen.x, (f32(y) + 0.5) / chosen.y);
            deepest = max(deepest, textureSampleLevel(hzb, hzb_sampler, at, f32(level)).x);
        }
    }
    return deepest < nearest;
}

@compute @workgroup_size(WORKGROUP)
fn cube(@builtin(global_invocation_id) global: vec3<u32>) {
    let index = global.x;
    let held = cube_views[0u];
    if index >= held.instances {
        return;
    }
    let instance = cube_instances[index];
    let bounds = instance.bounds;
    let batch = instance.batch;
    for (var face = 0u; face < CUBE_FACES; face = face + 1u) {
        let side = cube_views[face];
        if !framed(side, bounds) {
            continue;
        }
        let argument = face * cube_layout.argument_words + batch * ARGUMENT_WORDS;
        let slot = atomicAdd(&cube_arguments[argument + 1u], 1u);
        if slot == 0u {
            atomicStore(&cube_arguments[argument], cube_batches[batch].index_count);
            atomicStore(&cube_arguments[argument + 4u], cube_batches[batch].base);
            atomicAdd(&cube_counted[0], 1u);
        }
        atomicAdd(&cube_counted[1], 1u);
        atomicAdd(&cube_counted[2], cube_batches[batch].index_count / 3u);
        cube_visible[face * cube_layout.slot_words + cube_batches[batch].base + slot] = index;
    }
}

@compute @workgroup_size(WORKGROUP)
fn compute(@builtin(global_invocation_id) global: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index >= held.instances {
        return;
    }
    let instance = instances[index];
    let bounds = instance.bounds;
    if !framed(held, bounds) {
        return;
    }
    if occluded(held, bounds.xyz, bounds.w) {
        return;
    }
    emit(instance.batch, index);
}

@compute @workgroup_size(WORKGROUP)
fn shadow_occluder(@builtin(global_invocation_id) global: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index >= held.instances {
        return;
    }
    let instance = instances[index];
    let bounds = instance.bounds;
    if bounds.w < occluder_radius(held) {
        return;
    }
    if !framed(held, bounds) {
        return;
    }
    emit(instance.batch, index);
}

@compute @workgroup_size(WORKGROUP)
fn shadow_remainder(@builtin(global_invocation_id) global: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index >= held.instances {
        return;
    }
    let instance = instances[index];
    let bounds = instance.bounds;
    if bounds.w >= occluder_radius(held) {
        return;
    }
    if !framed(held, bounds) {
        return;
    }
    if occluded(held, bounds.xyz, bounds.w) {
        return;
    }
    emit(instance.batch, index);
}
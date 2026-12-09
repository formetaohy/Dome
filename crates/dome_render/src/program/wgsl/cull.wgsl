@group(0) @binding(CULL_VIEW) var<storage, read> view: array<View>;
@group(0) @binding(CULL_INSTANCES) var<storage, read> instances: array<Instance>;
@group(0) @binding(CULL_VISIBLE) var<storage, read_write> visible: array<u32>;
@group(0) @binding(CULL_ARGUMENTS) var<storage, read_write> arguments: array<atomic<u32>>;
@group(0) @binding(CULL_HZB) var hzb: texture_2d<f32>;
@group(0) @binding(CULL_FILTER) var hzb_sampler: sampler;
@group(0) @binding(CULL_BASES) var<storage, read> batches: array<Batch>;
@group(0) @binding(CULL_STATS) var<storage, read_write> counted: array<atomic<u32>>;

fn inside(plane: vec4<f32>, sphere: vec4<f32>) -> bool {
    return plane.x * sphere.x + plane.y * sphere.y + plane.z * sphere.z + plane.w > -sphere.w;
}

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
        if !(inside(side.plane0, bounds)
            && inside(side.plane1, bounds)
            && inside(side.plane2, bounds)
            && inside(side.plane3, bounds)
            && inside(side.plane4, bounds)
            && inside(side.plane5, bounds))
        {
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
    if index < held.instances {
        let instance = instances[index];
        let bounds = instance.bounds;
        if inside(held.plane0, bounds)
            && inside(held.plane1, bounds)
            && inside(held.plane2, bounds)
            && inside(held.plane3, bounds)
            && inside(held.plane4, bounds)
            && inside(held.plane5, bounds)
        {
            var occluded = false;
            if held.hzb_levels > 0u {
                let relative = vec4<f32>(
                    bounds.x - held.eye.x,
                    bounds.y - held.eye.y,
                    bounds.z - held.eye.z,
                    0.0,
                );
                let reach = relative.x * held.forward.x
                    + relative.y * held.forward.y
                    + relative.z * held.forward.z;
                let nearest = reach - bounds.w;
                if nearest > held.near && reach < held.far {
                    let center = vec4<f32>(bounds.x, bounds.y, bounds.z, 1.0);
                    let clip = column(held.clip0, held.clip1, held.clip2, held.clip3, center);
                    if clip.w > 0.0 {
                        let inverse = 1.0 / clip.w;
                        let middle = vec2<f32>(
                            clip.x * inverse * 0.5 + 0.5,
                            clip.y * inverse * held.vertical + 0.5,
                        );
                        let half_y = bounds.w / (nearest * held.tan_vertical) * 0.5;
                        let half_x = half_y / held.aspect;
                        let pad = vec2<f32>(2.0 / held.view_width, 2.0 / held.view_height);
                        let low = vec2<f32>(middle.x - half_x - pad.x, middle.y - half_y - pad.y);
                        let high = vec2<f32>(middle.x + half_x + pad.x, middle.y + half_y + pad.y);
                        if low.x >= 0.0 && high.x <= 1.0 && low.y >= 0.0 && high.y <= 1.0 {
                            let base = vec2<f32>(
                                floor((held.view_width + f32(HZB_SCALE) - 1.0) / f32(HZB_SCALE)),
                                floor((held.view_height + f32(HZB_SCALE) - 1.0) / f32(HZB_SCALE)),
                            );
                            let low_x = low.x * base.x;
                            let low_y = low.y * base.y;
                            let high_x = high.x * base.x;
                            let high_y = high.y * base.y;
                            var level = 0u;
                            var factor = 1.0;
                            var extent = max(high_x - low_x, high_y - low_y);
                            while extent > f32(HZB_SCALE) && level + 1u < held.hzb_levels {
                                extent = extent * 0.5;
                                factor = factor * 2.0;
                                level = level + 1u;
                            }
                            let chosen = vec2<f32>(
                                max(floor(base.x / factor), 1.0),
                                max(floor(base.y / factor), 1.0),
                            );
                            let first_x = min(
                                max(floor(low_x / factor), 0.0),
                                chosen.x - 1.0,
                            );
                            let last_x = min(floor(high_x / factor), chosen.x - 1.0);
                            let first_y = min(
                                max(floor(low_y / factor), 0.0),
                                chosen.y - 1.0,
                            );
                            let last_y = min(floor(high_y / factor), chosen.y - 1.0);
                            var deepest = 0.0;
                            for (var y = u32(first_y); y < u32(last_y) + 1u; y = y + 1u) {
                                for (var x = u32(first_x); x < u32(last_x) + 1u; x = x + 1u) {
                                    let at = vec2<f32>(
                                        (f32(x) + 0.5) / chosen.x,
                                        (f32(y) + 0.5) / chosen.y,
                                    );
                                    deepest = max(
                                        deepest,
                                        textureSampleLevel(hzb, hzb_sampler, at, f32(level)).x,
                                    );
                                }
                            }
                            let near_z = held.far * (nearest - held.near)
                                / (nearest * (held.far - held.near));
                            occluded = deepest < near_z;
                        }
                    }
                }
            }
            if !occluded {
                let batch = instance.batch;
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
        }
    }
}

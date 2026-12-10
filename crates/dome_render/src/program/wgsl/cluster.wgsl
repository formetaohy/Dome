@group(0) @binding(CLUSTER_VIEW) var<storage, read> view: array<View>;
@group(0) @binding(CLUSTER_POINTS) var<storage, read> points: array<u32>;
@group(0) @binding(CLUSTER_GRID) var<storage, read_write> clusters: array<atomic<u32>>;
@group(0) @binding(CLUSTER_STATS) var<storage, read_write> counted: array<atomic<u32>>;

@compute @workgroup_size(WORKGROUP)
fn compute(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let held = view[0u];
    let tiles = held.cluster_x * held.cluster_y;
    if tiles == 0u || held.point_lights == 0u {
        return;
    }
    let tile = group.x;
    let slice = group.y;
    if tile >= tiles || slice >= LIGHT_SLICES {
        return;
    }
    let tile_x = tile % held.cluster_x;
    let tile_y = tile / held.cluster_x;
    let index = (slice * held.cluster_y + tile_y) * held.cluster_x + tile_x;
    let cluster_base = index * LIGHT_STRIDE;
    if lid == 0u {
        atomicAdd(&counted[CLUSTER_TILES], 1u);
    }
    let low_x = f32(tile_x) * f32(LIGHT_TILE);
    let high_x = low_x + f32(LIGHT_TILE);
    let low_y = f32(tile_y) * f32(LIGHT_TILE);
    let high_y = low_y + f32(LIGHT_TILE);
    let ratio = held.far / held.near;
    let slice_near = held.near * pow(ratio, f32(slice) / f32(LIGHT_SLICES));
    let slice_far = held.near * pow(ratio, f32(slice + 1u) / f32(LIGHT_SLICES));
    for (var light = lid; light < held.point_lights; light = light + WORKGROUP) {
        let at = light * POINT_LIGHT_WORDS;
        let point_x = bitcast<f32>(points[at]);
        let point_y = bitcast<f32>(points[at + 1u]);
        let point_z = bitcast<f32>(points[at + 2u]);
        let point_range = bitcast<f32>(points[at + 3u]);
        let relative = vec4<f32>(
            point_x - held.eye.x,
            point_y - held.eye.y,
            point_z - held.eye.z,
            0.0,
        );
        let reach = relative.x * held.forward.x
            + relative.y * held.forward.y
            + relative.z * held.forward.z;
        let nearest = reach - point_range;
        let deepest = reach + point_range;
        if deepest >= slice_near && nearest <= slice_far {
            var covers = nearest <= held.near;
            if !covers {
                let center = vec4<f32>(point_x, point_y, point_z, 1.0);
                let clip = column(held.clip0, held.clip1, held.clip2, held.clip3, center);
                if clip.w > 0.0 {
                    let inverse = 1.0 / clip.w;
                    let middle = vec2<f32>(
                        clip.x * inverse * 0.5 + 0.5,
                        clip.y * inverse * held.vertical + 0.5,
                    );
                    let half_y = point_range / (nearest * held.tan_vertical) * 0.5;
                    let half_x = half_y / held.aspect;
                    let pad = vec2<f32>(1.0 / held.view_width, 1.0 / held.view_height);
                    let low = vec2<f32>(middle.x - half_x - pad.x, middle.y - half_y - pad.y);
                    let high = vec2<f32>(middle.x + half_x + pad.x, middle.y + half_y + pad.y);
                    covers = high.x * held.view_width >= low_x
                        && low.x * held.view_width <= high_x
                        && high.y * held.view_height >= low_y
                        && low.y * held.view_height <= high_y;
                } else {
                    covers = true;
                }
            }
            if covers {
                place(cluster_base, light);
            }
        }
    }
}

fn place(cluster_base: u32, light: u32) {
    let slot = atomicAdd(&clusters[cluster_base + LIGHT_PRIMARY_WORD], 1u);
    if slot < LIGHT_CAPACITY {
        atomicStore(&clusters[cluster_base + LIGHT_PRIMARY_LIST + slot], light);
        atomicAdd(&counted[CLUSTER_PRIMARY_LIGHTS], 1u);
        return;
    }
    let over = atomicAdd(&clusters[cluster_base + LIGHT_OVERFLOW_WORD], 1u);
    if over < LIGHT_OVERFLOW_CAPACITY {
        atomicStore(&clusters[cluster_base + LIGHT_OVERFLOW_LIST + over], light);
        atomicAdd(&counted[CLUSTER_OVERFLOW_LIGHTS], 1u);
        return;
    }
    atomicAdd(&counted[CLUSTER_DROPPED_LIGHTS], 1u);
}
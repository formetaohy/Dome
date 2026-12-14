@group(0) @binding(CULL_VIEW) var<storage, read> view: array<View>;
@group(0) @binding(CULL_INSTANCES) var<storage, read> instances: array<Instance>;
@group(0) @binding(CULL_VISIBLE) var<storage, read_write> visible: array<u32>;
@group(0) @binding(CULL_ARGUMENTS) var<storage, read_write> arguments: array<atomic<u32>>;
@group(0) @binding(CULL_BASES) var<storage, read> batches: array<Batch>;
@group(0) @binding(CULL_STATS) var<storage, read_write> counted: array<atomic<u32>>;
@group(0) @binding(CULL_HZB) var hzb: texture_2d<f32>;
@group(0) @binding(CULL_FILTER) var hzb_sampler: sampler;
@group(0) @binding(CULL_LOD) var<storage, read_write> lod_state: array<atomic<u32>>;
@group(0) @binding(CULL_PALETTE) var<storage, read> palette: array<Joint>;
@group(0) @binding(CULL_LOD_COUNTS) var<storage, read_write> lod_counts: array<atomic<u32>>;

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
    return held.occluder;
}

var<workgroup> emitted_instances: atomic<u32>;
var<workgroup> emitted_triangles: atomic<u32>;

fn flush(local: u32) {
    workgroupBarrier();
    if local == 0u {
        let instances = atomicLoad(&emitted_instances);
        if instances > 0u {
            atomicAdd(&counted[1], instances);
            atomicAdd(&counted[2], atomicLoad(&emitted_triangles));
        }
    }
}

fn emit(batch: u32, index: u32) {
    let held = batches[batch];
    let at = held.position * ARGUMENT_WORDS;
    let slot = atomicAdd(&arguments[at + 1u], 1u);
    if slot == 0u {
        atomicStore(&arguments[at], held.index_count);
        atomicStore(&arguments[at + 2u], held.first_index);
        atomicStore(&arguments[at + 3u], held.base_vertex);
        atomicStore(&arguments[at + 4u], held.base);
        atomicAdd(&counted[0], 1u);
    }
    atomicAdd(&emitted_instances, 1u);
    atomicAdd(&emitted_triangles, held.index_count / 3u);
    visible[held.base + slot] = index;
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

fn cross3(left: vec3<f32>, right: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        left.y * right.z - left.z * right.y,
        left.z * right.x - left.x * right.z,
        left.x * right.y - left.y * right.x,
    );
}

fn normal_matrix(instance: Instance) -> mat3x3<f32> {
    let a = instance.model0.xyz;
    let b = instance.model1.xyz;
    let c = instance.model2.xyz;
    let det = dot(a, cross3(b, c));
    let product = length(a) * length(b) * length(c);
    if abs(det) <= product * 0.000000001 {
        return mat3x3<f32>(a, b, c);
    }
    let scale = 1.0 / det;
    return mat3x3<f32>(cross3(b, c) * scale, cross3(c, a) * scale, cross3(a, b) * scale);
}

fn world_point(instance: Instance, local: vec3<f32>) -> vec3<f32> {
    let placed = instance.model0 * local.x + instance.model1 * local.y + instance.model2 * local.z + instance.model3;
    return placed.xyz;
}

fn max_scale(instance: Instance) -> f32 {
    return max(
        length(instance.model0.xyz),
        max(length(instance.model1.xyz), length(instance.model2.xyz)),
    );
}

fn cone_visible(held: View, center: vec3<f32>, radius: f32, record: Batch, normals: mat3x3<f32>) -> bool {
    if record.cone.w >= 2.0 {
        return true;
    }
    let axis = normals * record.cone.xyz;
    let axis_length = length(axis);
    if axis_length < WORLD_LENGTH_MIN {
        return true;
    }
    let to_eye = held.eye.xyz - center;
    let distance = length(to_eye);
    if distance < WORLD_LENGTH_MIN {
        return true;
    }
    let facing = dot(axis / axis_length, to_eye / distance);
    return facing > -(record.cone.w + radius / distance);
}

fn joint_at(record: Batch, at: u32) -> u32 {
    if at < 4u {
        return record.skin_joints_lo[at];
    }
    return record.skin_joints_hi[at - 4u];
}

fn joint_scale(joint: Joint) -> f32 {
    return max(
        max(length(joint.col0.xyz), length(joint.col1.xyz)),
        length(joint.col2.xyz),
    );
}

fn joint_point(joint: Joint, point: vec4<f32>) -> vec4<f32> {
    return joint.col0 * point.x + joint.col1 * point.y + joint.col2 * point.z + joint.col3 * point.w;
}

fn posed_sphere(held: View, instance: Instance, record: Batch) -> vec4<f32> {
    let at = instance.palette + held.palette_base;
    let center = record.bounds.xyz;
    let radius = record.bounds.w;
    let main = palette[at + joint_at(record, 0u)];
    let main_center = joint_point(main, vec4<f32>(center, 1.0));
    let main_scale = joint_scale(main);
    var deviation = 0.0;
    for (var k = 1u; k < record.skin_count; k = k + 1u) {
        let joint = palette[at + joint_at(record, k)];
        let posed = joint_point(joint, vec4<f32>(center, 1.0));
        deviation = max(
            deviation,
            length(posed.xyz - main_center.xyz) + radius * (joint_scale(joint) + main_scale),
        );
    }
    return vec4<f32>(main_center.xyz, radius * main_scale + deviation);
}

fn cluster_visible_plain(held: View, instance: Instance, record: Batch, normals: mat3x3<f32>) -> bool {
    if instance.joints != 0u {
        if record.skin_count == 0u || record.skin_count > 8u {
            return framed(held, instance.bounds);
        }
        return framed(held, posed_sphere(held, instance, record));
    }
    let center = world_point(instance, record.bounds.xyz);
    let radius = record.bounds.w * max_scale(instance);
    if !framed(held, vec4<f32>(center, radius)) {
        return false;
    }
    return cone_visible(held, center, radius, record, normals);
}

fn cluster_visible_occluded(held: View, instance: Instance, record: Batch, normals: mat3x3<f32>) -> bool {
    if instance.joints != 0u {
        if record.skin_count == 0u || record.skin_count > 8u {
            return framed(held, instance.bounds);
        }
        let sphere = posed_sphere(held, instance, record);
        return framed(held, sphere) && !occluded(held, sphere.xyz, sphere.w);
    }
    let center = world_point(instance, record.bounds.xyz);
    let radius = record.bounds.w * max_scale(instance);
    if !framed(held, vec4<f32>(center, radius)) {
        return false;
    }
    if occluded(held, center, radius) {
        return false;
    }
    return cone_visible(held, center, radius, record, normals);
}

fn level_pixels(level: u32, instance: Instance, held: View, distance: f32) -> f32 {
    return instance.lod_errors[level] * max_scale(instance) * held.view_height
        / (2.0 * distance * held.tan_vertical);
}

fn select_lod(index: u32, instance: Instance, held: View, update_state: bool) -> u32 {
    if held.tan_vertical <= 0.0 || held.view_height <= 0.0 {
        return 0u;
    }
    let distance = length(held.eye.xyz - instance.bounds.xyz);
    if distance < LOD_MIN_DISTANCE {
        return 0u;
    }
    let enter_pixels = select(LOD_ENTER_PIXELS, LOD_SKIN_ENTER_PIXELS, instance.joints > 0u);
    let exit_pixels = select(LOD_EXIT_PIXELS, LOD_SKIN_EXIT_PIXELS, instance.joints > 0u);
    var desired = 0u;
    for (var level = 1u; level < 4u; level = level + 1u) {
        if instance.lod_batches[level] != 0u
            && level_pixels(level, instance, held, distance) < enter_pixels
        {
            desired = level;
        }
    }
    let current = min(atomicLoad(&lod_state[index]), 3u);
    var next = current;
    if desired > current {
        next = desired;
    } else if desired < current
        && level_pixels(current, instance, held, distance) >= exit_pixels
    {
        next = current - 1u;
    }
    if (update_state) {
        atomicStore(&lod_state[index], next);
    }
    return next;
}

fn emit_chain_plain(index: u32, instance: Instance, held: View, normals: mat3x3<f32>) {
    var current = instance.batch;
    loop {
        let record = batches[current];
        if cluster_visible_plain(held, instance, record, normals) {
            emit(current, index);
        }
        if record.next == current {
            break;
        }
        current = record.next;
    }
}

fn emit_chain_occluded(index: u32, instance: Instance, held: View, normals: mat3x3<f32>) {
    var current = instance.batch;
    loop {
        let record = batches[current];
        if cluster_visible_occluded(held, instance, record, normals) {
            emit(current, index);
        }
        if record.next == current {
            break;
        }
        current = record.next;
    }
}

fn emit_clusters(index: u32, instance: Instance, held: View) {
    emit_chain_plain(index, instance, held, normal_matrix(instance));
}

fn emit_clusters_occluded(index: u32, instance: Instance, held: View) {
    emit_chain_occluded(index, instance, held, normal_matrix(instance));
}

fn emit_clusters_lod(index: u32, instance: Instance, held: View, count_lod: bool, update_state: bool) {
    let level = select_lod(index, instance, held, update_state);
    if count_lod {
        atomicAdd(&lod_counts[level], 1u);
    }
    var head = instance.lod_batches[level];
    let normals = normal_matrix(instance);
    var current = head;
    loop {
        let record = batches[current];
        if cluster_visible_occluded(held, instance, record, normals) {
            emit(current, index);
        }
        if record.next == current {
            break;
        }
        current = record.next;
    }
}

@compute @workgroup_size(WORKGROUP)
fn compute(@builtin(global_invocation_id) global: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index < held.instances {
        let instance = instances[index];
        let bounds = instance.bounds;
        if framed(held, bounds) && !occluded(held, bounds.xyz, bounds.w) {
            emit_clusters_lod(index, instance, held, true, true);
        }
    }
    flush(local.x);
}

@compute @workgroup_size(WORKGROUP)
fn depth(@builtin(global_invocation_id) global: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index < held.instances {
        let instance = instances[index];
        if instance.blended == 0u {
            let bounds = instance.bounds;
            if framed(held, bounds) && !occluded(held, bounds.xyz, bounds.w) {
                emit_clusters_lod(index, instance, held, false, false);
            }
        }
    }
    flush(local.x);
}

@compute @workgroup_size(WORKGROUP)
fn captured(@builtin(global_invocation_id) global: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index < held.instances {
        let instance = instances[index];
        let bounds = instance.bounds;
        if framed(held, bounds) && !occluded(held, bounds.xyz, bounds.w) {
            emit_clusters_lod(index, instance, held, false, false);
        }
    }
    flush(local.x);
}

@compute @workgroup_size(WORKGROUP)
fn shadow_occluder(@builtin(global_invocation_id) global: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index < held.instances {
        let instance = instances[index];
        if instance.blended == 0u {
            let bounds = instance.bounds;
            if bounds.w >= occluder_radius(held) && framed(held, bounds) {
                emit_clusters(index, instance, held);
            }
        }
    }
    flush(local.x);
}

@compute @workgroup_size(WORKGROUP)
fn shadow_remainder(@builtin(global_invocation_id) global: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    let index = global.x;
    let held = view[0u];
    if index < held.instances {
        let instance = instances[index];
        if instance.blended == 0u {
            let bounds = instance.bounds;
            if bounds.w < occluder_radius(held)
                && framed(held, bounds)
                && !occluded(held, bounds.xyz, bounds.w) {
                emit_clusters_occluded(index, instance, held);
            }
        }
    }
    flush(local.x);
}
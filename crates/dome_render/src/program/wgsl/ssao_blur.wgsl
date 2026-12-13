struct Ssao {
    inverse0: vec4<f32>,
    inverse1: vec4<f32>,
    inverse2: vec4<f32>,
    inverse3: vec4<f32>,
    clip0: vec4<f32>,
    clip1: vec4<f32>,
    clip2: vec4<f32>,
    clip3: vec4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
};

@group(0) @binding(SSAO_FRAME) var<storage, read> frame: Ssao;
@group(0) @binding(SSAO_DEPTH) var depth: texture_depth_2d;
@group(0) @binding(SSAO_SOURCE) var source: texture_2d<f32>;
@group(0) @binding(SSAO_DEST) var dest: texture_storage_2d<rgba16float, write>;

fn view_z(at: vec2<i32>) -> f32 {
    let size = vec2<f32>(frame.params.z, frame.params.w);
    let uv = (vec2<f32>(at) + vec2<f32>(0.5)) / size;
    let sampled = textureLoad(depth, at, 0);
    let clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, sampled * 2.0 - 1.0, 1.0);
    let w = frame.inverse0.w * clip.x + frame.inverse1.w * clip.y
        + frame.inverse2.w * clip.z + frame.inverse3.w * clip.w;
    let z = frame.inverse0.z * clip.x + frame.inverse1.z * clip.y
        + frame.inverse2.z * clip.z + frame.inverse3.z;
    return z / max(w, 0.000001) - frame.eye.z;
}

@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) global: vec3<u32>) {
    let size = textureDimensions(source);
    let at = vec2<i32>(i32(global.x), i32(global.y));
    if at.x >= i32(size.x) || at.y >= i32(size.y) {
        return;
    }
    let center_depth = textureLoad(depth, at * 2, 0);
    if center_depth >= 0.999999 {
        textureStore(dest, at, vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let center_z = view_z(at * 2);
    let sigma = 0.02 + 0.08 * abs(center_z);
    var sum = textureLoad(source, at, 0).x;
    var weight = 1.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            if dx == 0 && dy == 0 {
                continue;
            }
            let neighbor = at + vec2<i32>(dx, dy);
            if neighbor.x < 0 || neighbor.y < 0 || neighbor.x >= i32(size.x) || neighbor.y >= i32(size.y) {
                continue;
            }
            let neighbor_z = view_z(neighbor * 2);
            let depth_weight = exp(-abs(neighbor_z - center_z) / sigma);
            let spatial = 1.0 / (1.0 + f32(dx * dx + dy * dy));
            let held = spatial * depth_weight;
            sum += textureLoad(source, neighbor, 0).x * held;
            weight += held;
        }
    }
    textureStore(dest, at, vec4<f32>(sum / weight, 0.0, 0.0, 0.0));
}

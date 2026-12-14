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
    frame: vec4<u32>,
};

@group(0) @binding(SSAO_FRAME) var<storage, read> frame: Ssao;
@group(0) @binding(SSAO_DEPTH) var depth: texture_depth_2d;
@group(0) @binding(SSAO_BLUR_SOURCE) var source: texture_2d<f32>;

fn view_z(at: vec2<i32>) -> f32 {
    let size = vec2<f32>(frame.params.z, frame.params.w);
    let uv = (vec2<f32>(at) + vec2<f32>(0.5)) / size;
    let sampled = textureLoad(depth, at, 0);
    let clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, sampled * 2.0 - 1.0, 1.0);
    let w = frame.inverse0.w * clip.x + frame.inverse1.w * clip.y
        + frame.inverse2.w * clip.z + frame.inverse3.w * clip.w;
    let z = frame.inverse0.z * clip.x + frame.inverse1.z * clip.y
        + frame.inverse2.z * clip.z + frame.inverse3.z;
    return z / max(w, WORLD_LENGTH_MIN) - frame.eye.z;
}

struct VertexOut {
    @builtin(position) position: vec4<f32>,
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
    output.position = vec4<f32>(x, y, 0.0, 1.0);
    return output;
}

@fragment
fn fragment(input: VertexOut) -> @location(0) vec4<f32> {
    let size = textureDimensions(source);
    let at = vec2<i32>(input.position.xy);
    if textureLoad(depth, at * 2, 0) >= 0.999999 {
        return vec4<f32>(1.0, 0.0, 0.0, 0.0);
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
    return vec4<f32>(sum / weight, 0.0, 0.0, 0.0);
}

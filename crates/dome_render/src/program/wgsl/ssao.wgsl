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
@group(0) @binding(SSAO_DEST) var dest: texture_storage_2d<rgba16float, write>;

fn view_position(at: vec2<i32>) -> vec3<f32> {
    let size = vec2<f32>(frame.params.z, frame.params.w);
    let uv = (vec2<f32>(at) + vec2<f32>(0.5)) / size;
    let depth = textureLoad(depth, at, 0);
    let clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth * 2.0 - 1.0, 1.0);
    let world = frame.inverse0 * clip.x + frame.inverse1 * clip.y
        + frame.inverse2 * clip.z + frame.inverse3 * clip.w;
    return (world.xyz / max(world.w, WORLD_LENGTH_MIN)) - frame.eye.xyz;
}

fn kernel_at(index: u32) -> vec3<f32> {
    switch index {
        case 0u: { return normalize(vec3<f32>(1.0, 1.0, 1.0)); }
        case 1u: { return normalize(vec3<f32>(-1.0, 1.0, 1.0)); }
        case 2u: { return normalize(vec3<f32>(1.0, -1.0, 1.0)); }
        case 3u: { return normalize(vec3<f32>(-1.0, -1.0, 1.0)); }
        case 4u: { return normalize(vec3<f32>(1.0, 0.5, 0.75)); }
        case 5u: { return normalize(vec3<f32>(-0.5, 1.0, 0.75)); }
        case 6u: { return normalize(vec3<f32>(0.5, -1.0, 0.75)); }
        case 7u: { return normalize(vec3<f32>(-1.0, -0.5, 0.75)); }
        case 8u: { return normalize(vec3<f32>(0.75, 0.25, 1.0)); }
        case 9u: { return normalize(vec3<f32>(-0.25, 0.75, 1.0)); }
        case 10u: { return normalize(vec3<f32>(0.25, -0.75, 1.0)); }
        case 11u: { return normalize(vec3<f32>(-0.75, -0.25, 1.0)); }
        case 12u: { return normalize(vec3<f32>(0.6, 0.6, 0.4)); }
        case 13u: { return normalize(vec3<f32>(-0.6, 0.6, 0.4)); }
        case 14u: { return normalize(vec3<f32>(0.6, -0.6, 0.4)); }
        default: { return normalize(vec3<f32>(-0.6, -0.6, 0.4)); }
    }
}

@compute @workgroup_size(8, 8)
fn occlusion(@builtin(global_invocation_id) global: vec3<u32>) {
    let size = textureDimensions(depth);
    let at = vec2<i32>(i32(global.x) * 2, i32(global.y) * 2);
    if at.x >= i32(size.x) || at.y >= i32(size.y) {
        return;
    }
    let center_depth = textureLoad(depth, at, 0);
    if center_depth >= 0.999999 {
        textureStore(dest, vec2<i32>(global.xy), vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let position = view_position(at);
    let right = view_position(at + vec2<i32>(1, 0)) - position;
    let down = view_position(at + vec2<i32>(0, 1)) - position;
    var normal = normalize(cross(down, right));
    let view_dir = normalize(position);
    if dot(normal, view_dir) > 0.0 {
        normal = -normal;
    }
    let tangent = normalize(normal - view_dir * dot(normal, view_dir));
    let bitangent = cross(view_dir, tangent);
    let radius = clamp(-position.z * 0.06, 0.05, 1.2);
    let hash = fract(sin(dot(vec2<f32>(at), vec2<f32>(127.1, 311.7))) * 43758.5453);
    let frame_angle = fract(f32(frame.frame.x) * SSAO_ROTATION_STEP) * 6.2831853;
    let rotation = hash * 6.2831853 + frame_angle;
    let rot_cos = cos(rotation);
    let rot_sin = sin(rotation);
    var occluded = 0.0;
    for (var k = 0u; k < 16u; k = k + 1u) {
        let base_dir = kernel_at(k);
        let dir = vec3<f32>(
            base_dir.x * rot_cos - base_dir.y * rot_sin,
            base_dir.x * rot_sin + base_dir.y * rot_cos,
            base_dir.z,
        );
        let sway = 0.35 + 0.65 * (f32(k) + 0.5) / 16.0;
        let offset = (tangent * dir.x + bitangent * dir.y + normal * dir.z) * radius * sway;
        let sample_pos = position + offset;
        let clip = frame.clip0 * sample_pos.x + frame.clip1 * sample_pos.y
            + frame.clip2 * sample_pos.z + frame.clip3;
        if clip.w <= WORLD_LENGTH_MIN {
            continue;
        }
        let inverse_w = 1.0 / clip.w;
        let sample_uv = vec2<f32>(
            clip.x * inverse_w * 0.5 + 0.5,
            0.5 - clip.y * inverse_w * 0.5,
        );
        if sample_uv.x < 0.0 || sample_uv.x > 1.0 || sample_uv.y < 0.0 || sample_uv.y > 1.0 {
            continue;
        }
        let sample_at = vec2<i32>(sample_uv * vec2<f32>(size));
        let sample_depth = textureLoad(depth, sample_at, 0);
        let sample_clip = vec4<f32>(
            sample_uv.x * 2.0 - 1.0,
            1.0 - sample_uv.y * 2.0,
            sample_depth * 2.0 - 1.0,
            1.0,
        );
        let sample_w = frame.inverse0.w * sample_clip.x + frame.inverse1.w * sample_clip.y
            + frame.inverse2.w * sample_clip.z + frame.inverse3.w * sample_clip.w;
        let sample_z = (frame.inverse0.z * sample_clip.x + frame.inverse1.z * sample_clip.y
            + frame.inverse2.z * sample_clip.z + frame.inverse3.z)
            / max(sample_w, WORLD_LENGTH_MIN) - frame.eye.z;
        let range_check = smoothstep(0.0, 1.0, radius / max(abs(sample_z - position.z), WORLD_LENGTH_MIN));
        if sample_z >= sample_pos.z + 0.02 {
            occluded += range_check;
        }
    }
    let ambient = clamp(1.0 - occluded / 16.0, 0.0, 1.0);
    let facing = clamp(-dot(normal, view_dir), 0.0, 1.0);
    let faded = mix(1.0, ambient, smoothstep(0.15, 0.5, facing));
    textureStore(dest, vec2<i32>(global.xy), vec4<f32>(faded, 0.0, 0.0, 0.0));
}

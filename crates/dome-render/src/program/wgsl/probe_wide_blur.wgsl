@group(0) @binding(PROBEWIDE_SOURCE) var source: texture_2d<f32>;
@group(0) @binding(PROBEWIDE_DEST) var dest: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) global: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(source));
    let at = vec2<i32>(i32(global.x), i32(global.y));
    if at.x >= size.x || at.y >= size.y {
        return;
    }
    var sum = vec4<f32>(0.0);
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let tapped = clamp(at + vec2<i32>(dx, dy), vec2<i32>(0), size - vec2<i32>(1));
            sum += textureLoad(source, tapped, 0);
        }
    }
    textureStore(dest, at, sum * (1.0 / 9.0));
}

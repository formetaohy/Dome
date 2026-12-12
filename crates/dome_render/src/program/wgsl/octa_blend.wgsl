@group(0) @binding(OCTBLEND_SOURCE) var staging: texture_2d<f32>;
@group(0) @binding(OCTBLEND_ATLAS) var atlas: texture_2d<f32>;
@group(0) @binding(OCTBLEND_DEST) var dest: texture_storage_2d<rgba16float, write>;

struct BlendParams {
    origin: vec2<u32>,
    factor: f32,
    pad: u32,
};

@group(0) @binding(OCTBLEND_PARAMS) var<storage, read> params: BlendParams;

@compute @workgroup_size(8, 8)
fn blend(@builtin(global_invocation_id) global: vec3<u32>) {
    if global.x >= PROBE_TILE || global.y >= PROBE_TILE {
        return;
    }
    let source = textureLoad(staging, vec2<i32>(i32(global.x), i32(global.y)), 0);
    let at = vec2<i32>(i32(params.origin.x) + i32(global.x), i32(params.origin.y) + i32(global.y));
    let held = textureLoad(atlas, at, 0);
    textureStore(dest, vec2<i32>(i32(global.x), i32(global.y)), mix(held, source, vec4<f32>(params.factor)));
}

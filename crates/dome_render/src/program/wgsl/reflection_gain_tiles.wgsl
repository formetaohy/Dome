@group(0) @binding(GAIN_CURRENT) var current: texture_2d<f32>;
@group(0) @binding(GAIN_PREVIOUS) var previous: texture_2d<f32>;
@group(0) @binding(GAIN_PARTIALS) var<storage, read_write> partials: array<f32>;

@compute @workgroup_size(64)
fn tiles(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = vec2<u32>(textureDimensions(current));
    let tiles_x = (dims.x + 7u) / 8u;
    let tile = id.x;
    if (tile >= arrayLength(&partials)) {
        return;
    }
    let origin = vec2<u32>((tile % tiles_x) * 8u, (tile / tiles_x) * 8u);
    var sum = 0.0;
    for (var y = 0u; y < 8u; y = y + 1u) {
        for (var x = 0u; x < 8u; x = x + 1u) {
            let at = origin + vec2<u32>(x, y);
            if (at.x < dims.x && at.y < dims.y) {
                let a = textureLoad(current, vec2<i32>(at), 0);
                let b = textureLoad(previous, vec2<i32>(at), 0);
                sum = sum + abs(a.x - b.x) + abs(a.y - b.y) + abs(a.z - b.z);
            }
        }
    }
    partials[tile] = sum;
}

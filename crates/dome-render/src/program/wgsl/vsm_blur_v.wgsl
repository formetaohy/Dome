@group(0) @binding(VSM_SOURCE) var source: texture_2d<f32>;
@group(0) @binding(VSM_DEST) var dest: texture_storage_2d<rg32float, write>;

struct BlurBounds {
    origin: vec2<u32>,
    extent: vec2<u32>,
    left: vec2<i32>,
    right: vec2<i32>,
    up: vec2<i32>,
    down: vec2<i32>,
}

@group(0) @binding(VSM_BOUNDS) var<storage, read> bounds: BlurBounds;

fn weight(distance: i32) -> f32 {
    switch abs(distance) {
        case 0: { return 0.21428571; }
        case 1: { return 0.17857143; }
        case 2: { return 0.125; }
        case 3: { return 0.071428571; }
        default: { return 0.017857143; }
    }
}

fn tapped(at: vec2<i32>, step: i32) -> vec2<i32> {
    let rel = at.y - i32(bounds.origin.y) + step;
    if rel < 0 {
        if bounds.up.y >= 0 {
            return vec2<i32>(bounds.up.x + (at.x - i32(bounds.origin.x)), bounds.up.y + i32(PAGE_TEXELS) + rel);
        }
        return vec2<i32>(at.x, i32(bounds.origin.y));
    }
    if rel >= i32(bounds.extent.y) {
        if bounds.down.y >= 0 {
            return vec2<i32>(bounds.down.x + (at.x - i32(bounds.origin.x)), bounds.down.y + (rel - i32(bounds.extent.y)));
        }
        return vec2<i32>(at.x, i32(bounds.origin.y + bounds.extent.y) - 1);
    }
    return vec2<i32>(at.x, at.y + step);
}

@compute @workgroup_size(16, 16)
fn blur_vertical(@builtin(global_invocation_id) global: vec3<u32>) {
    let at = bounds.origin + global.xy;
    if at.x >= bounds.origin.x + bounds.extent.x || at.y >= bounds.origin.y + bounds.extent.y {
        return;
    }
    var sum = vec2<f32>(0.0);
    for (var step = -4; step <= 4; step = step + 1) {
        sum += textureLoad(source, tapped(vec2<i32>(i32(at.x), i32(at.y)), step), 0).xy * weight(step);
    }
    textureStore(dest, vec2<i32>(at), vec4<f32>(sum, 0.0, 0.0));
}

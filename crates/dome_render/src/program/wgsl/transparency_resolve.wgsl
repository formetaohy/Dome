@group(0) @binding(RESOLVE_SETTINGS) var<storage, read> setup: TransparentSetup;
@group(0) @binding(RESOLVE_HEADS) var<storage, read_write> heads: array<u32>;
@group(0) @binding(RESOLVE_NODES) var<storage, read> nodes: array<OitNode>;
@group(0) @binding(RESOLVE_DEPTH) var depth_bits: texture_depth_2d;
@group(1) @binding(RESOLVE_SOURCE) var source: texture_2d<f32>;
@group(1) @binding(RESOLVE_FILTER) var nearest: sampler;

struct VertexOut {
    @builtin(position) position: vec4f,
    @location(0) coverage: vec2f,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> VertexOut {
    var corners = array<vec2f, 3>(
        vec2f(-1.0, -3.0),
        vec2f(-1.0, 1.0),
        vec2f(3.0, 1.0),
    );
    let corner = corners[index];
    var out: VertexOut;
    out.position = vec4f(corner, 0.0, 1.0);
    out.coverage = vec2f((corner.x + 1.0) * 0.5, (1.0 - corner.y) * 0.5);
    return out;
}

fn decoded(stored: u32) -> vec3f {
    let exponent = f32((stored >> 24u) & 255u) - 128.0;
    let unit = pow(2.0, exponent) * (1.0 / 255.0);
    return vec3f(
        f32((stored >> 16u) & 255u) * unit,
        f32((stored >> 8u) & 255u) * unit,
        f32(stored & 255u) * unit,
    );
}

struct FragmentOut {
    @location(0) lit: vec4f,
    @location(1) motion: vec4f,
}

@fragment
fn fragment(in: VertexOut) -> FragmentOut {
    return resolved(in);
}

@fragment
fn capturing(in: VertexOut) -> @location(0) vec4f {
    return resolved(in).lit;
}

fn resolved(in: VertexOut) -> FragmentOut {
    let pixel = vec2u(vec2f(in.position.x, in.position.y));
    let at = pixel.x + pixel.y * setup.width;
    let ratio = setup.ratio;
    let level = textureSampleLevel(source, nearest, in.coverage, 0.0);
    let listed = heads[at];
    heads[at] = 0u;
    var out: FragmentOut;
    if listed == 0u {
        out.lit = vec4f(level.rgb, 1.0);
        out.motion = vec4f(0.0, 0.0, 0.0, 0.0);
        return out;
    }
    let bits = textureLoad(depth_bits, vec2i(pixel), 0);
    let opaque = ratio * setup.near / (ratio + bits);
    var reach_sorted: array<f32, OIT_NEAREST>;
    var color_sorted: array<vec3f, OIT_NEAREST>;
    var motion_sorted: array<vec2f, OIT_NEAREST>;
    var coverage_sorted: array<f32, OIT_NEAREST>;
    var count = 0u;
    var tail_color = vec3f(0.0, 0.0, 0.0);
    var tail_through = 1.0;
    var cursor = listed;
    loop {
        if cursor == 0u {
            break;
        }
        let node = nodes[cursor - 1u];
        cursor = node.link >> OIT_COVERAGE_SHIFT;
        let reach = bitcast<f32>(node.depth);
        if reach >= opaque {
            continue;
        }
        let coverage = f32(node.link & OIT_COVERAGE_SCALE) * (1.0 / f32(OIT_COVERAGE_SCALE));
        let color = decoded(node.color);
        let motion = unpack2x16float(node.motion);
        if count < u32(OIT_NEAREST) {
            var slot = count;
            while slot > 0u && reach_sorted[slot - 1u] > reach {
                reach_sorted[slot] = reach_sorted[slot - 1u];
                color_sorted[slot] = color_sorted[slot - 1u];
                motion_sorted[slot] = motion_sorted[slot - 1u];
                coverage_sorted[slot] = coverage_sorted[slot - 1u];
                slot = slot - 1u;
            }
            reach_sorted[slot] = reach;
            color_sorted[slot] = color;
            motion_sorted[slot] = motion;
            coverage_sorted[slot] = coverage;
            count = count + 1u;
            continue;
        }
        if reach < reach_sorted[OIT_NEAREST - 1u] {
            tail_color = tail_color + color_sorted[OIT_NEAREST - 1u] * coverage_sorted[OIT_NEAREST - 1u];
            tail_through = tail_through * (1.0 - coverage_sorted[OIT_NEAREST - 1u]);
            var slot = u32(OIT_NEAREST - 1u);
            while slot > 0u && reach_sorted[slot - 1u] > reach {
                reach_sorted[slot] = reach_sorted[slot - 1u];
                color_sorted[slot] = color_sorted[slot - 1u];
                motion_sorted[slot] = motion_sorted[slot - 1u];
                coverage_sorted[slot] = coverage_sorted[slot - 1u];
                slot = slot - 1u;
            }
            reach_sorted[slot] = reach;
            color_sorted[slot] = color;
            motion_sorted[slot] = motion;
            coverage_sorted[slot] = coverage;
            continue;
        }
        tail_color = tail_color + color * coverage;
        tail_through = tail_through * (1.0 - coverage);
    }
    var through = 1.0;
    var lit = vec3f(0.0, 0.0, 0.0);
    for (var slot = 0u; slot < count; slot = slot + 1u) {
        let coverage = coverage_sorted[slot];
        lit = lit + through * color_sorted[slot] * coverage;
        through = through * (1.0 - coverage);
    }
    lit = lit + through * tail_color;
    through = through * tail_through;
    out.lit = vec4f(lit + through * level.rgb, 1.0);
    if count > 0u {
        out.motion = vec4f(motion_sorted[0], reach_sorted[0], 1.0);
    } else {
        out.motion = vec4f(0.0, 0.0, 0.0, 0.0);
    }
    return out;
}

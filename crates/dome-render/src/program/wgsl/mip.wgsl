@group(0) @binding(MIP_SOURCE) var source_mip: texture_2d<f32>;
@group(0) @binding(MIP_FILTER) var source_filter: sampler;

struct MipOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> MipOut {
    let x = f32((index << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(index & 2u) * 2.0 - 1.0;
    var out: MipOut;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

@fragment
fn fragment(input: MipOut) -> @location(0) vec4<f32> {
    return textureSample(source_mip, source_filter, input.uv);
}

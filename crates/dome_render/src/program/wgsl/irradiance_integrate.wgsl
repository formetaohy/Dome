@group(0) @binding(INTEGRATION_SETUP) var<storage, read> setup: array<IrradianceSetup>;
@group(0) @binding(INTEGRATION_PARTIALS) var<storage, read_write> partials: array<Irradiance>;
@group(1) @binding(INTEGRATION_PANORAMA) var panorama: texture_2d<f32>;
@group(1) @binding(INTEGRATION_SAMPLER) var panorama_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec2<f32>,
};

struct FragmentIn {
    @location(0) at: vec2<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32) -> VertexOut {
    var x = -1.0;
    var y = -1.0;
    if (vertex == 1u) {
        x = 3.0;
    }
    if (vertex == 2u) {
        y = 3.0;
    }
    var output: VertexOut;
    output.position = vec4<f32>(x, y, 0.0, 1.0);
    output.surface = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);
    return output;
}

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let held = setup[0u];
    let index = u32(floor(input.at.x * f32(held.partials)));
    let width = held.width;
    let height = held.height;
    let width_f = f32(width);
    let height_f = f32(height);
    let solid = (TAU / width_f) * (PI / height_f);
    var first = partials[index].coefficient0;
    var second = partials[index].coefficient1;
    var third = partials[index].coefficient2;
    var fourth = partials[index].coefficient3;
    var fifth = partials[index].coefficient4;
    var sixth = partials[index].coefficient5;
    var seventh = partials[index].coefficient6;
    var eighth = partials[index].coefficient7;
    var ninth = partials[index].coefficient8;
    for (var texel = held.window_begin + index; texel < held.window_end; texel = texel + held.partials) {
        let column = texel % width;
        let row = texel / width;
        let u = (f32(column) + 0.5) / width_f;
        let v = (f32(row) + 0.5) / height_f;
        let phi = (u - 0.5) * TAU;
        let theta = v * PI;
        let sine = sin(theta);
        let axis_x = sine * sin(phi);
        let axis_y = cos(theta);
        let axis_z = -sine * cos(phi);
        let radiance = textureSampleLevel(panorama, panorama_sampler, vec2<f32>(u, v), 0.0)
            * (sin(v * PI) * solid);
        first = first + radiance * 0.886227;
        second = second + radiance * (1.0233276 * axis_y);
        third = third + radiance * (1.0233276 * axis_z);
        fourth = fourth + radiance * (1.0233276 * axis_x);
        fifth = fifth + radiance * (0.8580851 * axis_x * axis_y);
        sixth = sixth + radiance * (0.8580851 * axis_y * axis_z);
        seventh = seventh + radiance * (0.2477083 * (3.0 * axis_z * axis_z - 1.0));
        eighth = eighth + radiance * (0.8580851 * axis_x * axis_z);
        ninth = ninth + radiance * (0.429041 * (axis_x * axis_x - axis_y * axis_y));
    }
    partials[index].coefficient0 = first;
    partials[index].coefficient1 = second;
    partials[index].coefficient2 = third;
    partials[index].coefficient3 = fourth;
    partials[index].coefficient4 = fifth;
    partials[index].coefficient5 = sixth;
    partials[index].coefficient6 = seventh;
    partials[index].coefficient7 = eighth;
    partials[index].coefficient8 = ninth;
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

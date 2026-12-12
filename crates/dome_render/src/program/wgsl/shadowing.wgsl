struct FragmentIn {
    @location(0) shaped: vec4<f32>,
    @location(1) @interpolate(flat) entry: u32,
};

@fragment
fn fragment(input: FragmentIn) {
    let shape = input.shaped;
    if cutout(materials[input.entry], shape.xy, shape.zw) {
        discard;
    }
}

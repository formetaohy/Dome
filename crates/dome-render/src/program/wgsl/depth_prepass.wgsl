struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec4<f32>,
    @location(1) @interpolate(flat) entry: u32,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> VertexOut {
    let index = visible[instance];
    let held = instances[index];
    let camera = view[0u];
    let source = unpack_vertex(vertices[vertex]);
    let rest = source.position;
    let moved = placed_position(held, vertex, camera.palette_base, rest);
    var out: VertexOut;
    out.position = camera.clip0 * moved.x
        + camera.clip1 * moved.y
        + camera.clip2 * moved.z
        + camera.clip3;
    out.surface = vec4<f32>(source.uv.x, source.uv.y, source.uv1.x, source.uv1.y);
    out.entry = held.material;
    return out;
}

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
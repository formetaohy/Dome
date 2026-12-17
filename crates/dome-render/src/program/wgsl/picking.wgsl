struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) picked: vec4<f32>,
    @location(1) surface: vec4<f32>,
    @location(2) @interpolate(flat) entry: u32,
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
    out.picked = vec4<f32>(
        f32(index % PICK_BYTE_CARDINALITY) / f32(PICK_BYTE_MAX),
        f32((index / PICK_BYTE_CARDINALITY) % PICK_BYTE_CARDINALITY) / f32(PICK_BYTE_MAX),
        f32((index / (PICK_BYTE_CARDINALITY * PICK_BYTE_CARDINALITY)) % PICK_BYTE_CARDINALITY)
            / f32(PICK_BYTE_MAX),
        1.0,
    );
    out.position = camera.clip0 * moved.x
        + camera.clip1 * moved.y
        + camera.clip2 * moved.z
        + camera.clip3;
    out.surface = vec4<f32>(source.uv.x, source.uv.y, source.uv1.x, source.uv1.y);
    out.entry = held.material;
    return out;
}

struct FragmentIn {
    @builtin(front_facing) front: bool,
    @location(0) picked: vec4<f32>,
    @location(1) surface: vec4<f32>,
    @location(2) @interpolate(flat) entry: u32,
};

struct FragmentOut {
    @location(0) picked: vec4<f32>,
    @location(1) info: vec4<f32>,
};

@fragment
fn fragment(input: FragmentIn) -> FragmentOut {
    let shape = input.surface;
    if cutout(materials[input.entry], shape.xy, shape.zw) {
        discard;
    }
    let entry = input.entry;
    let info = vec4<f32>(
        f32(entry & 255u) / 255.0,
        f32((entry >> 8u) & 255u) / 255.0,
        f32((entry >> 16u) & 255u) / 255.0,
        select(0.0, 1.0, input.front),
    );
    return FragmentOut(input.picked, info);
}

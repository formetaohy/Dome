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
    let base = vertex * VERTEX_FLOATS;
    let rest = vec4<f32>(
        vertices[base],
        vertices[base + 1u],
        vertices[base + 2u],
        1.0,
    );
    let local = skinned_position(held, vertex, camera.palette_base, rest);
    let moved = held.model0 * local.x
        + held.model1 * local.y
        + held.model2 * local.z
        + held.model3 * local.w;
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
    out.surface = vec4<f32>(
        vertices[base + VERTEX_UV0_OFFSET],
        vertices[base + VERTEX_UV0_OFFSET + 1u],
        vertices[base + VERTEX_UV1_OFFSET],
        vertices[base + VERTEX_UV1_OFFSET + 1u],
    );
    out.entry = held.material;
    return out;
}

struct FragmentIn {
    @location(0) picked: vec4<f32>,
    @location(1) surface: vec4<f32>,
    @location(2) @interpolate(flat) entry: u32,
};

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let shape = input.surface;
    if cutout(materials[input.entry], shape.xy, shape.zw) {
        discard;
    }
    return input.picked;
}
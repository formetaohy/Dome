struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) picked: vec4<f32>,
    @location(1) surface: vec4<f32>,
    @location(2) located: vec4<f32>,
    @location(3) oriented: vec4<f32>,
    @location(4) @interpolate(flat) entry: u32,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> VertexOut {
    let index = visible[instance];
    let held = instances[index];
    let camera = view[0u];
    let source = unpack_vertex(vertices[vertex]);
    let place = placed(
        held,
        vertex,
        camera.palette_base,
        source.position,
        source.normal,
        source.tangent,
    );
    let moved = place.position;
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
    out.located = vec4<f32>(moved.x, moved.y, moved.z, source.uv.x);
    out.oriented = vec4<f32>(place.normal.x, place.normal.y, place.normal.z, source.uv.y);
    out.entry = held.material;
    return out;
}

struct FragmentIn {
    @builtin(front_facing) front: bool,
    @location(0) picked: vec4<f32>,
    @location(1) surface: vec4<f32>,
    @location(2) located: vec4<f32>,
    @location(3) oriented: vec4<f32>,
    @location(4) @interpolate(flat) entry: u32,
};

struct FragmentOut {
    @location(0) picked: vec4<f32>,
    @location(1) info: vec4<f32>,
    @location(2) world: vec4<f32>,
    @location(3) geometry: vec4<f32>,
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
    let unit = normalized(input.oriented);
    let facing = select(
        vec4<f32>(-unit.x, -unit.y, -unit.z, 0.0),
        unit,
        input.front,
    );
    let geometry = vec4<f32>(facing.x, facing.y, facing.z, input.oriented.w);
    return FragmentOut(input.picked, info, input.located, geometry);
}

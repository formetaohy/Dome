struct SourceVertex {
    position: vec4<f32>,
    normal: vec4<f32>,
    uv: vec2<f32>,
    uv1: vec2<f32>,
    tangent: vec4<f32>,
    color: vec4<f32>,
};

struct SourceSkin {
    joints: vec4<u32>,
    weights: vec4<f32>,
};

fn octahedral_wrap(value: vec2<f32>) -> vec2<f32> {
    let wrapped = vec2<f32>(1.0 - abs(value.y), 1.0 - abs(value.x));
    return vec2<f32>(
        select(wrapped.x, 0.0 - wrapped.x, value.x < 0.0),
        select(wrapped.y, 0.0 - wrapped.y, value.y < 0.0),
    );
}

fn octahedral_unit(encoded: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - abs(encoded.x) - abs(encoded.y);
    let xy = select(encoded, octahedral_wrap(encoded), z < 0.0);
    return normalize(vec3<f32>(xy.x, xy.y, z));
}

fn unpack_vertex(held: PackedVertex) -> SourceVertex {
    let normal = octahedral_unit(unpack2x16snorm(held.normal));
    let tangent = octahedral_unit(unpack2x16snorm(held.tangent));
    let sign = select(0.0, select(1.0, -1.0, held.tangent_sign == 2u), held.tangent_sign != 0u);
    return SourceVertex(
        vec4<f32>(held.position_x, held.position_y, held.position_z, 1.0),
        vec4<f32>(normal.x, normal.y, normal.z, 0.0),
        unpack2x16float(held.uv),
        unpack2x16float(held.uv1),
        vec4<f32>(tangent.x, tangent.y, tangent.z, sign),
        unpack4x8unorm(held.color),
    );
}

fn unpack_skin(held: PackedSkin) -> SourceSkin {
    return SourceSkin(
        vec4<u32>(
            held.joints_lo & 65535u,
            held.joints_lo >> 16u,
            held.joints_hi & 65535u,
            held.joints_hi >> 16u,
        ),
        vec4<f32>(
            f32(held.weights & 255u) * (1.0 / 255.0),
            f32((held.weights >> 8u) & 255u) * (1.0 / 255.0),
            f32((held.weights >> 16u) & 255u) * (1.0 / 255.0),
            f32((held.weights >> 24u) & 255u) * (1.0 / 255.0),
        ),
    );
}

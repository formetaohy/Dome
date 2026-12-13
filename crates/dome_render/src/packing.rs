use crate::abi::{
    PackedMorphRecord, PackedSkinRecord, PackedVertexRecord, SkinVertexRecord, Vertex,
};
use crate::mesh::MorphTarget;
use half::f16;
use std::cmp::Ordering;

pub(crate) fn pack_vertices(vertices: &[Vertex]) -> Vec<PackedVertexRecord> {
    vertices.iter().map(pack_vertex).collect()
}

pub(crate) fn pack_skins(skins: &[SkinVertexRecord]) -> Vec<PackedSkinRecord> {
    skins.iter().map(packed_skin).collect()
}

pub(crate) fn pack_morphs(targets: &[MorphTarget], vertices: usize) -> Vec<PackedMorphRecord> {
    if targets.is_empty() {
        return Vec::new();
    }
    let mut packed = Vec::with_capacity(vertices * 4);
    for vertex in 0..vertices {
        for target in 0..4 {
            let held = targets.get(target).map(|held| {
                (
                    held.positions[vertex],
                    held.normals[vertex],
                    held.tangents.get(vertex).copied().unwrap_or([0.0; 4]),
                )
            });
            let (position, normal, tangent) = held.unwrap_or(([0.0; 3], [0.0; 3], [0.0; 4]));
            packed.push(PackedMorphRecord {
                position: crate::abi::Fvec4 {
                    x: position[0],
                    y: position[1],
                    z: position[2],
                    w: 0.0,
                },
                normal: crate::abi::Fvec4 {
                    x: normal[0],
                    y: normal[1],
                    z: normal[2],
                    w: 0.0,
                },
                tangent: crate::abi::Fvec4 {
                    x: tangent[0],
                    y: tangent[1],
                    z: tangent[2],
                    w: tangent[3],
                },
            });
        }
    }
    packed
}

fn pack_vertex(vertex: &Vertex) -> PackedVertexRecord {
    assert!(
        vertex.position.iter().all(|value| value.is_finite()),
        "a vertex holds a position of no finite number",
    );
    let tangent_length2 = vertex.tangent[0] * vertex.tangent[0]
        + vertex.tangent[1] * vertex.tangent[1]
        + vertex.tangent[2] * vertex.tangent[2];
    let has_tangent = tangent_length2 > 0.0 && tangent_length2.is_finite();
    PackedVertexRecord {
        position_x: vertex.position[0],
        position_y: vertex.position[1],
        position_z: vertex.position[2],
        normal: packed_normal(vertex.normal),
        uv: packed_coordinates(vertex.uv),
        uv1: packed_coordinates(vertex.uv1),
        tangent: if has_tangent {
            packed_normal([vertex.tangent[0], vertex.tangent[1], vertex.tangent[2]])
        } else {
            0
        },
        color: packed_color(vertex.color),
        tangent_sign: if !has_tangent {
            0
        } else if vertex.tangent[3] < 0.0 {
            2
        } else {
            1
        },
    }
}

fn packed_color(color: [f32; 4]) -> u32 {
    assert!(
        color.iter().all(|value| (0.0..=1.0).contains(value)),
        "a vertex holds the color {color:?} outside the unit cube",
    );
    let channel = |value: f32| (value * 255.0).round() as u32;
    channel(color[0]) | channel(color[1]) << 8 | channel(color[2]) << 16 | channel(color[3]) << 24
}

fn packed_normal(normal: [f32; 3]) -> u32 {
    let vector = [
        f64::from(normal[0]),
        f64::from(normal[1]),
        f64::from(normal[2]),
    ];
    let length = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
    assert!(
        length > 0.0 && length.is_finite(),
        "a vertex holds a normal of no finite length",
    );
    let unit = [vector[0] / length, vector[1] / length, vector[2] / length];
    let span = unit[0].abs() + unit[1].abs() + unit[2].abs();
    let mut encoded = [unit[0] / span, unit[1] / span];
    if unit[2] < 0.0 {
        let folded = [1.0 - encoded[1].abs(), 1.0 - encoded[0].abs()];
        encoded[0] = if encoded[0] < 0.0 {
            -folded[0]
        } else {
            folded[0]
        };
        encoded[1] = if encoded[1] < 0.0 {
            -folded[1]
        } else {
            folded[1]
        };
    }
    let packed_x = u32::from(snorm16(encoded[0]) as u16);
    let packed_y = u32::from(snorm16(encoded[1]) as u16);
    packed_x | packed_y << 16
}

fn snorm16(value: f64) -> i16 {
    (value.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

fn packed_coordinates(coordinates: [f32; 2]) -> u32 {
    u32::from(half_bits(coordinates[0])) | u32::from(half_bits(coordinates[1])) << 16
}

fn half_bits(value: f32) -> u16 {
    let held = f16::from_f32(value);
    assert!(
        held.is_finite(),
        "a vertex holds the texture coordinate {value} beyond the half its packed record holds",
    );
    held.to_bits()
}

fn packed_skin(skin: &SkinVertexRecord) -> PackedSkinRecord {
    let joints = [skin.joints.x, skin.joints.y, skin.joints.z, skin.joints.w];
    let weights = [
        skin.weights.x,
        skin.weights.y,
        skin.weights.z,
        skin.weights.w,
    ];
    for joint in joints {
        assert!(
            joint <= u32::from(u16::MAX),
            "a skin vertex names the joint {joint} beyond the {} its packed record holds",
            u16::MAX,
        );
    }
    for weight in weights {
        assert!(
            weight.is_finite() && weight >= 0.0,
            "a skin vertex holds the weight {weight} outside the finite non-negative span its packed record holds",
        );
    }
    let total = weights.iter().map(|weight| f64::from(*weight)).sum::<f64>();
    assert!(
        total > 0.0,
        "a skin vertex holds weights of no positive total"
    );
    let mut units = [0u32; 4];
    let mut remainders = [0.0f64; 4];
    let mut placed = 0u32;
    for channel in 0..4 {
        let scaled = f64::from(weights[channel]) / total * 255.0;
        let base = scaled.floor();
        units[channel] = base as u32;
        remainders[channel] = scaled - base;
        placed += units[channel];
    }
    let leftover = 255u32
        .checked_sub(placed)
        .expect("quantized skin weights outrun their total");
    let mut order = [0usize, 1, 2, 3];
    order.sort_by(|left, right| {
        remainders[*right]
            .partial_cmp(&remainders[*left])
            .unwrap_or(Ordering::Equal)
            .then_with(|| {
                weights[*right]
                    .partial_cmp(&weights[*left])
                    .unwrap_or(Ordering::Equal)
            })
            .then_with(|| left.cmp(right))
    });
    for &channel in order.iter().take(leftover as usize) {
        units[channel] += 1;
    }
    assert_eq!(
        units.iter().sum::<u32>(),
        255,
        "quantized skin weights hold their total",
    );
    PackedSkinRecord {
        joints_lo: joints[0] | joints[1] << 16,
        joints_hi: joints[2] | joints[3] << 16,
        weights: units[0] | units[1] << 8 | units[2] << 16 | units[3] << 24,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(color: [f32; 4], tangent: [f32; 4]) -> Vertex {
        Vertex {
            position: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            uv: [0.0; 2],
            uv1: [0.0; 2],
            color,
            tangent,
        }
    }

    #[test]
    fn color_and_tangent_pack() {
        let packed = pack_vertex(&vertex([1.0, 0.5, 0.25, 0.75], [1.0, 0.0, 0.0, -1.0]));
        assert_eq!(packed.color, 255 | 128 << 8 | 64 << 16 | 191 << 24);
        assert_eq!(packed.tangent_sign, 2);
        assert_ne!(packed.tangent, 0);
        let plain = pack_vertex(&vertex([1.0, 1.0, 1.0, 1.0], [0.0; 4]));
        assert_eq!(plain.tangent_sign, 0);
        assert_eq!(plain.tangent, 0);
        assert_eq!(plain.color, 0xFFFF_FFFF);
    }
}

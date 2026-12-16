use crate::accessor::{Accessor, Store};
use crate::document::Primitive;
use crate::model::{MAX_MORPH_TARGETS, MorphTarget};
use crate::vertex::{SkinVertex, Vertex};
use dome_math::Vec3;
use std::collections::BTreeMap;

const IMPACTS: usize = 4;
const MORPH_TARGET_VERTEX_BYTES: usize =
    std::mem::size_of::<[f32; 3]>() * 2 + std::mem::size_of::<[f32; 4]>();

fn charge(count: usize, morph_targets: usize, triangle_indices: usize, skin: bool) -> u64 {
    let count = count as u64;
    count * (std::mem::size_of::<Vertex>() as u64 + 12)
        + morph_targets as u64 * count * MORPH_TARGET_VERTEX_BYTES as u64
        + triangle_indices as u64 * 4
        + if skin {
            count * std::mem::size_of::<SkinVertex>() as u64
        } else {
            0
        }
}

fn spend(budget: &mut u64, charge: u64, what: &str) -> Result<(), String> {
    if charge > *budget {
        return Err(format!(
            "{what} spans {charge} bytes where a decode holds at most {budget}"
        ));
    }
    *budget -= charge;
    Ok(())
}

pub(crate) struct Geometry {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub skin: Option<Vec<SkinVertex>>,
    pub morphs: Vec<MorphTarget>,
}

pub(crate) fn build(
    primitive: &Primitive,
    store: &Store<'_>,
    coordinates: [bool; 2],
    what: &str,
    budget: &mut u64,
) -> Result<Geometry, String> {
    store.check(what)?;
    if primitive.mode.unwrap_or(4) != 4 {
        return Err(format!(
            "{what} holds the primitive mode {}",
            primitive.mode.unwrap_or(4),
        ));
    }
    let influences = influence_sets(primitive, store, what)?;
    let positions = attribute(primitive, "POSITION", store, what)?;
    let morphs = morph_targets(primitive, store, positions.count(), what)?;
    let normals = primitive
        .attributes
        .get("NORMAL")
        .map(|index| store.accessor(*index))
        .transpose()?;
    let (uvs, uv1s) = texture_coordinates(primitive, store, what)?;
    let colors = primitive
        .attributes
        .get("COLOR_0")
        .map(|index| store.accessor(*index))
        .transpose()?;
    let tangents = primitive
        .attributes
        .get("TANGENT")
        .map(|index| store.accessor(*index))
        .transpose()?;
    if coordinates[0] && uvs.is_none() {
        return Err(format!(
            "{what} samples a texture without texture coordinates"
        ));
    }
    if coordinates[1] && uv1s.is_none() {
        return Err(format!(
            "{what} samples a texture without the second texture coordinates"
        ));
    }
    let counts = [
        (normals.as_ref(), "normals"),
        (uvs.as_ref(), "texture coordinates"),
        (uv1s.as_ref(), "second texture coordinates"),
        (colors.as_ref(), "vertex colors"),
        (tangents.as_ref(), "tangents"),
    ];
    for (attribute, name) in counts {
        let Some(attribute) = attribute else {
            continue;
        };
        if attribute.count() != positions.count() {
            return Err(format!(
                "{what} holds {} {name} for {} positions",
                attribute.count(),
                positions.count(),
            ));
        }
    }
    let indices = primitive
        .indices
        .map(|index| store.index_accessor(index))
        .transpose()?;
    let triangle_indices = match indices.as_ref() {
        Some(accessor) => {
            if accessor.count() == 0 || !accessor.count().is_multiple_of(3) {
                return Err(format!(
                    "{what} holds {} triangle indices",
                    accessor.count()
                ));
            }
            let mut held = Vec::with_capacity(accessor.count());
            for at in 0..accessor.count() {
                store.check(what)?;
                let index = accessor.index(at)?;
                if index as usize >= positions.count() {
                    return Err(format!(
                        "{what} indexes the position {index} beyond {}",
                        positions.count(),
                    ));
                }
                held.push(index);
            }
            held
        }
        None => {
            if positions.count() == 0 || !positions.count().is_multiple_of(3) {
                return Err(format!(
                    "{what} holds {} triangle indices",
                    positions.count(),
                ));
            }
            (0..positions.count() as u32).collect()
        }
    };
    for (joints, weights) in &influences {
        if joints.count() != positions.count() {
            return Err(format!(
                "{what} holds {} skin joints for {} positions",
                joints.count(),
                positions.count(),
            ));
        }
        if weights.count() != positions.count() {
            return Err(format!(
                "{what} holds {} skin weights for {} positions",
                weights.count(),
                positions.count(),
            ));
        }
    }
    let expand = normals.is_none();
    let count = if expand {
        triangle_indices.len()
    } else {
        positions.count()
    };
    let charge = charge(
        count,
        morphs.len(),
        triangle_indices.len(),
        !influences.is_empty(),
    );
    spend(budget, charge, what)?;
    let order: Vec<usize> = if expand {
        triangle_indices
            .iter()
            .map(|index| *index as usize)
            .collect()
    } else {
        (0..positions.count()).collect()
    };
    let mut vertices = Vec::with_capacity(count);
    let mut skins = (!influences.is_empty()).then(|| Vec::with_capacity(count));
    let mut morph_targets: Vec<MorphTarget> = morphs
        .iter()
        .map(|_| MorphTarget {
            positions: Vec::with_capacity(count),
            normals: Vec::with_capacity(count),
            tangents: Vec::with_capacity(count),
        })
        .collect();
    for index in order {
        store.check(what)?;
        let position = positions.vector3(index)?;
        let normal = match normals.as_ref() {
            Some(normals) => normals.vector3(index)?,
            None => [0.0, 0.0, 1.0],
        };
        let uv = match uvs.as_ref() {
            Some(uvs) => uvs.vector2(index)?,
            None => [0.0, 0.0],
        };
        let uv1 = match uv1s.as_ref() {
            Some(uv1s) => uv1s.vector2(index)?,
            None => [0.0, 0.0],
        };
        if !position.iter().all(|value| value.is_finite())
            || !normal.iter().all(|value| value.is_finite())
            || !uv.iter().all(|value| value.is_finite())
            || !uv1.iter().all(|value| value.is_finite())
        {
            return Err(format!("{what} holds a vertex of no finite number"));
        }
        let color = match colors.as_ref() {
            Some(colors) => {
                let held = match colors.components() {
                    3 => {
                        let rgb = colors.vector3(index)?;
                        [rgb[0], rgb[1], rgb[2], 1.0]
                    }
                    4 => colors.vector4(index)?,
                    held => {
                        return Err(format!("{what} holds vertex colors of {held} components"));
                    }
                };
                if !held.iter().all(|value| (0.0..=1.0).contains(value)) {
                    return Err(format!("{what} holds a vertex color of {held:?}"));
                }
                held
            }
            None => [1.0, 1.0, 1.0, 1.0],
        };
        let tangent = match tangents.as_ref() {
            Some(tangents) => {
                let held = tangents.vector4(index)?;
                let length2 = held[0] * held[0] + held[1] * held[1] + held[2] * held[2];
                if length2 <= 0.000001 || !held.iter().all(|value| value.is_finite()) {
                    return Err(format!("{what} holds a tangent of no length"));
                }
                if held[3] == 0.0 {
                    return Err(format!("{what} holds a tangent of no handedness"));
                }
                [held[0], held[1], held[2], held[3].signum()]
            }
            None => [0.0, 0.0, 0.0, 0.0],
        };
        vertices.push(Vertex {
            position,
            normal,
            uv,
            uv1,
            color,
            tangent,
        });
        if !influences.is_empty() {
            skins
                .as_mut()
                .expect("skin weights collect beside their influences")
                .push(impacts(&influences, index, what)?);
        }
        for (target, (delta_position, delta_normal, delta_tangent)) in
            morph_targets.iter_mut().zip(morphs.iter())
        {
            let delta_position = match delta_position {
                Some(accessor) => accessor.vector3(index)?,
                None => [0.0; 3],
            };
            let delta_normal = match delta_normal {
                Some(accessor) => accessor.vector3(index)?,
                None => [0.0; 3],
            };
            let delta_tangent = match delta_tangent {
                Some(accessor) => accessor.vector4(index)?,
                None => [0.0; 4],
            };
            if !delta_position.iter().all(|value| value.is_finite())
                || !delta_normal.iter().all(|value| value.is_finite())
                || !delta_tangent.iter().all(|value| value.is_finite())
            {
                return Err(format!("{what} holds a morph target of no finite number"));
            }
            target.positions.push(delta_position);
            target.normals.push(delta_normal);
            target.tangents.push(delta_tangent);
        }
    }
    let corners: Vec<[usize; 3]> = if expand {
        (0..vertices.len() / 3)
            .map(|triangle| [triangle * 3, triangle * 3 + 1, triangle * 3 + 2])
            .collect()
    } else {
        triangle_indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|corner| [corner[0] as usize, corner[1] as usize, corner[2] as usize])
            .collect()
    };
    let mut generated = vec![[0.0f32; 3]; vertices.len()];
    for corner in &corners {
        store.check(what)?;
        let normal = face([
            vertices[corner[0]].position,
            vertices[corner[1]].position,
            vertices[corner[2]].position,
        ]);
        for index in corner {
            let held = &mut generated[*index];
            held[0] += normal[0];
            held[1] += normal[1];
            held[2] += normal[2];
        }
    }
    for (at, vertex) in vertices.iter_mut().enumerate() {
        let fallback = normalized(generated[at]).unwrap_or([0.0, 0.0, 1.0]);
        vertex.normal = if normals.is_none() {
            fallback
        } else {
            normalized(vertex.normal).unwrap_or(fallback)
        };
    }
    let indices = if expand {
        (0..count as u32).collect()
    } else {
        triangle_indices
    };
    Ok(Geometry {
        vertices,
        indices,
        skin: skins,
        morphs: morph_targets,
    })
}

type MorphAccessors<'a> = Vec<(
    Option<Accessor<'a>>,
    Option<Accessor<'a>>,
    Option<Accessor<'a>>,
)>;

fn morph_targets<'a>(
    primitive: &Primitive,
    store: &'a Store<'_>,
    positions: usize,
    what: &str,
) -> Result<MorphAccessors<'a>, String> {
    let Some(targets) = primitive.targets.as_ref() else {
        return Ok(Vec::new());
    };
    if targets.len() > MAX_MORPH_TARGETS {
        return Err(format!(
            "{what} holds {} morph targets where at most {MAX_MORPH_TARGETS} stand",
            targets.len()
        ));
    }
    let mut decoded = Vec::with_capacity(targets.len());
    for (at, target) in targets.iter().enumerate() {
        store.check(what)?;
        let mut held = (None, None, None);
        for (name, index) in target {
            let slot = match name.as_str() {
                "POSITION" => &mut held.0,
                "NORMAL" => &mut held.1,
                "TANGENT" => &mut held.2,
                other => {
                    return Err(format!(
                        "{what} holds the morph target {at} attribute {other}"
                    ));
                }
            };
            let accessor = store.accessor(*index)?;
            if accessor.count() != positions {
                return Err(format!(
                    "{what} holds {} morph {name} for {positions} positions",
                    accessor.count(),
                ));
            }
            *slot = Some(accessor);
        }
        decoded.push(held);
    }
    Ok(decoded)
}

fn influence_sets<'a>(
    primitive: &Primitive,
    store: &'a Store<'_>,
    what: &str,
) -> Result<Vec<(Accessor<'a>, Accessor<'a>)>, String> {
    let mut joints = BTreeMap::new();
    let mut weights = BTreeMap::new();
    for (name, index) in &primitive.attributes {
        if let Some(set) = semantic_index(name, "JOINTS_", what)? {
            joints.insert(set, *index);
        } else if let Some(set) = semantic_index(name, "WEIGHTS_", what)? {
            weights.insert(set, *index);
        }
    }
    for (at, set) in joints.keys().enumerate() {
        if *set != at {
            return Err(format!(
                "{what} holds the skin influence set {set} where it holds {at} sets below it"
            ));
        }
    }
    for set in weights.keys() {
        if !joints.contains_key(set) {
            return Err(format!(
                "{what} holds the skin weights of the set {set} without its joints"
            ));
        }
    }
    joints
        .iter()
        .map(|(set, joint)| {
            let weight = weights.get(set).ok_or_else(|| {
                format!("{what} holds the skin joints of the set {set} without its weights")
            })?;
            Ok((store.accessor(*joint)?, store.accessor(*weight)?))
        })
        .collect()
}

fn semantic_index(name: &str, prefix: &str, what: &str) -> Result<Option<usize>, String> {
    let Some(rest) = name.strip_prefix(prefix) else {
        return Ok(None);
    };
    let digits = !rest.is_empty()
        && rest.len() <= 9
        && rest.bytes().all(|byte| byte.is_ascii_digit())
        && (rest == "0" || !rest.starts_with('0'));
    if !digits {
        return Err(format!("{what} holds the attribute {name} of no index"));
    }
    rest.parse().map(Some).map_err(|error| {
        format!("{what} holds the attribute {name} of an unreadable index: {error}")
    })
}

fn impacts(
    influences: &[(Accessor<'_>, Accessor<'_>)],
    at: usize,
    what: &str,
) -> Result<SkinVertex, String> {
    let mut held = [(0u32, 0.0f32); IMPACTS];
    let mut total = 0.0;
    for (joints, weights) in influences {
        let joint = joints.joints(at)?;
        let weight = weights.vector4(at)?;
        if !weight
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0)
        {
            return Err(format!("{what} holds the skin weights {weight:?}"));
        }
        for channel in 0..IMPACTS {
            total += weight[channel];
            retain(&mut held, (joint[channel], weight[channel]));
        }
    }
    if !total.is_finite() || total <= 0.0 {
        return Err(format!("{what} holds a vertex of no skin weight"));
    }
    let mut joints = [0u32; IMPACTS];
    let mut kept = [0f32; IMPACTS];
    let mut sum = 0.0;
    for (channel, (joint, weight)) in held.into_iter().enumerate() {
        joints[channel] = joint;
        kept[channel] = weight;
        sum += weight;
    }
    for weight in &mut kept {
        *weight /= sum;
    }
    Ok(SkinVertex::new(joints, kept))
}

fn retain(held: &mut [(u32, f32); IMPACTS], influence: (u32, f32)) {
    let (joint, weight) = influence;
    if weight == 0.0 {
        return;
    }
    let at = held
        .iter()
        .position(|(_, held)| *held < weight)
        .unwrap_or(IMPACTS);
    if at == IMPACTS {
        return;
    }
    held.copy_within(at..IMPACTS - 1, at + 1);
    held[at] = (joint, weight);
}

fn attribute<'a>(
    primitive: &Primitive,
    name: &str,
    store: &'a Store<'_>,
    what: &str,
) -> Result<Accessor<'a>, String> {
    let index = primitive
        .attributes
        .get(name)
        .ok_or_else(|| format!("{what} holds no {name} attribute"))?;
    store.accessor(*index)
}

fn texture_coordinates<'a>(
    primitive: &Primitive,
    store: &'a Store<'_>,
    what: &str,
) -> Result<(Option<Accessor<'a>>, Option<Accessor<'a>>), String> {
    let mut held: [Option<Accessor<'a>>; 2] = [None, None];
    for (name, index) in &primitive.attributes {
        let Some(set) = semantic_index(name, "TEXCOORD_", what)? else {
            continue;
        };
        if set < held.len() {
            held[set] = Some(store.accessor(*index)?);
        }
    }
    let [first, second] = held;
    Ok((first, second))
}

fn face(positions: [[f32; 3]; 3]) -> [f32; 3] {
    let first = Vec3::from_array(positions[0]);
    let second = Vec3::from_array(positions[1]);
    let third = Vec3::from_array(positions[2]);
    (second - first).cross(third - first).to_array()
}

fn normalized(vector: [f32; 3]) -> Option<[f32; 3]> {
    let held = Vec3::from_array(vector);
    let length = held.length();
    if length > 0.000001 {
        Some((held * (1.0 / length)).to_array())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morph_targets_charge_their_full_vertex_layout() {
        assert_eq!(MORPH_TARGET_VERTEX_BYTES, 40);
        let plain = charge(10, 0, 30, false);
        let morphed = charge(10, 1, 30, false);
        assert_eq!(morphed - plain, 10 * 40);
        let double = charge(10, 2, 30, false);
        assert_eq!(double - plain, 2 * 10 * 40);
        let skinned = charge(10, 1, 30, true);
        assert_eq!(
            skinned - morphed,
            10 * std::mem::size_of::<SkinVertex>() as u64
        );
        assert_eq!(
            charge(0, 4, 0, true),
            0,
            "an empty geometry charges no budget"
        );
    }

    #[test]
    fn morph_budget_boundary_rejects_one_byte_short() {
        let count = 1_000_000usize;
        let needed = charge(count, 1, 3 * count, false);
        let mut exact = needed;
        spend(&mut exact, needed, "the mesh").expect("the budget holds the exact charge");
        assert_eq!(exact, 0);
        let mut short = needed - 1;
        let error = spend(&mut short, needed, "the mesh").unwrap_err();
        assert!(error.contains("spans"), "{error}");
        assert_eq!(short, needed - 1);
        let with_morphs = charge(count, 1, 0, false);
        let without = charge(count, 0, 0, false);
        assert_eq!(
            with_morphs - without,
            count as u64 * MORPH_TARGET_VERTEX_BYTES as u64
        );
        assert!(with_morphs - without > count as u64 * 24);
    }
}

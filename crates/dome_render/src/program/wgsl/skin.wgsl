fn deformed(col0: vec4<f32>, col1: vec4<f32>, col2: vec4<f32>, col3: vec4<f32>, point: vec4<f32>) -> vec4<f32> {
    return col0 * point.x + col1 * point.y + col2 * point.z + col3 * point.w;
}

fn blended(first: Joint, second: Joint, third: Joint, fourth: Joint, weights: vec4<f32>, point: vec4<f32>) -> vec4<f32> {
    return deformed(first.col0, first.col1, first.col2, first.col3, point) * weights.x
        + deformed(second.col0, second.col1, second.col2, second.col3, point) * weights.y
        + deformed(third.col0, third.col1, third.col2, third.col3, point) * weights.z
        + deformed(fourth.col0, fourth.col1, fourth.col2, fourth.col3, point) * weights.w;
}

struct Placed {
    position: vec4<f32>,
    normal: vec4<f32>,
    tangent: vec4<f32>,
}

fn posed(held: Instance, vertex: u32, base: u32, rest: vec4<f32>, normal: vec4<f32>, tangent: vec4<f32>) -> Placed {
    var displaced = rest;
    var displaced_normal = normal;
    var displaced_tangent = tangent;
    if held.morph_count > 0u {
        var level = 0u;
        if held.lod_counts.y > 0u && vertex >= held.lod_firsts.y {
            level = 1u;
        }
        if held.lod_counts.z > 0u && vertex >= held.lod_firsts.z {
            level = 2u;
        }
        if held.lod_counts.w > 0u && vertex >= held.lod_firsts.w {
            level = 3u;
        }
        let local = vertex - held.lod_firsts[level];
        let morph_base = held.morph_bases[level];
        for (var channel = 0u; channel < held.morph_count; channel = channel + 1u) {
            let delta = morphs[morph_base + local * 4u + channel];
            let scaled = held.morph_weights[channel];
            displaced += delta.position * scaled;
            displaced_normal += delta.normal * scaled;
            displaced_tangent += delta.tangent * scaled;
        }
    }
    if held.joints == 0u {
        return Placed(displaced, displaced_normal, displaced_tangent);
    }
    let skin = unpack_skin(skins[held.skin + (vertex - held.vertex)]);
    let at = held.palette + base;
    let first = palette[at + skin.joints.x];
    let second = palette[at + skin.joints.y];
    let third = palette[at + skin.joints.z];
    let fourth = palette[at + skin.joints.w];
    return Placed(
        blended(first, second, third, fourth, skin.weights, displaced),
        blended(first, second, third, fourth, skin.weights, displaced_normal),
        blended(first, second, third, fourth, skin.weights, displaced_tangent),
    );
}

fn placed(held: Instance, vertex: u32, base: u32, rest: vec4<f32>, normal: vec4<f32>, tangent: vec4<f32>) -> Placed {
    let posing = posed(held, vertex, base, rest, normal, tangent);
    if held.joints != 0u {
        return posing;
    }
    return Placed(
        deformed(held.model0, held.model1, held.model2, held.model3, posing.position),
        turned(held.normal0, held.normal1, held.normal2, posing.normal),
        turned(held.normal0, held.normal1, held.normal2, posing.tangent),
    );
}

fn placed_position(held: Instance, vertex: u32, base: u32, rest: vec4<f32>) -> vec4<f32> {
    let posing = posed(held, vertex, base, rest, vec4<f32>(0.0, 0.0, 0.0, 0.0), vec4<f32>(0.0, 0.0, 0.0, 0.0));
    if held.joints != 0u {
        return posing.position;
    }
    return deformed(held.model0, held.model1, held.model2, held.model3, posing.position);
}

fn placed_previous(held: Instance, vertex: u32, base: u32, rest: vec4<f32>) -> vec4<f32> {
    let posing = posed(held, vertex, base, rest, vec4<f32>(0.0, 0.0, 0.0, 0.0), vec4<f32>(0.0, 0.0, 0.0, 0.0));
    if held.joints != 0u {
        return posing.position;
    }
    return deformed(held.previous0, held.previous1, held.previous2, held.previous3, posing.position);
}
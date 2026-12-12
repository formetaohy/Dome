fn cross3(left: vec4<f32>, right: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        left.y * right.z - left.z * right.y,
        left.z * right.x - left.x * right.z,
        left.x * right.y - left.y * right.x,
        0.0,
    );
}

fn irradiance_low(c0: vec4<f32>, c1: vec4<f32>, c2: vec4<f32>, c3: vec4<f32>, normal: vec4<f32>) -> vec4<f32> {
    return c0 * 0.282095
        + c1 * (0.488603 * normal.y)
        + c2 * (0.488603 * normal.z)
        + c3 * (0.488603 * normal.x);
}

fn irradiance_high(
    c4: vec4<f32>,
    c5: vec4<f32>,
    c6: vec4<f32>,
    c7: vec4<f32>,
    c8: vec4<f32>,
    normal: vec4<f32>,
) -> vec4<f32> {
    let x = normal.x;
    let y = normal.y;
    let z = normal.z;
    return c4 * (1.092548 * x * y)
        + c5 * (1.092548 * y * z)
        + c6 * (0.315392 * (3.0 * z * z - 1.0))
        + c7 * (1.092548 * x * z)
        + c8 * (0.546274 * (x * x - y * y));
}

fn split_sum(f0: f32, split: vec4<f32>) -> f32 {
    let first = f0 * split.x + split.y;
    let energy = 1.0 - (split.x + split.y);
    let average = f0 + (1.0 - f0) * 0.047619;
    return first + first * energy * average / max(1.0 - energy * average, 0.0001);
}

fn pbr(
    normal: vec4<f32>,
    view: vec4<f32>,
    light: vec4<f32>,
    base: vec4<f32>,
    metallic: f32,
    roughness: f32,
) -> vec4<f32> {
    let pi = PI;
    let n_dot_v = max(dot3(normal, view), 0.0001);
    let n_dot_l = max(dot3(normal, light), 0.0);
    let albedo = vec4<f32>(
        base.x * (1.0 - metallic),
        base.y * (1.0 - metallic),
        base.z * (1.0 - metallic),
        1.0,
    );
    let f0 = vec4<f32>(
        0.04 + (base.x - 0.04) * metallic,
        0.04 + (base.y - 0.04) * metallic,
        0.04 + (base.z - 0.04) * metallic,
        1.0,
    );
    let half = normalized(vec4<f32>(
        view.x + light.x,
        view.y + light.y,
        view.z + light.z,
        0.0,
    ));
    let n_dot_h = max(dot3(normal, half), 0.0);
    let v_dot_h = max(dot3(view, half), 0.0);
    let alpha = max(roughness * roughness, 0.0025);
    let alpha2 = alpha * alpha;
    let denominator = n_dot_h * n_dot_h * (alpha2 - 1.0) + 1.0;
    let distribution = alpha2 / (pi * denominator * denominator);
    let k = (roughness + 1.0) * (roughness + 1.0) * 0.125;
    let geometry =
        n_dot_v * n_dot_l / ((n_dot_v * (1.0 - k) + k) * (n_dot_l * (1.0 - k) + k) + 0.0001);
    let fresnel_power = pow(1.0 - v_dot_h, 5.0);
    let fresnel = vec4<f32>(
        f0.x + (1.0 - f0.x) * fresnel_power,
        f0.y + (1.0 - f0.y) * fresnel_power,
        f0.z + (1.0 - f0.z) * fresnel_power,
        0.0,
    );
    let specular = vec4<f32>(
        distribution * geometry * fresnel.x / (4.0 * n_dot_v * n_dot_l + 0.0001),
        distribution * geometry * fresnel.y / (4.0 * n_dot_v * n_dot_l + 0.0001),
        distribution * geometry * fresnel.z / (4.0 * n_dot_v * n_dot_l + 0.0001),
        0.0,
    );
    let diffuse = vec4<f32>(
        (1.0 - fresnel.x) * albedo.x / pi,
        (1.0 - fresnel.y) * albedo.y / pi,
        (1.0 - fresnel.z) * albedo.z / pi,
        0.0,
    );
    return vec4<f32>(
        diffuse.x + specular.x,
        diffuse.y + specular.y,
        diffuse.z + specular.z,
        0.0,
    );
}

fn encoded_fixed(value: f32, ceiling: f32) -> u32 {
    return u32(min(max(floor(value + 0.5), 0.0), ceiling));
}

fn encoded_byte(value: f32) -> u32 {
    return encoded_fixed(value, 255.0);
}

fn encoded_color(red: f32, green: f32, blue: f32) -> u32 {
    let peak = max(max(red, green), blue);
    let exponent = min(max((bitcast<u32>(peak) >> 23u) & 255u, 8u), 253u) + 2u;
    let unit = 255.0 / bitcast<f32>((exponent - 1u) << 23u);
    return (exponent << 24u)
        | (encoded_byte(red * unit) << 16u)
        | (encoded_byte(green * unit) << 8u)
        | encoded_byte(blue * unit);
}

fn optical(climb: f32, low: f32, span: f32, scale: f32) -> f32 {
    let flat = span * exp(0.0 - low / scale);
    let slanted =
        (span * scale / climb) * (exp(0.0 - low / scale) - exp(0.0 - (low + climb) / scale));
    return select(slanted, flat, abs(climb) < 0.001);
}

fn seen_fraction(reach: f32, span: f32) -> f32 {
    let limit = reach * (1.0 + PROBE_REACH_BIAS) + PROBE_REACH_SLACK;
    let band = max(reach * PROBE_REACH_BAND, PROBE_REACH_SLACK);
    return clamped((limit - span) / band, 0.0, 1.0);
}

fn box_projected(position: vec4<f32>, direction: vec4<f32>, extent: vec4<f32>) -> vec4<f32> {
    var nearest = 1.0e30;
    var hit = true;
    if abs(direction.x) > 0.00001 {
        let bound = select(extent.x, -extent.x, direction.x < 0.0);
        let travel = (bound - position.x) / direction.x;
        if travel > 0.0 {
            nearest = min(nearest, travel);
        }
    } else if abs(position.x) > extent.x {
        hit = false;
    }
    if abs(direction.y) > 0.00001 {
        let bound = select(extent.y, -extent.y, direction.y < 0.0);
        let travel = (bound - position.y) / direction.y;
        if travel > 0.0 {
            nearest = min(nearest, travel);
        }
    } else if abs(position.y) > extent.y {
        hit = false;
    }
    if abs(direction.z) > 0.00001 {
        let bound = select(extent.z, -extent.z, direction.z < 0.0);
        let travel = (bound - position.z) / direction.z;
        if travel > 0.0 {
            nearest = min(nearest, travel);
        }
    } else if abs(position.z) > extent.z {
        hit = false;
    }
    if hit && nearest < 1.0e29 {
        return normalized(vec4<f32>(
            position.x + direction.x * nearest,
            position.y + direction.y * nearest,
            position.z + direction.z * nearest,
            0.0,
        ));
    }
    return direction;
}

fn compared(shadows: texture_depth_2d, shadower: sampler_comparison, at: vec2<f32>, depth: f32) -> f32 {
    return textureSampleCompareLevel(shadows, shadower, at, depth);
}

fn shadowed(
    shadows: texture_depth_2d,
    shadower: sampler_comparison,
    at: vec2<f32>,
    depth: f32,
    texel: f32,
    low: vec2<f32>,
    high: vec2<f32>,
) -> f32 {
    let left = clamped(at.x - texel, low.x, high.x);
    let right = clamped(at.x + texel, low.x, high.x);
    let down = clamped(at.y - texel, low.y, high.y);
    let up = clamped(at.y + texel, low.y, high.y);
    let x = clamped(at.x, low.x, high.x);
    let y = clamped(at.y, low.y, high.y);
    let total = compared(shadows, shadower, vec2<f32>(left, down), depth)
        + compared(shadows, shadower, vec2<f32>(x, down), depth)
        + compared(shadows, shadower, vec2<f32>(right, down), depth)
        + compared(shadows, shadower, vec2<f32>(left, y), depth)
        + compared(shadows, shadower, vec2<f32>(x, y), depth)
        + compared(shadows, shadower, vec2<f32>(right, y), depth)
        + compared(shadows, shadower, vec2<f32>(left, up), depth)
        + compared(shadows, shadower, vec2<f32>(x, up), depth)
        + compared(shadows, shadower, vec2<f32>(right, up), depth);
    return total * (1.0 / 9.0);
}

fn cascade_band(index: u32) -> vec2<f32> {
    var near = view[0u].near;
    for (var level = 1u; level <= index; level = level + 1u) {
        near = cascades[level - 1u].split;
    }
    return vec2<f32>(near, cascades[index].split);
}

fn fetch_moments(uv: vec2<f32>, page_origin: vec2<u32>) -> vec2<f32> {
    let size = vec2<f32>(f32(POOL_SIZE), f32(POOL_SIZE));
    let coord = uv * size - vec2<f32>(0.5);
    let base = floor(coord);
    let frac = coord - base;
    let low_page = vec2<i32>(i32(page_origin.x), i32(page_origin.y));
    let high_page = low_page + vec2<i32>(i32(PAGE_TEXELS) - 1);
    let base_i = vec2<i32>(i32(base.x), i32(base.y));
    let c00 = clamp(base_i, low_page, high_page);
    let c10 = clamp(base_i + vec2<i32>(1, 0), low_page, high_page);
    let c01 = clamp(base_i + vec2<i32>(0, 1), low_page, high_page);
    let c11 = clamp(base_i + vec2<i32>(1, 1), low_page, high_page);
    let m00 = textureLoad(moments, c00, 0).xy;
    let m10 = textureLoad(moments, c10, 0).xy;
    let m01 = textureLoad(moments, c01, 0).xy;
    let m11 = textureLoad(moments, c11, 0).xy;
    return mix(mix(m00, m10, frac.x), mix(m01, m11, frac.x), frac.y);
}

fn chebyshev(moments: vec2<f32>, depth: f32) -> f32 {
    if depth <= moments.x {
        return 1.0;
    }
    let variance = max(moments.y - moments.x * moments.x, VSM_MIN_VARIANCE);
    let delta = depth - moments.x;
    return clamp(variance / (variance + delta * delta), 0.0, 1.0);
}

fn cascade_visibility_vsm(
    held: Cascade,
    position: vec4<f32>,
    unit: vec4<f32>,
    incidence: f32,
    vertical: f32,
) -> f32 {
    let offset = held.texel * 2.0;
    let offset_position = vec4<f32>(
        position.x + unit.x * offset,
        position.y + unit.y * offset,
        position.z + unit.z * offset,
        1.0,
    );
    let placed = held.clip0 * offset_position.x
        + held.clip1 * offset_position.y
        + held.clip2 * offset_position.z
        + held.clip3 * offset_position.w;
    if placed.w <= 0.0 {
        return 1.0;
    }
    let inverse = 1.0 / placed.w;
    let local = vec2<f32>(
        placed.x * inverse * 0.5 + 0.5,
        placed.y * inverse * vertical + 0.5,
    );
    if local.x < 0.0 || local.x > 1.0 || local.y < 0.0 || local.y > 1.0 {
        return 1.0;
    }
    let pages_x = u32(held.atlas.x + 0.5);
    let base = u32(held.atlas.y + 0.5);
    let page_coord = vec2<u32>(min(vec2<u32>(local * f32(pages_x)), vec2<u32>(pages_x - 1u)));
    let entry = shadow_pages[base + page_coord.y * pages_x + page_coord.x];
    let phys_plus = entry & 0xFFFFu;
    if phys_plus == 0u || (entry >> 16u) != (held.pad0 & 0xFFFFu) {
        return 1.0;
    }
    let phys = phys_plus - 1u;
    let pool_pages_x = u32(POOL_SIZE) / u32(PAGE_TEXELS);
    let page_origin = vec2<u32>(phys % pool_pages_x, phys / pool_pages_x) * u32(PAGE_TEXELS);
    let in_page = fract(local * f32(pages_x));
    let phys_uv = (vec2<f32>(page_origin) + in_page * f32(PAGE_TEXELS) + vec2<f32>(0.5)) / f32(POOL_SIZE);
    let slope = sqrt(max(0.0, 1.0 - incidence * incidence)) / max(incidence, 0.1);
    let depth = placed.z * inverse - 0.0005 - held.texel / held.depth_span * slope;
    return chebyshev(fetch_moments(phys_uv, page_origin), depth);
}

fn cascade_visibility_depth(
    held: Cascade,
    position: vec4<f32>,
    unit: vec4<f32>,
    incidence: f32,
    vertical: f32,
) -> f32 {
    let offset = held.texel * 2.0;
    let offset_position = vec4<f32>(
        position.x + unit.x * offset,
        position.y + unit.y * offset,
        position.z + unit.z * offset,
        1.0,
    );
    let placed = held.clip0 * offset_position.x
        + held.clip1 * offset_position.y
        + held.clip2 * offset_position.z
        + held.clip3 * offset_position.w;
    let inverse = 1.0 / placed.w;
    let local = vec2<f32>(
        placed.x * inverse * 0.5 + 0.5,
        placed.y * inverse * vertical + 0.5,
    );
    let atlas = held.atlas;
    let low = vec2<f32>(
        atlas.x + held.atlas_texel * 0.5,
        atlas.y + held.atlas_texel * 0.5,
    );
    let high = vec2<f32>(
        atlas.x + atlas.z - held.atlas_texel * 0.5,
        atlas.y + atlas.z - held.atlas_texel * 0.5,
    );
    let at = vec2<f32>(atlas.x + local.x * atlas.z, atlas.y + local.y * atlas.z);
    let slope = sqrt(max(0.0, 1.0 - incidence * incidence)) / max(incidence, 0.1);
    let depth = placed.z * inverse - 0.0005 - held.texel / held.depth_span * slope;
    let outside = local.x < 0.0 || local.x > 1.0 || local.y < 0.0 || local.y > 1.0;
    return select(
        shadowed(shadows, shadower, at, depth, held.atlas_texel, low, high),
        1.0,
        outside,
    );
}

fn cascade_visibility(
    held: Cascade,
    position: vec4<f32>,
    unit: vec4<f32>,
    incidence: f32,
    vertical: f32,
) -> f32 {
    if held.atlas.w > 0.0 {
        return cascade_visibility_vsm(held, position, unit, incidence, vertical);
    }
    return cascade_visibility_depth(held, position, unit, incidence, vertical);
}

fn sun_visibility(position: vec4<f32>, unit: vec4<f32>, incidence: f32, reach: f32) -> f32 {
    var index = 0u;
    for (var level = 0u; level < SHADOW_CASCADES - 1u; level = level + 1u) {
        if reach > cascades[level].split {
            index = level + 1u;
        }
    }
    let vertical = light[0u].vertical;
    let band = cascade_band(index);
    var visibility = cascade_visibility(cascades[index], position, unit, incidence, vertical);
    let fade = (band.y - band.x) * SHADOW_CASCADE_FADE;
    let weight = smoothstep(band.y - fade, band.y, reach);
    if weight > 0.0 {
        var next = 1.0;
        if index + 1u < SHADOW_CASCADES {
            next = cascade_visibility(cascades[index + 1u], position, unit, incidence, vertical);
        }
        visibility = mix(visibility, next, weight);
    }
    return visibility;
}

fn point_compared(
    atlas: texture_depth_2d,
    atlas_sampler: sampler_comparison,
    at: vec2<f32>,
    depth: f32,
) -> f32 {
    return textureSampleCompareLevel(atlas, atlas_sampler, at, depth);
}

fn point_visible(
    atlas: texture_depth_2d,
    atlas_sampler: sampler_comparison,
    fragment: vec4<f32>,
    center: vec4<f32>,
    shadow: vec4<f32>,
    slope: f32,
) -> f32 {
    let origin = shadow.x;
    let scale = shadow.y;
    let near = shadow.z;
    let far = shadow.w;
    if origin < 0.0 {
        return 1.0;
    }
    let dx = fragment.x - center.x;
    let dy = fragment.y - center.y;
    let dz = fragment.z - center.z;
    let across = abs(dx);
    let rising = abs(dy);
    let forward = abs(dz);
    var index = 0.0;
    var horizontal = -dz;
    var sideways = -dy;
    var major = across;
    if across >= rising && across >= forward {
        if dx < 0.0 {
            index = 1.0;
            horizontal = dz;
        }
    } else if rising >= forward {
        major = rising;
        index = 2.0;
        horizontal = dx;
        sideways = dz;
        if dy < 0.0 {
            index = 3.0;
            sideways = -dz;
        }
    } else {
        major = forward;
        index = 4.0;
        horizontal = dx;
        sideways = -dy;
        if dz < 0.0 {
            index = 5.0;
            horizontal = -dx;
        }
    }
    let span = max(major, 0.000001);
    let margin = 0.5 / f32(POINT_SHADOW_SIDE);
    let left = clamped(0.5 + 0.5 * horizontal / span, margin, 1.0 - margin);
    let top = clamped(0.5 - 0.5 * sideways / span, margin, 1.0 - margin);
    let at = vec2<f32>((index + left) * (1.0 / f32(CUBE_FACES)), origin + top * scale);
    let texel = vec2<f32>((1.0 / f32(CUBE_FACES)) / f32(POINT_SHADOW_SIDE), scale / f32(POINT_SHADOW_SIDE));
    let low = vec2<f32>(index * (1.0 / f32(CUBE_FACES)) + texel.x * 0.5, origin + texel.y * 0.5);
    let high = vec2<f32>(
        (index + 1.0) * (1.0 / f32(CUBE_FACES)) - texel.x * 0.5,
        origin + scale - texel.y * 0.5,
    );
    let bias = span * (2.0 / f32(POINT_SHADOW_SIDE)) * (1.5 + 2.0 * slope);
    let reach = max(span - bias, near * 0.5);
    let depth = (far * near / reach - far) / (near - far);
    let left_x = clamped(at.x - texel.x, low.x, high.x);
    let right_x = clamped(at.x + texel.x, low.x, high.x);
    let down_y = clamped(at.y - texel.y, low.y, high.y);
    let up_y = clamped(at.y + texel.y, low.y, high.y);
    let total = point_compared(atlas, atlas_sampler, vec2<f32>(left_x, down_y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(at.x, down_y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(right_x, down_y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(left_x, at.y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(at.x, at.y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(right_x, at.y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(left_x, up_y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(at.x, up_y), depth)
        + point_compared(atlas, atlas_sampler, vec2<f32>(right_x, up_y), depth);
    return total * (1.0 / 9.0);
}

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) placed: vec4<f32>,
    @location(1) oriented: vec4<f32>,
    @location(2) tinted: vec4<f32>,
    @location(3) carried: vec4<f32>,
    @location(4) second: vec2<f32>,
    @location(5) @interpolate(flat) mirrored: u32,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> VertexOut {
    let index = visible[instance];
    let held = instances[index];
    let camera = view[0u];
    let travel = motion[0u];
    let source = unpack_vertex(vertices[vertex]);
    let rest = source.position;
    let resting = source.normal;
    let material = f32(held.material);
    var out: VertexOut;
    out.tinted = vec4<f32>(
        held.tint.x,
        held.tint.y,
        held.tint.z,
        select(material, -(material + 1.0), index == camera.highlight),
    );
    let place = placed(held, vertex, camera.palette_base, rest, resting);
    let moved = place.position;
    let oriented = place.normal;
    out.position = camera.clip0 * moved.x
        + camera.clip1 * moved.y
        + camera.clip2 * moved.z
        + camera.clip3;
    out.placed = vec4<f32>(moved.x, moved.y, moved.z, source.uv.x);
    out.oriented = vec4<f32>(oriented.x, oriented.y, oriented.z, source.uv.y);
    out.second = source.uv1;
    out.mirrored = held.mirrored;
    let earlier_world = placed_previous(held, vertex, travel.previous, rest);
    let earlier_clip = travel.previous0 * earlier_world.x
        + travel.previous1 * earlier_world.y
        + travel.previous2 * earlier_world.z
        + travel.previous3 * earlier_world.w;
    let current_inverse = 1.0 / max(out.position.w, 0.0001);
    let earlier_inverse = 1.0 / max(earlier_clip.w, 0.0001);
    out.carried = vec4<f32>(
        out.position.x * current_inverse * 0.5 + 0.5,
        out.position.y * current_inverse * camera.vertical + 0.5,
        earlier_clip.x * earlier_inverse * 0.5 + 0.5,
        earlier_clip.y * earlier_inverse * camera.vertical + 0.5,
    );
    return out;
}
struct FragmentIn {
    @builtin(front_facing) facing: bool,
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec4<f32>,
    @location(1) surface: vec4<f32>,
    @location(2) shaded: vec4<f32>,
    @location(3) carried: vec4<f32>,
    @location(4) second: vec2<f32>,
    @location(5) @interpolate(flat) mirrored: u32,
}

struct FragmentOut {
    @location(0) color: vec4<f32>,
    @location(1) motion: vec4<f32>,
}

@fragment
fn fragment(input: FragmentIn) -> FragmentOut {
    let held = shaded(input);
    return FragmentOut(held.color, held.motion);
}

@fragment
fn capturing(input: FragmentIn) -> @location(0) vec4<f32> {
    return shaded(input).color;
}

struct Shaded {
    color: vec4<f32>,
    motion: vec4<f32>,
}

fn point_term(
    position: vec4<f32>,
    normal: vec4<f32>,
    eye_direction: vec4<f32>,
    base: vec4<f32>,
    metallic: f32,
    roughness: f32,
    light: u32,
) -> vec4<f32> {
    let at = light * POINT_LIGHT_WORDS;
    let point = vec4<f32>(
        bitcast<f32>(point_light[at]),
        bitcast<f32>(point_light[at + 1u]),
        bitcast<f32>(point_light[at + 2u]),
        bitcast<f32>(point_light[at + 3u]),
    );
    let radiance = vec4<f32>(
        bitcast<f32>(point_light[at + 4u]),
        bitcast<f32>(point_light[at + 5u]),
        bitcast<f32>(point_light[at + 6u]),
        0.0,
    );
    let shadow = vec4<f32>(
        bitcast<f32>(point_light[at + 8u]),
        bitcast<f32>(point_light[at + 9u]),
        bitcast<f32>(point_light[at + 10u]),
        bitcast<f32>(point_light[at + 11u]),
    );
    let delta = vec4<f32>(
        point.x - position.x,
        point.y - position.y,
        point.z - position.z,
        0.0,
    );
    let distance2 = dot3(delta, delta);
    let distance = sqrt(distance2);
    let direction = delta * (1.0 / max(distance, 0.0001));
    let n_dot_l = max(dot3(normal, direction), 0.0);
    let falloff = max(0.0, 1.0 - pow(distance / point.w, 4.0));
    if n_dot_l <= 0.0 || falloff <= 0.0 {
        return vec4<f32>(0.0);
    }
    let attenuation = falloff * falloff / max(distance2, 0.0001);
    let slope = sqrt(max(0.0, 1.0 - n_dot_l * n_dot_l)) / max(n_dot_l, 0.2);
    let visible = point_visible(
        point_shadows,
        point_shadower,
        position,
        vec4<f32>(point.x, point.y, point.z, 0.0),
        shadow,
        slope,
    );
    let term = pbr(normal, eye_direction, direction, base, metallic, roughness);
    let shaded = n_dot_l * attenuation * visible;
    return vec4<f32>(
        term.x * radiance.x * shaded,
        term.y * radiance.y * shaded,
        term.z * radiance.z * shaded,
        0.0,
    );
}

fn shaded(input: FragmentIn) -> Shaded {
    let position = input.world;
    let direction = input.surface;
    let tint = input.shaded;
    let stored = tint.w;
    let marked = stored < 0.0;
    let material = u32(abs(stored) + 0.5) - select(0u, 1u, marked);
    let camera = view[0u];
    let projected = camera.clip0 * position.x
        + camera.clip1 * position.y
        + camera.clip2 * position.z
        + camera.clip3;
    let screen = vec2<f32>(
        projected.x / projected.w * 0.5 + 0.5,
        projected.y / projected.w * camera.vertical + 0.5,
    );
    let reach = (position.x - camera.eye.x) * camera.forward.x
        + (position.y - camera.eye.y) * camera.forward.y
        + (position.z - camera.eye.z) * camera.forward.z;
    let entry = materials[material];
    let lamp = light[0u];
    let first = vec2<f32>(position.w, direction.w);
    let second = input.second;
    let geometric = normalized(direction);
    let eye_direction = normalized(vec4<f32>(
        camera.eye.x - position.x,
        camera.eye.y - position.y,
        camera.eye.z - position.z,
        0.0,
    ));
    let sampled = sampled_texture(entry.base_color_texture, first, second);
    let base = vec4<f32>(
        sampled.x * tint.x * entry.base_color.x,
        sampled.y * tint.y * entry.base_color.y,
        sampled.z * tint.z * entry.base_color.z,
        sampled.w * entry.base_color.w,
    );
    let coverage = clamped(base.w, 0.0, 1.0);
    let properties = sampled_texture(entry.metallic_roughness_texture, first, second);
    let metallic = clamped(entry.metallic * properties.z, 0.0, 1.0);
    let roughness = clamped(entry.roughness * properties.y, 0.045, 1.0);
    let position_dx = dpdx(position);
    let position_dy = dpdy(position);
    let uv_dx = dpdx(placed_uv(entry.normal_texture, first, second));
    let uv_dy = dpdy(placed_uv(entry.normal_texture, first, second));
    let perpendicular_y = cross3(
        vec4<f32>(position_dy.x, position_dy.y, position_dy.z, 0.0),
        geometric,
    );
    let perpendicular_x = cross3(
        geometric,
        vec4<f32>(position_dx.x, position_dx.y, position_dx.z, 0.0),
    );
    let tangent = normalized(perpendicular_y * uv_dx.x + perpendicular_x * uv_dy.x);
    let bitangent = normalized(perpendicular_y * uv_dx.y + perpendicular_x * uv_dy.y);
    let mapped = sampled_texture(entry.normal_texture, first, second);
    let scaled = vec4<f32>(
        (mapped.x * 2.0 - 1.0) * entry.normal_scale,
        (mapped.y * 2.0 - 1.0) * entry.normal_scale,
        mapped.z * 2.0 - 1.0,
        0.0,
    );
    let flipped = entry.double_sided != 0u && input.facing == (input.mirrored != 0u);
    let unit = select(geometric, -geometric, flipped);
    let normal = normalized(tangent * scaled.x + bitangent * scaled.y + unit * scaled.z);
    if masked(entry, sampled) {
        discard;
    }
    let albedo = vec4<f32>(
        base.x * (1.0 - metallic),
        base.y * (1.0 - metallic),
        base.z * (1.0 - metallic),
        1.0,
    );
    let f0 = vec4<f32>(
        0.04 + (base.x - 0.04) * metallic,
        0.04 + (base.y - 0.04) * metallic,
        0.04 + (base.z - 0.04) * metallic,
        1.0,
    );
    let travel = lamp.direction;
    let sun_direction = vec4<f32>(-travel.x, -travel.y, -travel.z, 0.0);
    let incidence = max(dot3(normal, sun_direction), 0.0);
    var sun = vec4<f32>(0.0);
    if incidence > 0.0 {
        let visibility = sun_visibility(position, unit, incidence, reach);
        let direct = pbr(
            normal,
            eye_direction,
            sun_direction,
            base,
            metallic,
            roughness,
        );
        sun = vec4<f32>(
            direct.x * lamp.radiance.x * incidence * visibility,
            direct.y * lamp.radiance.y * incidence * visibility,
            direct.z * lamp.radiance.z * incidence * visibility,
            0.0,
        );
    }
    let occlusion = sampled_texture(entry.occlusion_texture, first, second);
    let openness = 1.0 + entry.occlusion_strength * (occlusion.x - 1.0);
    let view_dot = dot3(normal, eye_direction);
    let glint = clamped(
        pow(max(view_dot + openness, 0.0001), exp2(-16.0 * roughness - 1.0)) - 1.0 + openness,
        0.0,
        1.0,
    );
    let reflected = normalized(vec4<f32>(
        normal.x * 2.0 * view_dot - eye_direction.x,
        normal.y * 2.0 * view_dot - eye_direction.y,
        normal.z * 2.0 * view_dot - eye_direction.z,
        0.0,
    ));
    let environment_normal = turned(
        lamp.environment0,
        lamp.environment1,
        lamp.environment2,
        normal,
    );
    let environment_reflected = turned(
        lamp.environment0,
        lamp.environment1,
        lamp.environment2,
        reflected,
    );
    let prefiltered = textureSampleLevel(
        radiance,
        radiance_sampler,
        equirect(environment_reflected),
        roughness * lamp.levels,
    );
    let split = textureSample(brdf, brdf_sampler, vec2<f32>(max(view_dot, 0.0001), roughness));
    let environment_specular = vec4<f32>(
        prefiltered.x * split_sum(f0.x, split),
        prefiltered.y * split_sum(f0.y, split),
        prefiltered.z * split_sum(f0.z, split),
        0.0,
    );
    let environment_diffuse = max(
        (irradiance_low(
            lamp.irradiance0,
            lamp.irradiance1,
            lamp.irradiance2,
            lamp.irradiance3,
            environment_normal,
        ) + irradiance_high(
            lamp.irradiance4,
            lamp.irradiance5,
            lamp.irradiance6,
            lamp.irradiance7,
            lamp.irradiance8,
            environment_normal,
        )) * albedo
            * (1.0 / PI),
        vec4<f32>(0.0),
    );
    let global_ambient = environment_diffuse * (lamp.intensity * openness)
        + environment_specular * (lamp.intensity * glint);
    var local_red = 0.0;
    var local_green = 0.0;
    var local_blue = 0.0;
    var local_weight = 0.0;
    for (var index = 0u; index < lamp.probes; index = index + 1u) {
        let held = probes[index];
        let relative = vec4<f32>(
            position.x - held.center.x,
            position.y - held.center.y,
            position.z - held.center.z,
            0.0,
        );
        let local = turned(held.inverse0, held.inverse1, held.inverse2, relative);
        let inward = min(
            held.extent.x - abs(local.x),
            min(held.extent.y - abs(local.y), held.extent.z - abs(local.z)),
        );
        let weight = smoothstep(0.0, 1.0, inward / held.center.w);
        if weight > 0.0 {
            let local_normal =
                normalized(turned(held.inverse0, held.inverse1, held.inverse2, normal));
            let local_reflected = normalized(turned(
                held.inverse0,
                held.inverse1,
                held.inverse2,
                reflected,
            ));
            let span = length3(relative);
            let seen_normal = seen_fraction(
                textureSampleLevel(
                    probe_textures[held.reach],
                    probe_samplers[held.sampler],
                    equirect(local_normal),
                    0.0,
                ).x,
                span,
            );
            let seen_reflected = seen_fraction(
                textureSampleLevel(
                    probe_textures[held.reach],
                    probe_samplers[held.sampler],
                    equirect(local_reflected),
                    0.0,
                ).x,
                span,
            );
            let seen = max(seen_normal, seen_reflected);
            let corrected = box_projected(local, local_reflected, held.extent);
            let held_radiance = textureSampleLevel(
                probe_textures[held.texture],
                probe_samplers[held.sampler],
                equirect(corrected),
                roughness * held.levels,
            );
            let held_diffuse = max(
                (irradiance_low(
                    held.irradiance0,
                    held.irradiance1,
                    held.irradiance2,
                    held.irradiance3,
                    local_normal,
                ) + irradiance_high(
                    held.irradiance4,
                    held.irradiance5,
                    held.irradiance6,
                    held.irradiance7,
                    held.irradiance8,
                    local_normal,
                )) * albedo
                    * (1.0 / PI),
                vec4<f32>(0.0),
            );
            let held_specular = vec4<f32>(
                held_radiance.x * split_sum(f0.x, split),
                held_radiance.y * split_sum(f0.y, split),
                held_radiance.z * split_sum(f0.z, split),
                0.0,
            );
            let scale = weight * held.extent.w;
            local_red += (held_diffuse.x * (openness * seen_normal)
                + held_specular.x * (glint * seen_reflected)) * scale;
            local_green += (held_diffuse.y * (openness * seen_normal)
                + held_specular.y * (glint * seen_reflected)) * scale;
            local_blue += (held_diffuse.z * (openness * seen_normal)
                + held_specular.z * (glint * seen_reflected)) * scale;
            local_weight += weight * seen;
        }
    }
    let local_coverage = clamped(local_weight, 0.0, 1.0);
    let local_scale = local_coverage / max(local_weight, 0.00001);
    let global_scale = 1.0 - local_coverage;
    let ambient = vec4<f32>(
        global_ambient.x * global_scale + local_red * local_scale,
        global_ambient.y * global_scale + local_green * local_scale,
        global_ambient.z * global_scale + local_blue * local_scale,
        0.0,
    );
    let glow = sampled_texture(entry.emissive_texture, first, second);
    let emissive = vec4<f32>(
        glow.x * entry.emissive.x,
        glow.y * entry.emissive.y,
        glow.z * entry.emissive.z,
        0.0,
    );
    var emitted = vec4<f32>(0.0);
    if camera.point_lights > 0u
        && camera.cluster_x > 0u
        && camera.cluster_y > 0u
        && camera.far > camera.near
    {
        let tile_x = u32(min(
            floor(screen.x * camera.view_width / f32(LIGHT_TILE)),
            f32(camera.cluster_x - 1u),
        ));
        let tile_y = u32(min(
            floor(screen.y * camera.view_height / f32(LIGHT_TILE)),
            f32(camera.cluster_y - 1u),
        ));
        let ratio = log(max(reach, camera.near) / camera.near) / log(camera.far / camera.near);
        var slice = u32(floor(ratio * f32(LIGHT_SLICES)));
        if slice >= LIGHT_SLICES {
            slice = LIGHT_SLICES - 1u;
        }
        let clustered = (slice * camera.cluster_y + tile_y) * camera.cluster_x + tile_x;
        let cluster_base = camera.cluster_offset + clustered * CLUSTER_RANGE_WORDS;
        var link = ranges[cluster_base];
        loop {
            if link == 0u {
                break;
            }
            let entry = link - 1u;
            emitted += point_term(
                position,
                normal,
                eye_direction,
                base,
                metallic,
                roughness,
                light_ids[entry * 2u],
            );
            link = light_ids[entry * 2u + 1u];
        }
    }
    let lit = vec4<f32>(
        sun.x + emitted.x + ambient.x + emissive.x,
        sun.y + emitted.y + ambient.y + emissive.y,
        sun.z + emitted.z + ambient.z + emissive.z,
        coverage,
    );
    let fog_travel = vec4<f32>(
        position.x - camera.eye.x,
        position.y - camera.eye.y,
        position.z - camera.eye.z,
        0.0,
    );
    let span_km = length3(fog_travel) * 0.001;
    let floor_km = max(min(camera.eye.y, position.y), 0.0) * 0.001;
    let climb_km = (position.y - camera.eye.y) * 0.001;
    let thin_depth = optical(climb_km, floor_km, span_km, 8.0);
    let haze_depth = optical(climb_km, floor_km, span_km, 1.2);
    let fog_extinction = vec4<f32>(
        lamp.rayleigh.x * thin_depth + (lamp.mie.x + lamp.absorption.x) * haze_depth,
        lamp.rayleigh.y * thin_depth + (lamp.mie.y + lamp.absorption.y) * haze_depth,
        lamp.rayleigh.z * thin_depth + (lamp.mie.z + lamp.absorption.z) * haze_depth,
        0.0,
    );
    let fog_through = vec4<f32>(
        exp(0.0 - fog_extinction.x),
        exp(0.0 - fog_extinction.y),
        exp(0.0 - fog_extinction.z),
        0.0,
    );
    let fog_toward = turned(
        lamp.environment0,
        lamp.environment1,
        lamp.environment2,
        vec4<f32>(
            0.0 - eye_direction.x,
            0.0 - eye_direction.y,
            0.0 - eye_direction.z,
            0.0,
        ),
    );
    let fog_sky = textureSampleLevel(
        radiance,
        radiance_sampler,
        equirect(fog_toward),
        min(1.0, lamp.levels),
    ) * lamp.intensity;
    let fogged = vec4<f32>(
        lit.x * fog_through.x + fog_sky.x * (1.0 - fog_through.x),
        lit.y * fog_through.y + fog_sky.y * (1.0 - fog_through.y),
        lit.z * fog_through.z + fog_sky.z * (1.0 - fog_through.z),
        coverage,
    );
    let marker = select(0.0, 1.0, marked);
    let blended = entry.alpha_mode == ALPHA_BLEND;
    if blended && coverage > 0.0 {
        let setup = settings[0u];
        let width = f32(setup.width);
        let height = f32(setup.height);
        let pixel_x = u32(clamp(input.position.x, 0.0, width - 1.0));
        let pixel_y = u32(clamp(input.position.y, 0.0, height - 1.0));
        let pixel = pixel_y * setup.width + pixel_x;
        let slot = atomicAdd(&control[OIT_CURSOR_WORD], 1u);
        if slot < atomicLoad(&control[OIT_CAPACITY_WORD]) {
            nodes[slot].depth = bitcast<u32>(reach);
            nodes[slot].color = encoded_color(fogged.x, fogged.y, fogged.z);
            nodes[slot].motion = pack2x16float(vec2<f32>(
                input.carried.z - input.carried.x,
                input.carried.w - input.carried.y,
            ));
            let byte = encoded_byte(coverage * f32(OIT_COVERAGE_SCALE));
            let previous = atomicExchange(&heads[pixel], slot + 1u);
            nodes[slot].link = (previous << OIT_COVERAGE_SHIFT) | byte;
        } else {
            atomicAdd(&control[OIT_OVERFLOW_WORD], 1u);
        }
    }
    return Shaded(
        vec4<f32>(
            select(fogged.x, fogged.x * coverage, blended),
            select(fogged.y, fogged.y * coverage, blended),
            select(fogged.z, fogged.z * coverage, blended),
            select(marker, coverage, blended),
        ),
        vec4<f32>(
            input.carried.z - input.carried.x,
            input.carried.w - input.carried.y,
            reach,
            1.0,
        ),
    );
}

fn pixel_jitter(at: vec2<f32>, frame: u32) -> f32 {
    var h = u32(at.x) * 374761393u + u32(at.y) * 668265263u + frame * 1442695041u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    return f32((h ^ (h >> 16u)) & 0xFFFFu) / 65535.0;
}

fn fresnel0_to_ior(f0: vec4<f32>) -> vec4<f32> {
    let root = sqrt(max(f0, vec4<f32>(0.0)));
    return (vec4<f32>(1.0) + root) / max(vec4<f32>(1.0) - root, vec4<f32>(0.001));
}

fn eval_sensitivity(opd: f32, shift: vec3<f32>) -> vec3<f32> {
    let phase = 2.0 * PI * opd * 1.0e-9;
    let val = vec3<f32>(5.4856e-13, 4.4201e-13, 5.2481e-13);
    let pos = vec3<f32>(1.6810e6, 1.7953e6, 2.2084e6);
    let variance = vec3<f32>(4.3278e9, 9.3046e9, 6.6121e9);
    var xyz = val
        * sqrt(2.0 * PI * variance)
        * cos(pos * phase + shift)
        * exp(-phase * phase * variance);
    xyz.x += 9.7470e-14 * sqrt(2.0 * PI * 4.5282e9) * cos(2.2399e6 * phase + shift.x)
        * exp(-4.5282e9 * phase * phase);
    xyz = xyz / 1.0685e-7;
    let to_rgb = mat3x3<f32>(
        vec3<f32>(3.2404542, -0.9692660, 0.0556434),
        vec3<f32>(-1.5371385, 1.8760108, -0.2040259),
        vec3<f32>(-0.4985314, 0.0415560, 1.0572252),
    );
    return to_rgb * xyz;
}

fn iridescent_fresnel(
    outside_ior: f32,
    film_ior: f32,
    base_f0: vec4<f32>,
    thickness: f32,
    cos_theta1: f32,
) -> vec4<f32> {
    let r0 = pow((film_ior - outside_ior) / (film_ior + outside_ior), 2.0);
    let r12 = r0 + (1.0 - r0) * pow(1.0 - cos_theta1, 5.0);
    let t121 = 1.0 - r12;
    let sin2 = pow(outside_ior / film_ior, 2.0) * (1.0 - cos_theta1 * cos_theta1);
    let cos2_sq = 1.0 - sin2;
    if (cos2_sq < 0.0) {
        return vec4<f32>(1.0);
    }
    let cos_theta2 = sqrt(cos2_sq);
    let base_ior = fresnel0_to_ior(base_f0 + vec4<f32>(0.0001));
    let ratio1 = (base_ior - vec4<f32>(film_ior)) / (base_ior + vec4<f32>(film_ior));
    let r1 = ratio1 * ratio1;
    let r23 = r1 + (vec4<f32>(1.0) - r1) * pow(1.0 - cos_theta2, 5.0);
    let phi12 = select(0.0, PI, film_ior < outside_ior);
    let phi21 = PI - phi12;
    var phi23 = vec3<f32>(0.0);
    if (base_ior.x < film_ior) {
        phi23.x = PI;
    }
    if (base_ior.y < film_ior) {
        phi23.y = PI;
    }
    if (base_ior.z < film_ior) {
        phi23.z = PI;
    }
    let phi = vec3<f32>(phi21) + phi23;
    let opd = 2.0 * film_ior * thickness * cos_theta2;
    let r123 = clamp(r12 * r23, vec4<f32>(0.00001), vec4<f32>(0.9999));
    let root123 = sqrt(r123);
    let rs = t121 * t121 * r23 / (vec4<f32>(1.0) - r123);
    var cm = rs - vec4<f32>(t121);
    var result = vec4<f32>(r12) + rs;
    for (var m = 1u; m <= 2u; m = m + 1u) {
        cm = cm * root123;
        let fm = f32(m);
        result += cm * 2.0 * vec4<f32>(eval_sensitivity(fm * opd, phi * fm), 0.0);
    }
    return max(result, vec4<f32>(0.0));
}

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

struct Brdf {
    diffuse: vec4<f32>,
    specular: vec4<f32>,
};

fn pbr(
    normal: vec4<f32>,
    view: vec4<f32>,
    light: vec4<f32>,
    base: vec4<f32>,
    metallic: f32,
    roughness: f32,
    dielectric: vec3<f32>,
    specular_scale: f32,
    clearcoat: f32,
    clearcoat_roughness: f32,
    clearcoat_normal: vec4<f32>,
    sheen_color: vec3<f32>,
    sheen_roughness: f32,
    anisotropy: f32,
    iridescence: f32,
    iridescence_ior: f32,
    iridescence_thickness: f32,
    tangent: vec4<f32>,
    bitangent: vec4<f32>,
) -> Brdf {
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
        dielectric.x + (base.x - dielectric.x) * metallic,
        dielectric.y + (base.y - dielectric.y) * metallic,
        dielectric.z + (base.z - dielectric.z) * metallic,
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
    var distribution: f32;
    var geometry: f32;
    if (anisotropy > 0.0) {
        let at_a = mix(alpha, 1.0, anisotropy * anisotropy);
        let ab_a = alpha;
        let a2 = at_a * ab_a;
        let t_dot_h = dot3(tangent, half);
        let b_dot_h = dot3(bitangent, half);
        let f_vec = vec3<f32>(ab_a * t_dot_h, at_a * b_dot_h, a2 * n_dot_h);
        let w2 = a2 / max(dot(f_vec, f_vec), 0.000001);
        distribution = a2 * w2 * w2 / pi;
        let t_dot_v = dot3(tangent, view);
        let b_dot_v = dot3(bitangent, view);
        let t_dot_l = dot3(tangent, light);
        let b_dot_l = dot3(bitangent, light);
        let ggx_v = n_dot_l * length(vec3<f32>(at_a * t_dot_v, ab_a * b_dot_v, n_dot_v));
        let ggx_l = n_dot_v * length(vec3<f32>(at_a * t_dot_l, ab_a * b_dot_l, n_dot_l));
        let visibility = clamp(0.5 / (ggx_v + ggx_l + 0.0001), 0.0, 1.0);
        geometry = visibility * 4.0 * n_dot_v * n_dot_l;
    } else {
        let alpha2 = alpha * alpha;
        let denominator = n_dot_h * n_dot_h * (alpha2 - 1.0) + 1.0;
        distribution = alpha2 / (pi * denominator * denominator);
        let k = (roughness + 1.0) * (roughness + 1.0) * 0.125;
        geometry =
            n_dot_v * n_dot_l / ((n_dot_v * (1.0 - k) + k) * (n_dot_l * (1.0 - k) + k) + 0.0001);
    }
    let fresnel_power = pow(1.0 - v_dot_h, 5.0);
    let fresnel = vec4<f32>(
        f0.x + (1.0 - f0.x) * fresnel_power,
        f0.y + (1.0 - f0.y) * fresnel_power,
        f0.z + (1.0 - f0.z) * fresnel_power,
        0.0,
    );
    var alpha_fresnel = fresnel;
    if (iridescence > 0.0) {
        let film = iridescent_fresnel(1.0, iridescence_ior, f0, iridescence_thickness, n_dot_v);
        alpha_fresnel = mix(fresnel, film, iridescence);
    }
    var specular = vec4<f32>(
        distribution * geometry * alpha_fresnel.x / (4.0 * n_dot_v * n_dot_l + 0.0001),
        distribution * geometry * alpha_fresnel.y / (4.0 * n_dot_v * n_dot_l + 0.0001),
        distribution * geometry * alpha_fresnel.z / (4.0 * n_dot_v * n_dot_l + 0.0001),
        0.0,
    );
    specular *= specular_scale;
    let cc_alpha = max(clearcoat_roughness * clearcoat_roughness, 0.0025);
    let cc_alpha2 = cc_alpha * cc_alpha;
    let cc_n_dot_h = max(dot3(clearcoat_normal, half), 0.0);
    let cc_n_dot_v = max(dot3(clearcoat_normal, view), 0.0001);
    let cc_n_dot_l = max(dot3(clearcoat_normal, light), 0.0);
    let cc_denominator = cc_n_dot_h * cc_n_dot_h * (cc_alpha2 - 1.0) + 1.0;
    let cc_distribution = cc_alpha2 / (pi * cc_denominator * cc_denominator);
    let cc_k = (clearcoat_roughness + 1.0) * (clearcoat_roughness + 1.0) * 0.125;
    let cc_geometry =
        cc_n_dot_v * cc_n_dot_l / ((cc_n_dot_v * (1.0 - cc_k) + cc_k) * (cc_n_dot_l * (1.0 - cc_k) + cc_k) + 0.0001);
    let cc_fresnel = 0.04 + 0.96 * fresnel_power;
    let cc_specular = cc_distribution * cc_geometry * cc_fresnel / (4.0 * cc_n_dot_v * cc_n_dot_l + 0.0001);
    specular = specular * (1.0 - clearcoat) + vec4<f32>(cc_specular * clearcoat);
    if (sheen_color.x + sheen_color.y + sheen_color.z > 0.0) {
        let alpha_g = max(sheen_roughness * sheen_roughness, 0.0025);
        let inv_r = 1.0 / alpha_g;
        let sin2_h = max(1.0 - n_dot_h * n_dot_h, 0.0);
        let sheen_d = (2.0 + inv_r) * pow(sin2_h, inv_r * 0.5) / (2.0 * pi);
        let sheen_v = 1.0 / (4.0 * (n_dot_l + n_dot_v - n_dot_l * n_dot_v) + 0.0001);
        let sheen = sheen_d * sheen_v;
        specular += vec4<f32>(sheen_color.x * sheen, sheen_color.y * sheen, sheen_color.z * sheen, 0.0);
    }
    var diffuse = vec4<f32>(
        (1.0 - fresnel.x) * albedo.x / pi,
        (1.0 - fresnel.y) * albedo.y / pi,
        (1.0 - fresnel.z) * albedo.z / pi,
        0.0,
    );
    if (iridescence > 0.0) {
        let alpha_max = max(alpha_fresnel.x, max(alpha_fresnel.y, alpha_fresnel.z));
        diffuse = vec4<f32>(albedo.x, albedo.y, albedo.z, 0.0) * ((1.0 - alpha_max) / pi);
    }
    return Brdf(diffuse, specular);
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

fn moment_at(
    coord: vec2<i32>,
    page_origin: vec2<i32>,
    page_coord: vec2<i32>,
    base: u32,
    generation: u32,
    pages_x: u32,
) -> vec2<f32> {
    let high_page = page_origin + vec2<i32>(i32(PAGE_TEXELS) - 1);
    let rel = coord - page_origin;
    var vpage = page_coord;
    var inside = rel;
    if rel.x < 0 {
        vpage.x -= 1;
        inside.x = i32(PAGE_TEXELS) - 1;
    } else if rel.x >= i32(PAGE_TEXELS) {
        vpage.x += 1;
        inside.x = 0;
    }
    if rel.y < 0 {
        vpage.y -= 1;
        inside.y = i32(PAGE_TEXELS) - 1;
    } else if rel.y >= i32(PAGE_TEXELS) {
        vpage.y += 1;
        inside.y = 0;
    }
    if vpage.x == page_coord.x && vpage.y == page_coord.y {
        return textureLoad(moments, clamp(coord, page_origin, high_page), 0).xy;
    }
    if vpage.x < 0 || vpage.y < 0 || vpage.x >= i32(pages_x) || vpage.y >= i32(pages_x) {
        return textureLoad(moments, clamp(coord, page_origin, high_page), 0).xy;
    }
    let entry = shadow_pages[base + u32(vpage.y) * pages_x + u32(vpage.x)];
    let phys_plus = entry & 0xFFFFu;
    if phys_plus == 0u || (entry >> 16u) != (generation & 0xFFFFu) {
        return textureLoad(moments, clamp(coord, page_origin, high_page), 0).xy;
    }
    let phys = phys_plus - 1u;
    let pool_pages_x = u32(POOL_SIZE) / u32(PAGE_TEXELS);
    let neighbor = vec2<i32>(
        i32(phys % pool_pages_x) * i32(PAGE_TEXELS),
        i32(phys / pool_pages_x) * i32(PAGE_TEXELS),
    );
    return textureLoad(moments, neighbor + inside, 0).xy;
}

fn fetch_moments(
    uv: vec2<f32>,
    page_origin: vec2<u32>,
    page_coord: vec2<u32>,
    base: u32,
    generation: u32,
    pages_x: u32,
) -> vec2<f32> {
    let size = vec2<f32>(f32(POOL_SIZE), f32(POOL_SIZE));
    let coord = uv * size - vec2<f32>(0.5);
    let base_cell = floor(coord);
    let frac = coord - base_cell;
    let origin_i = vec2<i32>(i32(page_origin.x), i32(page_origin.y));
    let coord_i = vec2<i32>(i32(base_cell.x), i32(base_cell.y));
    let page_i = vec2<i32>(i32(page_coord.x), i32(page_coord.y));
    let m00 = moment_at(coord_i, origin_i, page_i, base, generation, pages_x);
    let m10 = moment_at(coord_i + vec2<i32>(1, 0), origin_i, page_i, base, generation, pages_x);
    let m01 = moment_at(coord_i + vec2<i32>(0, 1), origin_i, page_i, base, generation, pages_x);
    let m11 = moment_at(coord_i + vec2<i32>(1, 1), origin_i, page_i, base, generation, pages_x);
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
    return chebyshev(
        fetch_moments(phys_uv, page_origin, page_coord, base, held.pad0 & 0xFFFFu, pages_x),
        depth,
    );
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

fn page_depth(
    uv: vec2<f32>,
    base: u32,
    generation: u32,
    near: f32,
    far: f32,
    distance: f32,
    bias: f32,
) -> f32 {
    let pages_x = u32(POINT_PAGES_X);
    let page_coord = min(vec2<u32>(uv * f32(pages_x)), vec2<u32>(pages_x - 1u));
    let entry = shadow_pages[base + page_coord.y * pages_x + page_coord.x];
    let phys_plus = entry & 0xFFFFu;
    if phys_plus == 0u || (entry >> 16u) != (generation & 0xFFFFu) {
        return 1.0;
    }
    let phys = phys_plus - 1u;
    let pool_pages_x = u32(POOL_SIZE) / u32(PAGE_TEXELS);
    let page_origin = vec2<u32>(phys % pool_pages_x, phys / pool_pages_x) * u32(PAGE_TEXELS);
    let in_page = fract(uv * f32(pages_x));
    let phys_uv = (vec2<f32>(page_origin) + in_page * f32(PAGE_TEXELS) + vec2<f32>(0.5)) / f32(POOL_SIZE);
    let reach = max(distance - bias, near * 0.5);
    let m = fetch_moments(phys_uv, page_origin, page_coord, base, generation, pages_x);
    let compressed = far / (far - near) - near * far / ((far - near) * max(reach, WORLD_LENGTH_MIN));
    let softened = chebyshev(m, compressed);
    let compared = textureSampleCompareLevel(shadows, shadower, phys_uv, compressed);
    return max(softened, compared);
}

fn spot_visibility(
    fragment: vec4<f32>,
    center: vec4<f32>,
    shadow: vec4<f32>,
    spot: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    slope: f32,
) -> f32 {
    let base = u32(shadow.x + 0.5);
    let generation = u32(shadow.y + 0.5);
    let near = shadow.z;
    let far = shadow.w;
    if shadow.x < 0.0 {
        return 1.0;
    }
    let d = vec3<f32>(fragment.x - center.x, fragment.y - center.y, fragment.z - center.z);
    let local = vec3<f32>(dot(d, right.xyz), dot(d, up.xyz), dot(d, spot.xyz));
    if local.z <= 0.0 {
        return 0.0;
    }
    let outer = max(spot.w, 0.001);
    let tan_outer = sqrt(max(1.0 - outer * outer, 0.0)) / outer;
    let uv = vec2<f32>(
        0.5 + 0.5 * local.x / (local.z * tan_outer),
        0.5 - 0.5 * local.y / (local.z * tan_outer),
    );
    if uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 {
        return 0.0;
    }
    let distance = length(d);
    let bias = local.z * tan_outer * (2.0 / f32(POINT_SHADOW_SIDE)) * (1.5 + 2.0 * slope);
    return page_depth(uv, base, generation, near, far, distance, bias);
}

fn point_visibility(
    fragment: vec4<f32>,
    center: vec4<f32>,
    shadow: vec4<f32>,
    slope: f32,
) -> f32 {
    let base = u32(shadow.x + 0.5);
    let generation = u32(shadow.y + 0.5);
    let near = shadow.z;
    let far = shadow.w;
    if shadow.x < 0.0 {
        return 1.0;
    }
    let dx = fragment.x - center.x;
    let dy = fragment.y - center.y;
    let dz = fragment.z - center.z;
    let across = abs(dx);
    let rising = abs(dy);
    let forward = abs(dz);
    var index = 0u;
    var horizontal = -dz;
    var sideways = -dy;
    var major = across;
    if across >= rising && across >= forward {
        if dx < 0.0 {
            index = 1u;
            horizontal = dz;
        }
    } else if rising >= forward {
        major = rising;
        index = 2u;
        horizontal = dx;
        sideways = dz;
        if dy < 0.0 {
            index = 3u;
            sideways = -dz;
        }
    } else {
        major = forward;
        index = 4u;
        horizontal = dx;
        sideways = -dy;
        if dz < 0.0 {
            index = 5u;
            horizontal = -dx;
        }
    }
    let span = max(major, WORLD_LENGTH_MIN);
    let uv = vec2<f32>(0.5 + 0.5 * horizontal / span, 0.5 - 0.5 * sideways / span);
    let pages_x = u32(POINT_PAGES_X);
    let footprint = length(dpdx(fragment)) + length(dpdy(fragment));
    let bias = max(
        span * (2.0 / f32(POINT_SHADOW_SIDE)) * (2.0 + 8.0 * slope),
        footprint * 40.0,
    );
    let distance = sqrt(dx * dx + dy * dy + dz * dz);
    let cosine = span / max(distance, WORLD_LENGTH_MIN);
    return page_depth(
        uv,
        base + index * pages_x * pages_x,
        generation,
        near,
        far,
        distance,
        bias / max(cosine * cosine, 0.25),
    );
}

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) placed: vec4<f32>,
    @location(1) oriented: vec4<f32>,
    @location(2) tinted: vec4<f32>,
    @location(3) carried: vec4<f32>,
    @location(4) second: vec2<f32>,
    @location(5) @interpolate(flat) mirrored: u32,
    @location(6) tangent: vec4<f32>,
    @location(7) colored: vec4<f32>,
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
    let place = placed(held, vertex, camera.palette_base, rest, resting, source.tangent);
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
    out.tangent = vec4<f32>(place.tangent.x, place.tangent.y, place.tangent.z, source.tangent.w);
    out.colored = source.color;
    let earlier_world = placed_previous(held, vertex, travel.previous, rest);
    let earlier_clip = travel.previous0 * earlier_world.x
        + travel.previous1 * earlier_world.y
        + travel.previous2 * earlier_world.z
        + travel.previous3 * earlier_world.w;
    let current_inverse = 1.0 / max(out.position.w, WORLD_LENGTH_MIN);
    let earlier_inverse = 1.0 / max(earlier_clip.w, WORLD_LENGTH_MIN);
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
    @location(6) tangent: vec4<f32>,
    @location(7) colored: vec4<f32>,
}

struct FragmentOut {
    @location(0) color: vec4<f32>,
    @location(1) motion: vec4<f32>,
}

@fragment
fn fragment(input: FragmentIn) -> FragmentOut {
    let held = shaded(input, true);
    return FragmentOut(held.color, held.motion);
}

@fragment
fn capturing(input: FragmentIn) -> @location(0) vec4<f32> {
    return shaded(input, false).color;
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
    dielectric: vec3<f32>,
    specular: f32,
    clearcoat: f32,
    clearcoat_roughness: f32,
    clearcoat_normal: vec4<f32>,
    sheen_color: vec3<f32>,
    sheen_roughness: f32,
    anisotropy: f32,
    iridescence: f32,
    iridescence_ior: f32,
    iridescence_thickness: f32,
    tangent: vec4<f32>,
    bitangent: vec4<f32>,
    through: f32,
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
        bitcast<f32>(point_light[at + 7u]),
    );
    let spot = vec4<f32>(
        bitcast<f32>(point_light[at + 12u]),
        bitcast<f32>(point_light[at + 13u]),
        bitcast<f32>(point_light[at + 14u]),
        bitcast<f32>(point_light[at + 15u]),
    );
    let spot_right = vec4<f32>(
        bitcast<f32>(point_light[at + 16u]),
        bitcast<f32>(point_light[at + 17u]),
        bitcast<f32>(point_light[at + 18u]),
        bitcast<f32>(point_light[at + 19u]),
    );
    let spot_up = vec4<f32>(
        bitcast<f32>(point_light[at + 20u]),
        bitcast<f32>(point_light[at + 21u]),
        bitcast<f32>(point_light[at + 22u]),
        bitcast<f32>(point_light[at + 23u]),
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
    let direction = delta * (1.0 / max(distance, WORLD_LENGTH_MIN));
    let n_dot_l = max(dot3(normal, direction), 0.0);
    let falloff = max(0.0, 1.0 - pow(distance / point.w, 4.0));
    if n_dot_l <= 0.0 || falloff <= 0.0 {
        return vec4<f32>(0.0);
    }
    let attenuation = falloff * falloff / max(distance2, WORLD_AREA_MIN);
    let slope = sqrt(max(0.0, 1.0 - n_dot_l * n_dot_l)) / max(n_dot_l, 0.2);
    var cone = 1.0;
    if spot.w >= 0.0 {
        let cos_theta = dot3(vec4<f32>(-direction.x, -direction.y, -direction.z, 0.0), spot);
        cone = smoothstep(spot.w, max(radiance.w, spot.w + 0.0001), cos_theta);
        if cone <= 0.0 {
            return vec4<f32>(0.0);
        }
    }
    let visible = select(
        point_visibility(
            position,
            vec4<f32>(point.x, point.y, point.z, 0.0),
            shadow,
            slope,
        ),
        spot_visibility(
            position,
            vec4<f32>(point.x, point.y, point.z, 0.0),
            shadow,
            spot,
            spot_right,
            spot_up,
            slope,
        ),
        spot.w >= 0.0,
    );
    let term = pbr(
        normal,
        eye_direction,
        direction,
        base,
        metallic,
        roughness,
        dielectric,
        specular,
        clearcoat,
        clearcoat_roughness,
        clearcoat_normal,
        sheen_color,
        sheen_roughness,
        anisotropy,
        iridescence,
        iridescence_ior,
        iridescence_thickness,
        tangent,
        bitangent,
    );
    let shaded = n_dot_l * attenuation * visible * cone;
    return vec4<f32>(
        (term.diffuse.x * through + term.specular.x) * radiance.x * shaded,
        (term.diffuse.y * through + term.specular.y) * radiance.y * shaded,
        (term.diffuse.z * through + term.specular.z) * radiance.z * shaded,
        0.0,
    );
}

fn octa_encode(direction: vec3<f32>) -> vec2<f32> {
    let d = normalize(direction);
    let n = abs(d.x) + abs(d.y) + abs(d.z);
    var p = d / max(n, 0.000001);
    var uv = p.xy;
    if d.z < 0.0 {
        let fx = 1.0 - abs(p.y);
        let fy = 1.0 - abs(p.x);
        let sx = select(1.0, -1.0, p.x < 0.0);
        let sy = select(1.0, -1.0, p.y < 0.0);
        uv = vec2<f32>(fx * sx, fy * sy);
    }
    let math_uv = uv * 0.5 + 0.5;
    return vec2<f32>(math_uv.x, 1.0 - math_uv.y);
}

fn fetch_probe(slot: u32, direction: vec3<f32>, wide: bool) -> vec3<f32> {
    let tile = vec2<f32>(f32(slot % 32u), f32(slot / 32u));
    let uv = octa_encode(direction);
    let inset = 0.5 / f32(PROBE_TILE);
    let scale = vec2<f32>(
        f32(PROBE_TILE) / f32(PROBE_ATLAS_WIDTH),
        f32(PROBE_TILE) / f32(PROBE_ATLAS_HEIGHT),
    );
    let clamped_uv = clamp(uv, vec2<f32>(inset), vec2<f32>(1.0 - inset));
    if wide {
        return textureSampleLevel(probe_wide_atlas, radiance_sampler, (tile + clamped_uv) * scale, 0.0).rgb;
    }
    return textureSampleLevel(probe_atlas, radiance_sampler, (tile + clamped_uv) * scale, 0.0).rgb;
}

fn grid_irradiance(position: vec4<f32>, direction_in: vec4<f32>, roughness: f32, wide: bool) -> vec4<f32> {
    let direction = direction_in.xyz;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var cascade = 0u; cascade < 3u; cascade = cascade + 1u) {
        let grid = probe_grid[cascade];
        let cell = grid.origin.w;
        let dims = vec3<f32>(f32(grid.dims.x), f32(grid.dims.y), f32(grid.dims.z));
        let local = (position.xyz - grid.origin.xyz) / cell - 0.5;
        let span = local / (dims - 1.0);
        let fade = 2.0 / dims;
        let low = smoothstep(vec3<f32>(0.0), fade, span);
        let high = smoothstep(vec3<f32>(1.0), 1.0 - fade, span);
        let border = low.x * low.y * low.z * high.x * high.y * high.z;
        let bias = select(1.0, 1.0 + 3.0 * roughness * f32(cascade), wide == false);
        let weight = border / f32(cascade + 1u) * bias;
        if weight <= 0.0 {
            continue;
        }
        let base_cell = clamp(floor(local), vec3<f32>(0.0), dims - 2.0);
        let frac = clamp(local - base_cell, vec3<f32>(0.0), vec3<f32>(1.0));
        var cascade_sum = vec3<f32>(0.0);
        var cascade_weight = 0.0;
        for (var corner = 0u; corner < 8u; corner = corner + 1u) {
            let ox = corner & 1u;
            let oy = (corner >> 1u) & 1u;
            let oz = (corner >> 2u) & 1u;
            let cx = i32(base_cell.x) + i32(ox);
            let cy = i32(base_cell.y) + i32(oy);
            let cz = i32(base_cell.z) + i32(oz);
            if cx < 0 || cy < 0 || cz < 0 || cx >= i32(grid.dims.x) || cy >= i32(grid.dims.y) || cz >= i32(grid.dims.z) {
                continue;
            }
            let fx = select(1.0 - frac.x, frac.x, ox == 1u);
            let fy = select(1.0 - frac.y, frac.y, oy == 1u);
            let fz = select(1.0 - frac.z, frac.z, oz == 1u);
            let flat = u32((cz * i32(grid.dims.y) + cy) * i32(grid.dims.x) + cx);
            let slot = probe_slots[u32(grid.dims.w) + flat];
            if slot == 0xFFFFFFFFu {
                continue;
            }
            let cw = fx * fy * fz;
            cascade_sum += fetch_probe(slot, direction, wide) * cw;
            cascade_weight += cw;
        }
        if cascade_weight > 0.0 {
            sum += (cascade_sum / cascade_weight) * weight;
            total += weight;
        }
    }
    return vec4<f32>(sum, total);
}

fn linear_depth(camera_view: View, ndc: f32) -> f32 {
    return camera_view.near * camera_view.far
        / max(camera_view.far - ndc * (camera_view.far - camera_view.near), 0.00001);
}

fn ray_at(origin: vec4<f32>, direction: vec4<f32>, travel: f32, camera_view: View) -> vec3<f32> {
    let point = vec4<f32>(
        origin.x + direction.x * travel,
        origin.y + direction.y * travel,
        origin.z + direction.z * travel,
        0.0,
    );
    let clip = camera_view.clip0 * point.x
        + camera_view.clip1 * point.y
        + camera_view.clip2 * point.z
        + camera_view.clip3;
    if (clip.w <= 0.0) {
        return vec3<f32>(-1.0, -1.0, -1.0);
    }
    let distance = (point.x - camera_view.eye.x) * camera_view.forward.x
        + (point.y - camera_view.eye.y) * camera_view.forward.y
        + (point.z - camera_view.eye.z) * camera_view.forward.z;
    return vec3<f32>(
        clip.x / clip.w * 0.5 + 0.5,
        clip.y / clip.w * camera_view.vertical + 0.5,
        distance,
    );
}

fn ray_hits(origin: vec4<f32>, direction: vec4<f32>, travel: f32, camera_view: View) -> bool {
    let at = ray_at(origin, direction, travel, camera_view);
    if (at.x < 0.0 || at.x > 1.0 || at.y < 0.0 || at.y > 1.0) {
        return false;
    }
    let size = vec2<f32>(textureDimensions(prior_depth));
    let texel = vec2<i32>(min(at.xy * size, size - vec2<f32>(1.0)));
    let scene_ndc = textureLoad(prior_depth, texel, 0).x;
    let scene_dist = linear_depth(camera_view, scene_ndc);
    return at.z >= scene_dist - scene_dist * 0.002;
}

fn shaded(input: FragmentIn, backed: bool) -> Shaded {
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
        sampled.x * tint.x * entry.base_color.x * input.colored.x,
        sampled.y * tint.y * entry.base_color.y * input.colored.y,
        sampled.z * tint.z * entry.base_color.z * input.colored.z,
        sampled.w * entry.base_color.w * input.colored.w,
    );
    let coverage = clamped(base.w, 0.0, 1.0);
    let properties = sampled_texture(entry.metallic_roughness_texture, first, second);
    let metallic = clamped(entry.metallic * properties.z, 0.0, 1.0);
    let roughness = clamped(entry.roughness * properties.y, 0.045, 1.0);
    let specular_tex = sampled_texture(entry.specular_texture, first, second);
    let specular_color_tex = sampled_texture(entry.specular_color_texture, first, second);
    let dielectric = min(
        vec3<f32>(entry.specular_color.xyz) * specular_color_tex.xyz * (entry.dielectric * specular_tex.y),
        vec3<f32>(1.0),
    );
    let specular = entry.specular * specular_tex.z;
    let clearcoat_tex = sampled_texture(entry.clearcoat_texture, first, second);
    let clearcoat = entry.clearcoat * clearcoat_tex.x;
    let cc_rough_tex = sampled_texture(entry.clearcoat_roughness_texture, first, second);
    let clearcoat_roughness = clamped(entry.clearcoat_roughness * cc_rough_tex.y, 0.0, 1.0);
    let sheen_tex = sampled_texture(entry.sheen_color_texture, first, second);
    let sheen_color = vec3<f32>(
        entry.sheen_color.x * sheen_tex.x,
        entry.sheen_color.y * sheen_tex.y,
        entry.sheen_color.z * sheen_tex.z,
    );
    let sheen_rough_tex = sampled_texture(entry.sheen_roughness_texture, first, second);
    let sheen_roughness = clamped(entry.sheen_roughness * sheen_rough_tex.w, 0.0, 1.0);
    let anisotropy_tex = sampled_texture(entry.anisotropy_texture, first, second);
    let anisotropy = clamped(entry.anisotropy * anisotropy_tex.z, 0.0, 1.0);
    let iridescence_tex = sampled_texture(entry.iridescence_texture, first, second);
    let iridescence = clamped(entry.iridescence * iridescence_tex.x, 0.0, 1.0);
    let iridescence_thickness_tex = sampled_texture(
        entry.iridescence_thickness_texture,
        first,
        second,
    );
    let iridescence_thickness = mix(
        entry.iridescence_thickness_minimum,
        entry.iridescence_thickness_maximum,
        iridescence_thickness_tex.y,
    );
    let iridescence_ior = entry.iridescence_ior;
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
    var tangent = normalized(perpendicular_y * uv_dx.x + perpendicular_x * uv_dy.x);
    var bitangent = normalized(perpendicular_y * uv_dx.y + perpendicular_x * uv_dy.y);
    let mapped = sampled_texture(entry.normal_texture, first, second);
    let scaled = vec4<f32>(
        (mapped.x * 2.0 - 1.0) * entry.normal_scale,
        (mapped.y * 2.0 - 1.0) * entry.normal_scale,
        mapped.z * 2.0 - 1.0,
        0.0,
    );
    let flipped = entry.double_sided != 0u && input.facing == (input.mirrored != 0u);
    let unit = select(geometric, -geometric, flipped);
    if (dot3(input.tangent, input.tangent) > 0.000001) {
        let ortho = input.tangent - unit * dot3(input.tangent, unit);
        if (dot3(ortho, ortho) > 0.000001) {
            tangent = normalized(ortho);
            bitangent = normalized(cross3(unit, tangent)) * input.tangent.w;
        }
    }
    let normal = normalized(tangent * scaled.x + bitangent * scaled.y + unit * scaled.z);
    let cc_mapped = sampled_texture(entry.clearcoat_normal_texture, first, second);
    let cc_scaled = vec3<f32>(
        (cc_mapped.x * 2.0 - 1.0) * entry.clearcoat_normal_scale,
        (cc_mapped.y * 2.0 - 1.0) * entry.clearcoat_normal_scale,
        cc_mapped.z * 2.0 - 1.0,
    );
    let cc_flat = cc_scaled.x == 0.0 && cc_scaled.y == 0.0 && cc_scaled.z == 1.0;
    let clearcoat_normal = select(
        normalized(tangent * cc_scaled.x + bitangent * cc_scaled.y + unit * cc_scaled.z),
        normal,
        cc_flat,
    );
    let aniso_dir = vec2<f32>(anisotropy_tex.x * 2.0 - 1.0, anisotropy_tex.y * 2.0 - 1.0);
    let rot_cos = cos(entry.anisotropy_rotation);
    let rot_sin = sin(entry.anisotropy_rotation);
    var rotated = vec2<f32>(
        aniso_dir.x * rot_cos - aniso_dir.y * rot_sin,
        aniso_dir.x * rot_sin + aniso_dir.y * rot_cos,
    );
    if dot(rotated, rotated) < 0.000001 {
        rotated = vec2<f32>(rot_cos, rot_sin);
    }
    let aniso_tangent = normalized(tangent * rotated.x + bitangent * rotated.y);
    let aniso_bitangent = normalized(cross3(unit, aniso_tangent));
    if masked(entry, sampled) {
        discard;
    }
    let transmission_tex = sampled_texture(entry.transmission_texture, first, second);
    let thickness_tex = sampled_texture(entry.thickness_texture, first, second);
    let transmission = select(
        clamped(entry.transmission * transmission_tex.x, 0.0, 1.0) * (1.0 - metallic),
        0.0,
        backed == false || entry.alpha_mode == ALPHA_BLEND,
    );
    let thickness = entry.thickness * thickness_tex.y;
    var transmitted = vec4<f32>(0.0);
    if (transmission > 0.0) {
        var bent = refract(-eye_direction, normal, 1.0 / max(entry.ior, 1.0));
        if (dot3(bent, bent) < 0.000001) {
            bent = -eye_direction;
        }
        let ray = bent * thickness;
        let shelter = pow(
            vec3<f32>(
                max(entry.attenuation_color.x, 0.00001),
                max(entry.attenuation_color.y, 0.00001),
                max(entry.attenuation_color.z, 0.00001),
            ),
            vec3<f32>(length3(ray) / entry.attenuation_distance),
        );
        let dims = vec2<f32>(textureDimensions(scene_transmission));
        let levels = floor(log2(max(dims.x, dims.y))) + 1.0;
        let lod = roughness * clamp(entry.ior * 2.0 - 2.0, 0.0, 1.0) * max(levels - 1.0, 0.0);
        let half_spread = max(entry.ior - 1.0, 0.0) * 0.025 * entry.dispersion;
        let channel_iors = array<f32, 3>(
            entry.ior - half_spread,
            entry.ior,
            entry.ior + half_spread,
        );
        var samples = array<vec4<f32>, 3>();
        for (var channel = 0u; channel < 3u; channel = channel + 1u) {
            var channel_bent = refract(
                -eye_direction,
                normal,
                1.0 / max(channel_iors[channel], 1.0),
            );
            if (dot3(channel_bent, channel_bent) < 0.000001) {
                channel_bent = -eye_direction;
            }
            let channel_ray = channel_bent * thickness;
            let channel_hit = vec4<f32>(
                position.x + channel_ray.x,
                position.y + channel_ray.y,
                position.z + channel_ray.z,
                0.0,
            );
            let channel_clip = camera.clip0 * channel_hit.x
                + camera.clip1 * channel_hit.y
                + camera.clip2 * channel_hit.z
                + camera.clip3;
            let channel_uv = clamp(
                vec2<f32>(
                    channel_clip.x / channel_clip.w * 0.5 + 0.5,
                    channel_clip.y / channel_clip.w * camera.vertical + 0.5,
                ),
                vec2<f32>(0.0),
                vec2<f32>(1.0),
            );
            samples[channel] = textureSampleLevel(
                scene_transmission,
                transmission_sampler,
                channel_uv,
                lod,
            );
        }
        let behind = vec3<f32>(samples[0].x, samples[1].y, samples[2].z);
        transmitted = vec4<f32>(
            behind.x * shelter.x * base.x,
            behind.y * shelter.y * base.y,
            behind.z * shelter.z * base.z,
            0.0,
        ) * transmission;
    }
    let albedo = vec4<f32>(
        base.x * (1.0 - metallic),
        base.y * (1.0 - metallic),
        base.z * (1.0 - metallic),
        1.0,
    );
    let f0 = vec4<f32>(
        dielectric.x + (base.x - dielectric.x) * metallic,
        dielectric.y + (base.y - dielectric.y) * metallic,
        dielectric.z + (base.z - dielectric.z) * metallic,
        1.0,
    );
    var env_f0 = f0;
    if (iridescence > 0.0) {
        let film0 = iridescent_fresnel(
            1.0,
            entry.iridescence_ior,
            f0,
            iridescence_thickness,
            1.0,
        );
        env_f0 = mix(f0, film0, iridescence);
    }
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
            dielectric,
            specular,
            clearcoat,
            clearcoat_roughness,
            clearcoat_normal,
            sheen_color,
            sheen_roughness,
            anisotropy,
            iridescence,
            iridescence_ior,
            iridescence_thickness,
            aniso_tangent,
            aniso_bitangent,
        );
        sun = vec4<f32>(
            (direct.specular.x + direct.diffuse.x * (1.0 - transmission)) * lamp.radiance.x * incidence * visibility,
            (direct.specular.y + direct.diffuse.y * (1.0 - transmission)) * lamp.radiance.y * incidence * visibility,
            (direct.specular.z + direct.diffuse.z * (1.0 - transmission)) * lamp.radiance.z * incidence * visibility,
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
    var reflected = normalized(vec4<f32>(
        normal.x * 2.0 * view_dot - eye_direction.x,
        normal.y * 2.0 * view_dot - eye_direction.y,
        normal.z * 2.0 * view_dot - eye_direction.z,
        0.0,
    ));
    if (anisotropy > 0.0) {
        var bent = normalized(cross3(aniso_bitangent, eye_direction));
        bent = normalized(cross3(bent, aniso_bitangent));
        let blend = pow(1.0 - anisotropy * (1.0 - roughness), 4.0);
        bent = normalized(mix(bent, normal, blend));
        let bent_dot = dot3(bent, eye_direction);
        let bent_reflected = normalized(vec4<f32>(
            bent.x * 2.0 * bent_dot - eye_direction.x,
            bent.y * 2.0 * bent_dot - eye_direction.y,
            bent.z * 2.0 * bent_dot - eye_direction.z,
            0.0,
        ));
        reflected = normalized(mix(bent_reflected, bent, roughness * roughness));
    }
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
        prefiltered.x * split_sum(env_f0.x, split),
        prefiltered.y * split_sum(env_f0.y, split),
        prefiltered.z * split_sum(env_f0.z, split),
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
    let global_diffuse = environment_diffuse * (lamp.intensity * openness * (1.0 - transmission));
    let global_specular = environment_specular * (lamp.intensity * glint * specular);
    let grid = grid_irradiance(position, normal, 0.0, true);
    let grid_specular = grid_irradiance(position, reflected, roughness, false);
    let grid_diffuse = vec4<f32>(grid.rgb, 0.0) * albedo * (1.0 / PI);
    var local_red = grid_diffuse.x * openness * (1.0 - transmission);
    var local_green = grid_diffuse.y * openness * (1.0 - transmission);
    var local_blue = grid_diffuse.z * openness * (1.0 - transmission);
    let local_specular = vec4<f32>(
        grid_specular.x * split_sum(env_f0.x, split) * specular,
        grid_specular.y * split_sum(env_f0.y, split) * specular,
        grid_specular.z * split_sum(env_f0.z, split) * specular,
        0.0,
    );
    let local_weight = grid.w;
    let local_coverage = clamped(local_weight, 0.0, 1.0);
    let local_scale = local_coverage / max(local_weight, 0.00001);
    let spec_scale = local_coverage / max(grid_specular.w, 0.00001);
    let global_scale = 1.0 - local_coverage;
    let ao_factor = textureSampleLevel(
        ambient_occlusion,
        radiance_sampler,
        input.position.xy / vec2<f32>(camera.view_width, camera.view_height),
        0.0,
    ).x;
    var ssr_coverage = 0.0;
    var ssr_color = vec4<f32>(0.0);
    if (backed
        && entry.roughness < SSR_ROUGHNESS_MAX
        && entry.unlit == 0u
        && entry.alpha_mode != ALPHA_BLEND)
    {
        let origin = vec4<f32>(
            position.x + normal.x * reach * 0.004,
            position.y + normal.y * reach * 0.004,
            position.z + normal.z * reach * 0.004,
            0.0,
        );
        let budget = clamp(1.0 - roughness, 0.2, 1.0);
        let max_travel = reach * 4.0 * budget;
        let growth = mix(1.15, 1.6, roughness * 2.0);
        var travel = reach * 0.004;
        var previous = travel;
        var hit_travel = 0.0;
        var found = false;
        loop {
            if (travel >= max_travel || found) {
                break;
            }
            let at = ray_at(origin, reflected, travel, camera);
            if (at.z < 0.0 || at.x < 0.0 || at.x > 1.0 || at.y < 0.0 || at.y > 1.0) {
                break;
            }
            if (ray_hits(origin, reflected, travel, camera)) {
                var lo = previous;
                var hi = travel;
                found = true;
                for (var refine = 0u; refine < 5u; refine = refine + 1u) {
                    let mid = (lo + hi) * 0.5;
                    if (ray_hits(origin, reflected, mid, camera)) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                hit_travel = hi;
                break;
            }
            previous = travel;
            travel = travel * growth + reach * 0.002;
        }
        if (found) {
            let hit_at = ray_at(origin, reflected, hit_travel, camera);
            if (hit_at.z >= 0.0) {
                let edge = min(min(hit_at.x, 1.0 - hit_at.x), min(hit_at.y, 1.0 - hit_at.y));
                let travel_fade = 1.0 - smoothstep(max_travel * 0.5, max_travel, hit_travel);
                ssr_coverage = smoothstep(0.0, 0.06, edge) * travel_fade * (1.0 - roughness * roughness);
                let dims = vec2<f32>(textureDimensions(scene_transmission));
                let levels = floor(log2(max(dims.x, dims.y))) + 1.0;
                let behind = textureSampleLevel(
                    scene_transmission,
                    transmission_sampler,
                    clamp(hit_at.xy, vec2<f32>(0.0), vec2<f32>(1.0)),
                    roughness * max(levels - 1.0, 0.0),
                );
                ssr_color = vec4<f32>(
                    behind.x * split_sum(env_f0.x, split) * specular,
                    behind.y * split_sum(env_f0.y, split) * specular,
                    behind.z * split_sum(env_f0.z, split) * specular,
                    0.0,
                );
            }
        }
    }
    let specular_ambient = vec4<f32>(
        global_specular.x * global_scale + local_specular.x * spec_scale,
        global_specular.y * global_scale + local_specular.y * spec_scale,
        global_specular.z * global_scale + local_specular.z * spec_scale,
        0.0,
    );
    let ambient = vec4<f32>(
        (global_diffuse.x * global_scale + local_red * local_scale) * ao_factor
            + specular_ambient.x * (1.0 - ssr_coverage) + ssr_color.x * ssr_coverage,
        (global_diffuse.y * global_scale + local_green * local_scale) * ao_factor
            + specular_ambient.y * (1.0 - ssr_coverage) + ssr_color.y * ssr_coverage,
        (global_diffuse.z * global_scale + local_blue * local_scale) * ao_factor
            + specular_ambient.z * (1.0 - ssr_coverage) + ssr_color.z * ssr_coverage,
        0.0,
    );
    let glow = sampled_texture(entry.emissive_texture, first, second);
    let emissive = vec4<f32>(
        glow.x * entry.emissive.x * entry.emissive_strength,
        glow.y * entry.emissive.y * entry.emissive_strength,
        glow.z * entry.emissive.z * entry.emissive_strength,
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
                dielectric,
                specular,
                clearcoat,
                clearcoat_roughness,
                clearcoat_normal,
                sheen_color,
                sheen_roughness,
                anisotropy,
                iridescence,
                iridescence_ior,
                iridescence_thickness,
                aniso_tangent,
                aniso_bitangent,
                1.0 - transmission,
                light_ids[entry * 2u],
            );
            link = light_ids[entry * 2u + 1u];
        }
    }
    var lit = vec4<f32>(
        sun.x + emitted.x + ambient.x + emissive.x + transmitted.x,
        sun.y + emitted.y + ambient.y + emissive.y + transmitted.y,
        sun.z + emitted.z + ambient.z + emissive.z + transmitted.z,
        coverage,
    );
    lit = select(lit, vec4<f32>(base.x, base.y, base.z, coverage), entry.unlit != 0u);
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
    var fogged = vec4<f32>(
        lit.x * fog_through.x + fog_sky.x * (1.0 - fog_through.x),
        lit.y * fog_through.y + fog_sky.y * (1.0 - fog_through.y),
        lit.z * fog_through.z + fog_sky.z * (1.0 - fog_through.z),
        coverage,
    );
    let hf_floor = min(camera.eye.y, position.y) - lamp.fog_height;
    let hf_depth = lamp.fog_density
        * optical(position.y - camera.eye.y, hf_floor, length3(fog_travel), lamp.fog_scale);
    let hf_through = exp(0.0 - hf_depth);
    fogged = vec4<f32>(
        fogged.x * hf_through + lamp.fog_color.x * (1.0 - hf_through),
        fogged.y * hf_through + lamp.fog_color.y * (1.0 - hf_through),
        fogged.z * hf_through + lamp.fog_color.z * (1.0 - hf_through),
        coverage,
    );
    if (lamp.fog_volume > 0.0) {
        let mu = dot3(normalized(fog_travel), sun_direction);
        let phase = 0.35 + 0.65 * pow(max(mu, 0.0), 6.0);
        let step_len = length3(fog_travel) / f32(VOLUMETRIC_STEPS);
        var vol_through = 1.0;
        var vol_scatter = vec3<f32>(0.0);
        let jitter = pixel_jitter(input.position.xy, camera.frame);
        for (var step = 0u; step < VOLUMETRIC_STEPS; step = step + 1u) {
            let at = (f32(step) + 0.5 + (jitter - 0.5)) / f32(VOLUMETRIC_STEPS);
            let sample = vec4<f32>(
                camera.eye.x + fog_travel.x * at,
                camera.eye.y + fog_travel.y * at,
                camera.eye.z + fog_travel.z * at,
                1.0,
            );
            let rho = lamp.fog_volume * exp(0.0 - (sample.y - lamp.fog_height) / lamp.fog_scale);
            let tau = rho * step_len;
            let shade = sun_visibility(sample, unit, incidence, reach * at);
            let gain = 1.0 - exp(0.0 - tau);
            vol_scatter += vol_through * gain * shade * phase * lamp.fog_color.xyz * lamp.radiance.xyz;
            vol_through *= exp(0.0 - tau);
        }
        fogged = vec4<f32>(
            fogged.x * vol_through + vol_scatter.x,
            fogged.y * vol_through + vol_scatter.y,
            fogged.z * vol_through + vol_scatter.z,
            coverage,
        );
    }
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

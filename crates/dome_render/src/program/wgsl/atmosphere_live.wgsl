@group(0) @binding(SKY_VIEW) var<storage, read> view: array<Sky>;
@group(1) @binding(LIVE_SETUP) var<storage, read> setup: array<Atmosphere>;
@group(1) @binding(ATMOSPHERE_TRANSMITTANCE) var transmittance: texture_2d<f32>;
@group(1) @binding(ATMOSPHERE_SCATTERING) var scattering: texture_2d<f32>;
@group(1) @binding(ATMOSPHERE_SKY_SAMPLER) var lut_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) screen: vec2<f32>,
};

struct FragmentIn {
    @location(0) at: vec2<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32) -> VertexOut {
    var x = -1.0;
    var y = -1.0;
    if vertex == 1u {
        x = 3.0;
    }
    if vertex == 2u {
        y = 3.0;
    }
    var output: VertexOut;
    output.position = vec4<f32>(x, y, 1.0, 1.0);
    output.screen = vec2<f32>(x, y);
    return output;
}

fn live_direction(ray: vec2<f32>, held_view: Sky) -> vec4<f32> {
    let far = held_view.inverse0 * ray.x + held_view.inverse1 * ray.y + held_view.inverse2 + held_view.inverse3;
    let at = vec4<f32>(far.x / far.w, far.y / far.w, far.z / far.w, 1.0) - held_view.eye;
    return turned(
        held_view.environment0,
        held_view.environment1,
        held_view.environment2,
        normalized(at),
    );
}

fn disc_antiderivative(t: f32, k: f32, det: f32) -> f32 {
    let h = sqrt(max(k - det * t * t, 0.0));
    let root_det = sqrt(det);
    return 0.5 * (t * h + (k / root_det) * asin(clamp(t * root_det / sqrt(k), -1.0, 1.0)));
}

fn disc_coverage(center: vec2<f32>, g00: f32, g01: f32, g11: f32, radius: f32) -> f32 {
    let det = g00 * g11 - g01 * g01;
    if (det <= 0.0) {
        return 0.0;
    }
    let k = g00 * radius * radius;
    let v_max = sqrt(k / det);
    let v_lo = max(-0.5 - center.y, -v_max);
    let v_hi = min(0.5 - center.y, v_max);
    if (v_hi <= v_lo) {
        return 0.0;
    }
    var cuts = array<f32, 8>(v_lo, v_hi, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    var count = 2u;
    let shear = g01 / g00;
    let edges = array<f32, 2>(-0.5, 0.5);
    for (var e = 0u; e < 2u; e = e + 1u) {
        let edge = edges[e];
        let qa = shear * shear + det / (g00 * g00);
        let qb = -2.0 * shear * (center.x - edge);
        let qc = (center.x - edge) * (center.x - edge) - k / (g00 * g00);
        let disc = qb * qb - 4.0 * qa * qc;
        if (disc >= 0.0) {
            let sq = sqrt(disc);
            let r0 = (-qb - sq) / (2.0 * qa);
            let r1 = (-qb + sq) / (2.0 * qa);
            if (r0 > v_lo && r0 < v_hi) {
                cuts[count] = r0;
                count = count + 1u;
            }
            if (r1 > v_lo && r1 < v_hi) {
                cuts[count] = r1;
                count = count + 1u;
            }
        }
    }
    for (var i = 1u; i < count; i = i + 1u) {
        var j = i;
        while (j > 0u && cuts[j] < cuts[j - 1u]) {
            let held = cuts[j];
            cuts[j] = cuts[j - 1u];
            cuts[j - 1u] = held;
            j = j - 1u;
        }
    }
    var area = 0.0;
    for (var i = 0u; i + 1u < count; i = i + 1u) {
        let a = cuts[i];
        let b = cuts[i + 1u];
        if (b <= a) {
            continue;
        }
        let mid = 0.5 * (a + b);
        let hw = sqrt(max(k - det * mid * mid, 0.0)) / g00;
        let m = center.x - shear * mid;
        let lo = m - hw;
        let hi = m + hw;
        if (hi < -0.5 || lo > 0.5) {
            continue;
        }
        let span = b - a;
        let dh = (disc_antiderivative(b, k, det) - disc_antiderivative(a, k, det)) / g00;
        let int_m = center.x * span - shear * (b * b - a * a) * 0.5;
        if (lo >= -0.5 && hi <= 0.5) {
            area = area + 2.0 * dh;
        } else if (lo < -0.5 && hi > 0.5) {
            area = area + span;
        } else if (hi > 0.5) {
            area = area + 0.5 * span - int_m + dh;
        } else {
            area = area + int_m + 0.5 * span + dh;
        }
    }
    return area;
}

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let held_view = view[0u];
    let direction = live_direction(input.at, held_view);
    let held = setup[0u];
    let origin = vec4<f32>(0.0, ATMOSPHERE_GROUND + held.altitude, 0.0, 0.0);
    var radiance = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    let atmosphere = sphere(origin, direction, ATMOSPHERE_TOP);
    if (atmosphere.y > 0.0) {
        let ground = sphere(origin, direction, ATMOSPHERE_GROUND);
        let beyond = ground.x > 0.0;
        var distance = atmosphere.y;
        if (beyond) {
            distance = ground.x;
        }
        if (distance > 0.0) {
            let incident = dot3(direction, held.sun);
            let rayleigh = phase_rayleigh(incident);
            let mie = phase_mie(incident, held.anisotropy);
            let step = distance * (1.0 / 24.0);
            var passed = vec4<f32>(1.0, 1.0, 1.0, 0.0);
            var start = 0.0;
            for (var _step = 0u; _step < 24u; _step = _step + 1u) {
                let middle = origin + direction * (start + step * 0.3);
                let here = length3(middle) - ATMOSPHERE_GROUND;
                let scattered = thin(held.rayleigh, here);
                let suspended = haze(held.mie, here);
                let extinction =
                    extinction_of(held.rayleigh, held.mie, held.absorption, held.ozone, here);
                let sunlight = sampled(transmittance, lut_sampler, held.sun.y, here);
                let rebound = sampled(scattering, lut_sampler, held.sun.y, here);
                let in_scattering =
                    scattered * (sunlight * rayleigh + rebound) + suspended * (sunlight * mie + rebound);
                let local = attenuation(extinction, step);
                radiance = radiance + passed * integrated(in_scattering, local, extinction);
                passed = passed * local;
                start += step;
            }
            if (beyond) {
                let surface = normalized(origin + direction * distance);
                let sunlight = sampled(
                    transmittance,
                    lut_sampler,
                    held.sun.y,
                    length3(origin + direction * distance) - ATMOSPHERE_GROUND,
                );
                radiance =
                    radiance + passed * held.ground * sunlight * max(dot3(surface, held.sun), 0.0);
            }
        }
    }
    if (held.disk == 1u) {
        let step_x = dpdx(direction);
        let step_y = dpdy(direction);
        let to_sun = held.sun - direction * dot3(direction, held.sun);
        let g00 = dot3(step_x, step_x);
        let g01 = dot3(step_x, step_y);
        let g11 = dot3(step_y, step_y);
        let det = g00 * g11 - g01 * g01;
        if (det > g00 * g11 * 0.0000000001) {
            let rhs = vec2<f32>(dot3(to_sun, step_x), dot3(to_sun, step_y));
            let center = vec2<f32>(
                (rhs.x * g11 - rhs.y * g01) / det,
                (g00 * rhs.y - g01 * rhs.x) / det,
            );
            let trace = g00 + g11;
            let spread = sqrt(max((g00 - g11) * (g00 - g11) + 4.0 * g01 * g01, 0.0));
            let lambda_min = 0.5 * (trace - spread);
            let r_max = 0.004675 / sqrt(max(lambda_min, trace * 0.000000000001));
            if (length(center) - 0.70710678 < r_max) {
                let coverage = disc_coverage(center, g00, g01, g11, 0.004675);
                if (coverage > 0.0) {
                    let disk = sampled(transmittance, lut_sampler, held.sun.y, held.altitude)
                        * (1.0 / (PI * 0.0000218556));
                    radiance = radiance + disk * coverage;
                }
            }
        }
    }
    return vec4<f32>(
        radiance.x * held_view.intensity,
        radiance.y * held_view.intensity,
        radiance.z * held_view.intensity,
        0.0,
    );
}

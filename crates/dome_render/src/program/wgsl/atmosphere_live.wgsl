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

fn disc_antiderivative(y: f32, cy: f32, radius: f32) -> f32 {
    let t = y - cy;
    let h = sqrt(max(radius * radius - t * t, 0.0));
    return 0.5 * (t * h + radius * radius * asin(clamp(t / radius, -1.0, 1.0)));
}

fn disc_coverage(center: vec2<f32>, radius: f32) -> f32 {
    let y_lo = max(-0.5, center.y - radius);
    let y_hi = min(0.5, center.y + radius);
    if (y_hi <= y_lo) {
        return 0.0;
    }
    var cuts = array<f32, 6>(y_lo, y_hi, 0.0, 0.0, 0.0, 0.0);
    var count = 2u;
    let edge_dists = array<f32, 2>(abs(center.x + 0.5), abs(0.5 - center.x));
    for (var edge = 0u; edge < 2u; edge = edge + 1u) {
        let d = edge_dists[edge];
        if (d < radius) {
            let s = sqrt(radius * radius - d * d);
            let lo = center.y - s;
            let hi = center.y + s;
            if (lo > y_lo && lo < y_hi) {
                cuts[count] = lo;
                count = count + 1u;
            }
            if (hi > y_lo && hi < y_hi) {
                cuts[count] = hi;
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
        let h = sqrt(max(radius * radius - (mid - center.y) * (mid - center.y), 0.0));
        let lo = center.x - h;
        let hi = center.x + h;
        if (hi < -0.5 || lo > 0.5) {
            continue;
        }
        let span = b - a;
        let dh = disc_antiderivative(b, center.y, radius)
            - disc_antiderivative(a, center.y, radius);
        if (lo >= -0.5 && hi <= 0.5) {
            area = area + 2.0 * dh;
        } else if (lo < -0.5 && hi > 0.5) {
            area = area + span;
        } else if (hi > 0.5) {
            area = area + dh + (0.5 - center.x) * span;
        } else {
            area = area + dh + (center.x + 0.5) * span;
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
        let scale = 0.5 * (length3(step_x) + length3(step_y));
        if (scale > 0.000001) {
            let to_sun = held.sun - direction * dot3(direction, held.sun);
            let g00 = dot3(step_x, step_x);
            let g01 = dot3(step_x, step_y);
            let g11 = dot3(step_y, step_y);
            let det = g00 * g11 - g01 * g01;
            if (det > 0.000000000001) {
                let rhs = vec2<f32>(dot3(to_sun, step_x), dot3(to_sun, step_y));
                let center = vec2<f32>(
                    (rhs.x * g11 - rhs.y * g01) / det,
                    (g00 * rhs.y - g01 * rhs.x) / det,
                );
                let radius = 0.004675 / scale;
                let reach = length(center);
                var coverage = 0.0;
                if (reach - 0.70710678 < radius) {
                    if (reach + 0.70710678 < radius) {
                        coverage = 1.0;
                    } else {
                        coverage = disc_coverage(center, radius);
                    }
                }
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

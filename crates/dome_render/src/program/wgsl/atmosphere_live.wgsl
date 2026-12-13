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
        let angle = acos(min(max(dot3(direction, held.sun), -1.0), 1.0));
        let half = 0.5 * max(length(dpdx(direction)), length(dpdy(direction)));
        if (angle < 0.004675 + 2.0 * half) {
            let step_x = dpdx(input.at);
            let step_y = dpdy(input.at);
            let offsets = array<vec2<f32>, 4>(
                vec2<f32>(-0.25, -0.25),
                vec2<f32>(0.25, -0.25),
                vec2<f32>(-0.25, 0.25),
                vec2<f32>(0.25, 0.25),
            );
            var coverage = 0.0;
            for (var sample = 0u; sample < 4u; sample = sample + 1u) {
                let shifted = live_direction(
                    input.at + step_x * offsets[sample].x + step_y * offsets[sample].y,
                    held_view,
                );
                let shifted_angle = acos(min(max(dot3(shifted, held.sun), -1.0), 1.0));
                coverage = coverage + min(
                    max((0.004675 + 0.5 * half - shifted_angle) / max(half, 0.000001), 0.0),
                    1.0,
                );
            }
            coverage = coverage * 0.25;
            if (coverage > 0.0) {
                let disk = sampled(transmittance, lut_sampler, held.sun.y, held.altitude)
                    * (1.0 / (PI * 0.0000218556));
                radiance = radiance + disk * coverage;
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

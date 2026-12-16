@group(0) @binding(ATMOSPHERE_SETUP) var<storage, read> setup: array<Atmosphere>;
@group(1) @binding(ATMOSPHERE_TRANSMITTANCE) var transmittance: texture_2d<f32>;
@group(1) @binding(ATMOSPHERE_SCATTERING) var scattering: texture_2d<f32>;
@group(1) @binding(ATMOSPHERE_SKY_SAMPLER) var lut_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec2<f32>,
};

struct FragmentIn {
    @location(0) at: vec2<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32) -> VertexOut {
    var x = -1.0;
    var y = -1.0;
    if (vertex == 1u) {
        x = 3.0;
    }
    if (vertex == 2u) {
        y = 3.0;
    }
    var output: VertexOut;
    output.position = vec4<f32>(x, y, 0.0, 1.0);
    output.surface = vec2<f32>(x, y);
    return output;
}

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let held = setup[0u];
    let u = input.at.x * 0.5 + 0.5;
    let v = input.at.y * held.vertical + 0.5;
    let phi = (u - 0.5) * TAU;
    let theta = v * PI;
    let sine = sin(theta);
    let direction = vec4<f32>(sine * sin(phi), cos(theta), 0.0 - sine * cos(phi), 0.0);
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
            var view = vec4<f32>(1.0, 1.0, 1.0, 0.0);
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
                radiance = radiance + view * integrated(in_scattering, local, extinction);
                view = view * local;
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
                    radiance + view * held.ground * sunlight * max(dot3(surface, held.sun), 0.0);
            }
        }
    }
    if (held.disk == 1u) {
        let angle = acos(min(max(dot3(direction, held.sun), -1.0), 1.0));
        let half = 0.5
            * max(
                TAU * (1.0 / held.width) * sin(v * PI),
                PI * (1.0 / held.height),
            );
        let coverage = min(max((0.004675 + half - angle) / (2.0 * half), 0.0), 1.0);
        if (coverage > 0.0) {
            let disk = sampled(transmittance, lut_sampler, held.sun.y, held.altitude)
                * (1.0 / (PI * 0.0000218556));
            radiance = radiance + disk * coverage;
        }
    }
    return vec4<f32>(radiance.x, radiance.y, radiance.z, 1.0);
}

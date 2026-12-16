@group(0) @binding(ATMOSPHERE_SETUP) var<storage, read> setup: array<Atmosphere>;
@group(1) @binding(ATMOSPHERE_TRANSMITTANCE) var transmittance: texture_2d<f32>;
@group(1) @binding(ATMOSPHERE_LUT_SAMPLER) var lut_sampler: sampler;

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
    let cosine = (input.at.x * 0.5 + 0.5) * 2.0 - 1.0;
    let altitude = (input.at.y * held.vertical + 0.5) * ATMOSPHERE_THICKNESS;
    let origin = vec4<f32>(0.0, ATMOSPHERE_GROUND + altitude, 0.0, 0.0);
    let sine = sqrt(max(1.0 - cosine * cosine, 0.0));
    let sun = vec4<f32>(0.0, cosine, 0.0 - sine, 0.0);
    var luminance = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    var transfer = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    for (var index = 0u; index < 64u; index = index + 1u) {
        let rank = 1.0 - 2.0 * (f32(index) + 0.5) * (1.0 / 64.0);
        let radius = sqrt(max(1.0 - rank * rank, 0.0));
        let angle = 2.3999632 * f32(index);
        let direction = vec4<f32>(radius * cos(angle), rank, radius * sin(angle), 0.0);
        let atmosphere = sphere(origin, direction, ATMOSPHERE_TOP);
        if (atmosphere.y > 0.0) {
            let ground = sphere(origin, direction, ATMOSPHERE_GROUND);
            let beyond = ground.x > 0.0;
            var distance = atmosphere.y;
            if (beyond) {
                distance = ground.x;
            }
            let incident = dot3(direction, sun);
            let rayleigh = phase_rayleigh(incident);
            let mie = phase_mie(incident, held.anisotropy);
            let step = distance * (1.0 / 20.0);
            var view = vec4<f32>(1.0, 1.0, 1.0, 0.0);
            var absorbed = vec4<f32>(0.0, 0.0, 0.0, 0.0);
            var lost = vec4<f32>(0.0, 0.0, 0.0, 0.0);
            var start = 0.0;
            for (var _step = 0u; _step < 20u; _step = _step + 1u) {
                let middle = origin + direction * (start + step * 0.3);
                let here = length3(middle) - ATMOSPHERE_GROUND;
                let scattered = thin(held.rayleigh, here);
                let suspended = haze(held.mie, here);
                let extinction =
                    extinction_of(held.rayleigh, held.mie, held.absorption, held.ozone, here);
                let sunlight = sampled(transmittance, lut_sampler, sun.y, here);
                let in_scattering = scattered * (sunlight * rayleigh) + suspended * (sunlight * mie);
                let local = attenuation(extinction, step);
                absorbed = absorbed + view * integrated(in_scattering, local, extinction);
                lost = lost + view * integrated(scattered + suspended, local, extinction);
                view = view * local;
                start += step;
            }
            luminance = luminance + absorbed;
            transfer = transfer + lost;
            if (beyond) {
                let surface = normalized(origin + direction * distance);
                let sunlight = sampled(
                    transmittance,
                    lut_sampler,
                    sun.y,
                    length3(origin + direction * distance) - ATMOSPHERE_GROUND,
                );
                let incidence = dot3(surface, sun);
                if (incidence > 0.0) {
                    luminance = luminance + view * held.ground * sunlight * incidence;
                }
            }
        }
    }
    let scale = 1.0 / 64.0;
    return vec4<f32>(
        luminance.x * scale / max(1.0 - transfer.x * scale, 0.0001),
        luminance.y * scale / max(1.0 - transfer.y * scale, 0.0001),
        luminance.z * scale / max(1.0 - transfer.z * scale, 0.0001),
        1.0,
    );
}

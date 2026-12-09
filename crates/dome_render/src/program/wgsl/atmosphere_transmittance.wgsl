@group(0) @binding(ATMOSPHERE_SETUP) var<storage, read> setup: array<Atmosphere>;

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
    let direction = vec4<f32>(0.0, cosine, 0.0 - sine, 0.0);
    var transmittance = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if (sphere(origin, direction, ATMOSPHERE_GROUND).x <= 0.0) {
        let atmosphere = sphere(origin, direction, ATMOSPHERE_TOP);
        if (atmosphere.y > 0.0) {
            let step = max(atmosphere.y, 0.0) * (1.0 / 40.0);
            var optical = vec4<f32>(0.0, 0.0, 0.0, 0.0);
            var start = 0.0;
            for (var _step = 0u; _step < 40u; _step = _step + 1u) {
                let middle = origin + direction * (start + step * 0.3);
                optical = optical
                    + extinction_of(
                        held.rayleigh,
                        held.mie,
                        held.absorption,
                        held.ozone,
                        length3(middle) - ATMOSPHERE_GROUND,
                    ) * step;
                start += step;
            }
            transmittance = vec4<f32>(
                exp(0.0 - optical.x),
                exp(0.0 - optical.y),
                exp(0.0 - optical.z),
                1.0,
            );
        }
    }
    return transmittance;
}

fn thin(rayleigh: vec4<f32>, altitude: f32) -> vec4<f32> {
    let held = exp(0.0 - altitude * (1.0 / 8.0));
    return vec4<f32>(rayleigh.x * held, rayleigh.y * held, rayleigh.z * held, 0.0);
}

fn haze(mie: vec4<f32>, altitude: f32) -> vec4<f32> {
    let held = exp(0.0 - altitude * (1.0 / 1.2));
    return vec4<f32>(mie.x * held, mie.y * held, mie.z * held, 0.0);
}

fn extinction_of(
    rayleigh: vec4<f32>,
    mie: vec4<f32>,
    absorption: vec4<f32>,
    ozone: vec4<f32>,
    altitude: f32,
) -> vec4<f32> {
    let held_thin = thin(rayleigh, altitude);
    let held_haze = haze(mie, altitude);
    let held_ozone = exp(0.0 - altitude * (1.0 / 1.2));
    let layer = max(1.0 - abs(altitude - 25.0) * (1.0 / 15.0), 0.0);
    return vec4<f32>(
        held_thin.x + held_haze.x + absorption.x * held_ozone + ozone.x * layer,
        held_thin.y + held_haze.y + absorption.y * held_ozone + ozone.y * layer,
        held_thin.z + held_haze.z + absorption.z * held_ozone + ozone.z * layer,
        0.0,
    );
}

fn attenuation(extinction: vec4<f32>, distance: f32) -> vec4<f32> {
    return vec4<f32>(
        exp(0.0 - extinction.x * distance),
        exp(0.0 - extinction.y * distance),
        exp(0.0 - extinction.z * distance),
        1.0,
    );
}

fn integrated(in_scattering: vec4<f32>, local: vec4<f32>, extinction: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        (in_scattering.x - in_scattering.x * local.x) / max(extinction.x, 0.000000000001),
        (in_scattering.y - in_scattering.y * local.y) / max(extinction.y, 0.000000000001),
        (in_scattering.z - in_scattering.z * local.z) / max(extinction.z, 0.000000000001),
        0.0,
    );
}

fn phase_rayleigh(cosine: f32) -> f32 {
    return 0.059683104 * (1.0 + cosine * cosine);
}

fn phase_mie(cosine: f32, anisotropy: f32) -> f32 {
    let numerator = (1.0 - anisotropy * anisotropy) * (1.0 + cosine * cosine);
    let denominator = (2.0 + anisotropy * anisotropy)
        * pow(
            1.0 + anisotropy * anisotropy - 2.0 * anisotropy * cosine,
            1.5,
        );
    return 0.11936621 * numerator / denominator;
}

fn sphere(origin: vec4<f32>, direction: vec4<f32>, radius: f32) -> vec4<f32> {
    let along = dot3(origin, direction);
    let outside = dot3(origin, origin) - radius * radius;
    let discriminant = along * along - outside;
    if (discriminant < 0.0) {
        return vec4<f32>(-1.0, -1.0, 0.0, 0.0);
    }
    let root = sqrt(discriminant);
    return vec4<f32>(0.0 - along - root, 0.0 - along + root, 0.0, 0.0);
}

fn sampled(
    lookup: texture_2d<f32>,
    filter_sampler: sampler,
    cosine: f32,
    altitude: f32,
) -> vec4<f32> {
    return textureSampleLevel(
        lookup,
        filter_sampler,
        vec2<f32>(
            0.5 + 0.5 * cosine,
            clamped(altitude * (1.0 / ATMOSPHERE_THICKNESS), 0.0, 1.0),
        ),
        0.0,
    );
}
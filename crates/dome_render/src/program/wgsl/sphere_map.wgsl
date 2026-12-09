fn ray(at: vec2<f32>) -> vec4<f32> {
    let phi = (at.x - 0.5) * TAU;
    let theta = at.y * PI;
    let sine = sin(theta);
    return vec4<f32>(sine * sin(phi), cos(theta), -sine * cos(phi), 0.0);
}

fn equirect(direction: vec4<f32>) -> vec2<f32> {
    let unit = normalized(direction);
    return vec2<f32>(
        atan2(unit.x, -unit.z) * (1.0 / TAU) + 0.5,
        acos(clamped(unit.y, -1.0, 1.0)) * (1.0 / PI),
    );
}
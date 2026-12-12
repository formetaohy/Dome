@group(0) @binding(OCTA_PANORAMA) var panorama: texture_2d<f32>;
@group(0) @binding(OCTA_SAMPLER) var panorama_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) surface: vec4<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> VertexOut {
    var x = -1.0;
    var y = -1.0;
    if index == 1u {
        x = 3.0;
    }
    if index == 2u {
        y = 3.0;
    }
    var output: VertexOut;
    output.position = vec4<f32>(x, y, 0.0, 1.0);
    output.surface = vec4<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5, 0.0, 0.0);
    return output;
}

fn octa_decode(uv: vec2<f32>) -> vec3<f32> {
    let p = uv * 2.0 - 1.0;
    var d = vec3<f32>(p.x, p.y, 1.0 - (abs(p.x) + abs(p.y)));
    if d.z < 0.0 {
        let fx = 1.0 - abs(d.y);
        let fy = 1.0 - abs(d.x);
        let sx = select(1.0, -1.0, d.x < 0.0);
        let sy = select(1.0, -1.0, d.y < 0.0);
        d = vec3<f32>(fx * sx, fy * sy, d.z);
    }
    return normalize(d);
}

fn sample_panorama(direction: vec3<f32>) -> vec3<f32> {
    return textureSample(panorama, panorama_sampler, equirect(vec4<f32>(direction, 0.0)).xy).rgb;
}

struct FragmentIn {
    @location(0) surface: vec4<f32>,
};

@fragment
fn fragment(input: FragmentIn) -> @location(0) vec4<f32> {
    let direction = octa_decode(input.surface.xy);
    let reference = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(direction.y) > 0.99);
    let tangent = normalize(cross(direction, reference));
    let bitangent = cross(direction, tangent);
    let tilt = 0.2;
    let cos_tilt = cos(tilt);
    let sin_tilt = sin(tilt);
    var color = sample_panorama(normalize(direction * cos_tilt + tangent * sin_tilt)) * 0.125;
    color += sample_panorama(normalize(direction * cos_tilt - tangent * sin_tilt)) * 0.125;
    color += sample_panorama(normalize(direction * cos_tilt + bitangent * sin_tilt)) * 0.125;
    color += sample_panorama(normalize(direction * cos_tilt - bitangent * sin_tilt)) * 0.125;
    color += sample_panorama(direction) * 0.5;
    return vec4<f32>(color, 1.0);
}

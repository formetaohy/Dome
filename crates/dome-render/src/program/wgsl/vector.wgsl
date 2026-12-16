fn clamped(value: f32, low: f32, high: f32) -> f32 {
    return min(max(value, low), high);
}

fn dot3(left: vec4<f32>, right: vec4<f32>) -> f32 {
    return left.x * right.x + left.y * right.y + left.z * right.z;
}

fn length3(value: vec4<f32>) -> f32 {
    return sqrt(dot3(value, value));
}

fn normalized(vector: vec4<f32>) -> vec4<f32> {
    let inverse = 1.0 / max(length3(vector), 0.0000001);
    return vec4<f32>(vector.x * inverse, vector.y * inverse, vector.z * inverse, 0.0);
}

fn turned(first: vec4<f32>, second: vec4<f32>, third: vec4<f32>, vector: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        first.x * vector.x + second.x * vector.y + third.x * vector.z,
        first.y * vector.x + second.y * vector.y + third.y * vector.z,
        first.z * vector.x + second.z * vector.y + third.z * vector.z,
        0.0,
    );
}

fn column(a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, local: vec4<f32>) -> vec4<f32> {
    return a * local.x + b * local.y + c * local.z + d * local.w;
}
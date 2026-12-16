@group(0) @binding(REDUCTION_PARTIALS) var<storage, read> partials: array<f32>;
@group(0) @binding(REDUCTION_TOTAL) var<storage, read_write> total: array<f32>;

@compute @workgroup_size(WORKGROUP)
fn compute(@builtin(local_invocation_index) lid: u32) {
    if (lid < IRRADIANCE_TOTAL_WORDS) {
        let at = (lid / 3u) * IRRADIANCE_COEFFICIENT_WORDS + lid % 3u;
        var sum = 0.0;
        for (var index = 0u; index < IRRADIANCE_PARTIALS; index = index + 1u) {
            sum += partials[index * IRRADIANCE_WORDS + at];
        }
        total[lid] = sum;
    }
}

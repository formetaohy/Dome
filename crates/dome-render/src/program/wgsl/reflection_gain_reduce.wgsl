@group(0) @binding(GAIN_REDUCE_PARTIALS) var<storage, read> partials: array<f32>;
@group(0) @binding(GAIN_TOTAL) var<storage, read_write> total: array<f32>;

@compute @workgroup_size(1)
fn reduce() {
    var sum = 0.0;
    for (var at = 0u; at < arrayLength(&partials); at = at + 1u) {
        sum = sum + partials[at];
    }
    total[0] = sum;
}

fn sampled_texture(held: MaterialTexture, first: vec2<f32>, second: vec2<f32>) -> vec4<f32> {
    return textureSample(
        textures[held.image],
        samplers[held.sampler],
        placed_uv(held, first, second),
    );
}

fn under_cutoff(entry: Material, sampled: vec4<f32>) -> bool {
    return sampled.w * entry.base_color.w < entry.alpha_cutoff;
}

fn masked(entry: Material, sampled: vec4<f32>) -> bool {
    return entry.alpha_mode == ALPHA_MASK && under_cutoff(entry, sampled);
}

fn cutout(entry: Material, first: vec2<f32>, second: vec2<f32>) -> bool {
    if entry.alpha_mode != ALPHA_MASK {
        return false;
    }
    return under_cutoff(entry, sampled_texture(entry.base_color_texture, first, second));
}


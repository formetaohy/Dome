use super::*;

const TRANSPARENCY_RESOLVE: GraphicsShader = GraphicsShader {
    label: "transparency_resolve",
    source: shader!(transparency_resolve),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, RESOLVE_SETTINGS),
        BindingSpec::writable_storage(0, RESOLVE_HEADS),
        BindingSpec::storage(0, RESOLVE_NODES),
        BindingSpec::depth_texture(0, RESOLVE_DEPTH),
        BindingSpec::sampled_texture(1, RESOLVE_SOURCE),
        BindingSpec::filtering_sampler(1, RESOLVE_FILTER),
    ],
    targets: 2,
    tables: None,
};

const CAPTURE_RESOLVE: GraphicsShader = GraphicsShader {
    label: "capture_resolve",
    source: shader!(transparency_resolve),
    vertex: "vertex",
    fragment: "capturing",
    bindings: &[
        BindingSpec::storage(0, RESOLVE_SETTINGS),
        BindingSpec::writable_storage(0, RESOLVE_HEADS),
        BindingSpec::storage(0, RESOLVE_NODES),
        BindingSpec::depth_texture(0, RESOLVE_DEPTH),
        BindingSpec::sampled_texture(1, RESOLVE_SOURCE),
        BindingSpec::filtering_sampler(1, RESOLVE_FILTER),
    ],
    targets: 1,
    tables: None,
};

const BLOOM_EXTRACT: GraphicsShader = GraphicsShader {
    label: "bloom_extract",
    source: shader!(bloom_extract),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, BLOOM_SETTINGS),
        BindingSpec::sampled_texture(1, EXTRACT_SOURCE),
        BindingSpec::filtering_sampler(1, EXTRACT_FILTER),
    ],
    targets: 1,
    tables: None,
};

const BLOOM_DOWN: GraphicsShader = GraphicsShader {
    label: "bloom_down",
    source: shader!(bloom_down),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, BLOOM_SETTINGS),
        BindingSpec::sampled_texture(1, DOWN_SOURCE),
        BindingSpec::filtering_sampler(1, DOWN_FILTER),
    ],
    targets: 1,
    tables: None,
};

const BLOOM_UP: GraphicsShader = GraphicsShader {
    label: "bloom_up",
    source: shader!(bloom_up),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, BLOOM_SETTINGS),
        BindingSpec::sampled_texture(1, UP_LOW),
        BindingSpec::sampled_texture(1, UP_HIGH),
        BindingSpec::filtering_sampler(1, UP_FILTER),
    ],
    targets: 1,
    tables: None,
};

const TONEMAP: GraphicsShader = GraphicsShader {
    label: "tonemap",
    source: shader!(tonemap),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, TONEMAP_SETTINGS),
        BindingSpec::sampled_texture(1, TONEMAP_LIT),
        BindingSpec::sampled_texture(1, TONEMAP_BLOOM),
        BindingSpec::filtering_sampler(1, TONEMAP_FILTER),
        BindingSpec::sampled_texture(1, TONEMAP_COVER),
    ],
    targets: 1,
    tables: None,
};

const SKY: GraphicsShader = GraphicsShader {
    label: "sky",
    source: shader!(sky),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, SKY_VIEW),
        BindingSpec::sampled_texture(1, SKY_RADIANCE),
        BindingSpec::filtering_sampler(1, SKY_SAMPLER),
    ],
    targets: 1,
    tables: None,
};

const TEMPORAL_RESOLVE: GraphicsShader = GraphicsShader {
    label: "temporal_resolve",
    source: shader!(temporal_resolve),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, TEMPORAL_FRAME),
        BindingSpec::sampled_texture(1, TEMPORAL_SOURCE),
        BindingSpec::sampled_texture(1, TEMPORAL_HISTORY),
        BindingSpec::filtering_sampler(1, TEMPORAL_FILTER),
        BindingSpec::sampled_texture(2, TEMPORAL_MOTION),
        BindingSpec::sampled_texture(2, TEMPORAL_PREVIOUS),
        BindingSpec::filtering_sampler(2, TEMPORAL_NEAREST),
    ],
    targets: 1,
    tables: None,
};

const REFLECTION_GAIN_TILES: ComputeShader = ComputeShader {
    label: "reflection gain tiles",
    source: shader!(reflection_gain_tiles),
    entry: "tiles",
    bindings: &[
        BindingSpec::sampled_texture(0, GAIN_CURRENT),
        BindingSpec::sampled_texture(0, GAIN_PREVIOUS),
        BindingSpec::writable_storage(0, GAIN_PARTIALS),
    ],
    workgroup: crate::abi::WORKGROUP,
};

const REFLECTION_GAIN_REDUCE: ComputeShader = ComputeShader {
    label: "reflection gain reduce",
    source: shader!(reflection_gain_reduce),
    entry: "reduce",
    bindings: &[
        BindingSpec::storage(0, GAIN_REDUCE_PARTIALS),
        BindingSpec::writable_storage(0, GAIN_TOTAL),
    ],
    workgroup: 1,
};

pub(crate) fn reflection_gain_tiles() -> &'static ComputeShader {
    &REFLECTION_GAIN_TILES
}

pub(crate) fn reflection_gain_reduce() -> &'static ComputeShader {
    &REFLECTION_GAIN_REDUCE
}

pub(crate) fn transparency_resolve() -> &'static GraphicsShader {
    &TRANSPARENCY_RESOLVE
}
pub(crate) fn capture_resolve() -> &'static GraphicsShader {
    &CAPTURE_RESOLVE
}
pub(crate) fn bloom_extract() -> &'static GraphicsShader {
    &BLOOM_EXTRACT
}
pub(crate) fn bloom_down() -> &'static GraphicsShader {
    &BLOOM_DOWN
}
pub(crate) fn bloom_up() -> &'static GraphicsShader {
    &BLOOM_UP
}
const TRANSMISSION_DOWN: GraphicsShader = GraphicsShader {
    label: "transmission_down",
    source: shader!(transmission_down),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, BLOOM_SETTINGS),
        BindingSpec::sampled_texture(1, TRANSMIT_SOURCE),
        BindingSpec::filtering_sampler(1, TRANSMIT_FILTER),
    ],
    targets: 1,
    tables: None,
};

pub(crate) fn transmission_down() -> &'static GraphicsShader {
    &TRANSMISSION_DOWN
}

const DEPTH_COPY: GraphicsShader = GraphicsShader {
    label: "depth_copy",
    source: shader!(depth_copy),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, BLOOM_SETTINGS),
        BindingSpec::depth_texture(1, DEPTH_SOURCE),
        BindingSpec::non_filtering_sampler(1, DEPTH_FILTER),
    ],
    targets: 1,
    tables: None,
};

pub(crate) fn depth_copy() -> &'static GraphicsShader {
    &DEPTH_COPY
}

const SSAO_BLUR: GraphicsShader = GraphicsShader {
    label: "ssao blur",
    source: shader!(ssao_blur),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, SSAO_FRAME),
        BindingSpec::depth_texture(0, SSAO_DEPTH),
        BindingSpec::sampled_texture(0, SSAO_BLUR_SOURCE),
    ],
    targets: 1,
    tables: None,
};

pub(crate) fn ssao_blur() -> &'static GraphicsShader {
    &SSAO_BLUR
}

pub(crate) fn tonemap() -> &'static GraphicsShader {
    &TONEMAP
}
pub(crate) fn sky_program() -> &'static GraphicsShader {
    &SKY
}
pub(crate) fn temporal_resolve() -> &'static GraphicsShader {
    &TEMPORAL_RESOLVE
}

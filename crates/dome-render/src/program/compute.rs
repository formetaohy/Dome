use super::*;
use crate::abi::WORKGROUP;

const CULL_BINDINGS: &[BindingSpec] = &[
    BindingSpec::storage(0, CULL_VIEW),
    BindingSpec::storage(0, CULL_INSTANCES),
    BindingSpec::writable_storage(0, CULL_VISIBLE),
    BindingSpec::writable_storage(0, CULL_ARGUMENTS),
    BindingSpec::storage(0, CULL_BASES),
    BindingSpec::writable_storage(0, CULL_STATS),
    BindingSpec::unfilterable_texture(0, CULL_HZB),
    BindingSpec::non_filtering_sampler(0, CULL_FILTER),
    BindingSpec::writable_storage(0, CULL_LOD),
    BindingSpec::storage(0, CULL_PALETTE),
    BindingSpec::writable_storage(0, CULL_LOD_COUNTS),
];

const CULL: ComputeShader = ComputeShader {
    label: "cull",
    source: shader!(cull),
    entry: "compute",
    bindings: CULL_BINDINGS,
    workgroup: WORKGROUP,
};

const SHADOW_OCCLUDER: ComputeShader = ComputeShader {
    label: "shadow occluder",
    source: shader!(cull),
    entry: "shadow_occluder",
    bindings: CULL_BINDINGS,
    workgroup: WORKGROUP,
};

const DEPTH_CULL: ComputeShader = ComputeShader {
    label: "depth cull",
    source: shader!(cull),
    entry: "depth",
    bindings: CULL_BINDINGS,
    workgroup: WORKGROUP,
};

const CAPTURE_CULL: ComputeShader = ComputeShader {
    label: "capture cull",
    source: shader!(cull),
    entry: "captured",
    bindings: CULL_BINDINGS,
    workgroup: WORKGROUP,
};

const CLUSTER_APPEND: ComputeShader = ComputeShader {
    label: "cluster append",
    source: shader!(cluster_append),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, CLUSTER_VIEW),
        BindingSpec::storage(0, CLUSTER_POINTS),
        BindingSpec::writable_storage(0, CLUSTER_RANGES),
        BindingSpec::writable_storage(0, CLUSTER_IDS),
        BindingSpec::writable_storage(0, CLUSTER_RESERVED),
        BindingSpec::writable_storage(0, CLUSTER_STATS),
    ],
    workgroup: WORKGROUP,
};

const VSM_BLUR_HORIZONTAL: ComputeShader = ComputeShader {
    label: "vsm blur horizontal",
    source: shader!(vsm_blur_h),
    entry: "blur_horizontal",
    bindings: &[
        BindingSpec::depth_texture(0, VSM_SOURCE),
        BindingSpec::storage_texture(0, VSM_DEST),
        BindingSpec::storage(0, VSM_BOUNDS),
    ],
    workgroup: WORKGROUP,
};

const VSM_BLUR_VERTICAL: ComputeShader = ComputeShader {
    label: "vsm blur vertical",
    source: shader!(vsm_blur_v),
    entry: "blur_vertical",
    bindings: &[
        BindingSpec::unfilterable_texture(0, VSM_SOURCE),
        BindingSpec::storage_texture(0, VSM_DEST),
        BindingSpec::storage(0, VSM_BOUNDS),
    ],
    workgroup: WORKGROUP,
};

const OCTA_BLEND: ComputeShader = ComputeShader {
    label: "octa blend",
    source: shader!(octa_blend),
    entry: "blend",
    bindings: &[
        BindingSpec::unfilterable_texture(0, OCTBLEND_SOURCE),
        BindingSpec::sampled_texture(0, OCTBLEND_ATLAS),
        BindingSpec::storage_texture_rgba16(0, OCTBLEND_DEST),
        BindingSpec::storage(0, OCTBLEND_PARAMS),
    ],
    workgroup: WORKGROUP,
};

pub(crate) fn octa_blending() -> &'static ComputeShader {
    &OCTA_BLEND
}

const PROBE_WIDE_BLUR: ComputeShader = ComputeShader {
    label: "probe wide blur",
    source: shader!(probe_wide_blur),
    entry: "blur",
    bindings: &[
        BindingSpec::unfilterable_texture(0, PROBEWIDE_SOURCE),
        BindingSpec::storage_texture_rgba16(0, PROBEWIDE_DEST),
    ],
    workgroup: WORKGROUP,
};

pub(crate) fn probe_wide_blur() -> &'static ComputeShader {
    &PROBE_WIDE_BLUR
}

const SSAO: ComputeShader = ComputeShader {
    label: "ssao",
    source: shader!(ssao),
    entry: "occlusion",
    bindings: &[
        BindingSpec::storage(0, SSAO_FRAME),
        BindingSpec::depth_texture(0, SSAO_DEPTH),
        BindingSpec::storage_texture_rgba16(0, SSAO_DEST),
    ],
    workgroup: WORKGROUP,
};

const SKINNING: ComputeShader = ComputeShader {
    label: "skinning",
    source: shader!(skinning),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, SKIN_WORLDS),
        BindingSpec::storage(0, SKIN_BINDS),
        BindingSpec::writable_storage(0, SKIN_PALETTES),
    ],
    workgroup: WORKGROUP,
};

pub(crate) fn skinning() -> &'static ComputeShader {
    &SKINNING
}

pub(crate) fn ssao() -> &'static ComputeShader {
    &SSAO
}

pub(crate) fn vsm_blur_horizontal() -> &'static ComputeShader {
    &VSM_BLUR_HORIZONTAL
}

pub(crate) fn vsm_blur_vertical() -> &'static ComputeShader {
    &VSM_BLUR_VERTICAL
}

pub(crate) fn culling() -> &'static ComputeShader {
    &CULL
}
pub(crate) fn depth_culling() -> &'static ComputeShader {
    &DEPTH_CULL
}
pub(crate) fn capture_culling() -> &'static ComputeShader {
    &CAPTURE_CULL
}
pub(crate) fn shadow_occluding() -> &'static ComputeShader {
    &SHADOW_OCCLUDER
}
pub(crate) fn cluster_appending() -> &'static ComputeShader {
    &CLUSTER_APPEND
}

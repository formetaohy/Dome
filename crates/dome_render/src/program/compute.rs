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

const CUBE_CULL: ComputeShader = ComputeShader {
    label: "cube cull",
    source: shader!(cull),
    entry: "cube",
    bindings: &[
        BindingSpec::storage(0, CULL_VIEW),
        BindingSpec::storage(0, CULL_INSTANCES),
        BindingSpec::writable_storage(0, CULL_VISIBLE),
        BindingSpec::writable_storage(0, CULL_ARGUMENTS),
        BindingSpec::storage(0, CULL_BASES),
        BindingSpec::writable_storage(0, CULL_STATS),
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
pub(crate) fn shadow_occluding() -> &'static ComputeShader {
    &SHADOW_OCCLUDER
}
pub(crate) fn cluster_appending() -> &'static ComputeShader {
    &CLUSTER_APPEND
}
pub(crate) fn cube_culling() -> &'static ComputeShader {
    &CUBE_CULL
}

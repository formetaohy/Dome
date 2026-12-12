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

const SHADOW_REMAINDER: ComputeShader = ComputeShader {
    label: "shadow remainder",
    source: shader!(cull),
    entry: "shadow_remainder",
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

pub(crate) fn culling() -> &'static ComputeShader {
    &CULL
}
pub(crate) fn depth_culling() -> &'static ComputeShader {
    &DEPTH_CULL
}
pub(crate) fn shadow_occluding() -> &'static ComputeShader {
    &SHADOW_OCCLUDER
}
pub(crate) fn shadow_remaining() -> &'static ComputeShader {
    &SHADOW_REMAINDER
}
pub(crate) fn cluster_appending() -> &'static ComputeShader {
    &CLUSTER_APPEND
}
pub(crate) fn cube_culling() -> &'static ComputeShader {
    &CUBE_CULL
}

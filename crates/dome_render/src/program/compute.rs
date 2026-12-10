use super::*;
use crate::abi::WORKGROUP;

const CULL_BINDINGS: &[BindingSpec] = &[
    BindingSpec::storage(0, CULL_VIEW),
    BindingSpec::storage(0, CULL_INSTANCES),
    BindingSpec::writable_storage(0, CULL_VISIBLE),
    BindingSpec::writable_storage(0, CULL_ARGUMENTS),
    BindingSpec::unfilterable_texture(0, CULL_HZB),
    BindingSpec::non_filtering_sampler(0, CULL_FILTER),
    BindingSpec::storage(0, CULL_BASES),
    BindingSpec::writable_storage(0, CULL_STATS),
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

const SHADOW_REMAINDER: ComputeShader = ComputeShader {
    label: "shadow remainder",
    source: shader!(cull),
    entry: "shadow_remainder",
    bindings: CULL_BINDINGS,
    workgroup: WORKGROUP,
};

const CLUSTER: ComputeShader = ComputeShader {
    label: "cluster",
    source: shader!(cluster),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, CLUSTER_VIEW),
        BindingSpec::storage(0, CLUSTER_POINTS),
        BindingSpec::writable_storage(0, CLUSTER_GRID),
    ],
    workgroup: WORKGROUP,
};

const CUBE_CULL: ComputeShader = ComputeShader {
    label: "cube cull",
    source: shader!(cull),
    entry: "cube",
    bindings: &[
        BindingSpec::storage(0, CUBE_CULL_VIEW),
        BindingSpec::storage(0, CUBE_CULL_INSTANCES),
        BindingSpec::writable_storage(0, CUBE_CULL_VISIBLE),
        BindingSpec::writable_storage(0, CUBE_CULL_ARGUMENTS),
        BindingSpec::storage(0, CUBE_CULL_BASES),
        BindingSpec::writable_storage(0, CUBE_CULL_STATS),
        BindingSpec::storage(0, CUBE_CULL_LAYOUT),
    ],
    workgroup: WORKGROUP,
};

pub(crate) fn culling() -> &'static ComputeShader {
    &CULL
}
pub(crate) fn shadow_occluding() -> &'static ComputeShader {
    &SHADOW_OCCLUDER
}
pub(crate) fn shadow_remaining() -> &'static ComputeShader {
    &SHADOW_REMAINDER
}
pub(crate) fn clustering() -> &'static ComputeShader {
    &CLUSTER
}
pub(crate) fn cube_culling() -> &'static ComputeShader {
    &CUBE_CULL
}

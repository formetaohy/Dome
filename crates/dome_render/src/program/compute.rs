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

const CLUSTER_COUNT: ComputeShader = ComputeShader {
    label: "cluster count",
    source: shader!(cluster),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, CLUSTER_VIEW),
        BindingSpec::storage(0, CLUSTER_POINTS),
        BindingSpec::writable_storage(0, CLUSTER_COUNTS),
        BindingSpec::writable_storage(0, CLUSTER_STATS),
    ],
    workgroup: WORKGROUP,
};

const CLUSTER_SCAN: ComputeShader = ComputeShader {
    label: "cluster scan",
    source: shader!(cluster_scan),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, SCAN_VIEW),
        BindingSpec::writable_storage(0, SCAN_COUNTS),
        BindingSpec::writable_storage(0, SCAN_RANGES),
        BindingSpec::writable_storage(0, SCAN_RESERVED),
    ],
    workgroup: WORKGROUP,
};

const CLUSTER_SCATTER: ComputeShader = ComputeShader {
    label: "cluster scatter",
    source: shader!(cluster_scatter),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, SCATTER_VIEW),
        BindingSpec::storage(0, SCATTER_POINTS),
        BindingSpec::writable_storage(0, SCATTER_COUNTS),
        BindingSpec::storage(0, SCATTER_RANGES),
        BindingSpec::writable_storage(0, SCATTER_IDS),
        BindingSpec::writable_storage(0, SCATTER_STATS),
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
pub(crate) fn cluster_counting() -> &'static ComputeShader {
    &CLUSTER_COUNT
}
pub(crate) fn cluster_scanning() -> &'static ComputeShader {
    &CLUSTER_SCAN
}
pub(crate) fn cluster_scattering() -> &'static ComputeShader {
    &CLUSTER_SCATTER
}
pub(crate) fn cube_culling() -> &'static ComputeShader {
    &CUBE_CULL
}

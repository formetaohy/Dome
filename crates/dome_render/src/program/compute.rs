use super::*;
use crate::abi::WORKGROUP;

const CULL: ComputeShader = ComputeShader {
    label: "cull",
    source: concat!(
        include_str!(concat!(env!("OUT_DIR"), "/constants.wgsl")),
        include_str!("wgsl/abi.wgsl"),
        include_str!("wgsl/cull.wgsl"),
    ),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, CULL_VIEW),
        BindingSpec::storage(0, CULL_INSTANCES),
        BindingSpec::writable_storage(0, CULL_VISIBLE),
        BindingSpec::writable_storage(0, CULL_ARGUMENTS),
        BindingSpec::unfilterable_texture(0, CULL_HZB),
        BindingSpec::non_filtering_sampler(0, CULL_FILTER),
        BindingSpec::storage(0, CULL_BASES),
    ],
    workgroup: WORKGROUP,
};

const CLUSTER: ComputeShader = ComputeShader {
    label: "cluster",
    source: concat!(
        include_str!(concat!(env!("OUT_DIR"), "/constants.wgsl")),
        include_str!("wgsl/abi.wgsl"),
        include_str!("wgsl/cluster.wgsl"),
    ),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, CLUSTER_VIEW),
        BindingSpec::storage(0, CLUSTER_POINTS),
        BindingSpec::writable_storage(0, CLUSTER_GRID),
    ],
    workgroup: WORKGROUP,
};

pub(crate) fn culling() -> &'static ComputeShader {
    &CULL
}
pub(crate) fn clustering() -> &'static ComputeShader {
    &CLUSTER
}

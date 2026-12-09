use super::*;

const HZB_BASE: GraphicsShader = GraphicsShader {
    label: "hzb_base",
    source: shader!(hzb_base),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, HZB_ORIENTATION_BINDING),
        BindingSpec::depth_texture(1, HZB_SOURCE_BINDING),
        BindingSpec::non_filtering_sampler(1, HZB_SAMPLER_BINDING),
    ],
    targets: 1,
    tables: None,
};

const HZB_REDUCE: GraphicsShader = GraphicsShader {
    label: "hzb_reduce",
    source: shader!(hzb_reduce),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, HZB_ORIENTATION_BINDING),
        BindingSpec::unfilterable_texture(1, HZB_SOURCE_BINDING),
        BindingSpec::non_filtering_sampler(1, HZB_SAMPLER_BINDING),
    ],
    targets: 1,
    tables: None,
};

pub(crate) fn hzb_base() -> &'static GraphicsShader {
    &HZB_BASE
}
pub(crate) fn hzb_reduce() -> &'static GraphicsShader {
    &HZB_REDUCE
}

use super::*;

const CAPTURE: GraphicsShader = GraphicsShader {
    label: "capture",
    source: shader!(capture),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, CAPTURE_SETUP),
        BindingSpec::sampled_texture(1, CAPTURE_ATLAS),
        BindingSpec::filtering_sampler(1, CAPTURE_SAMPLER),
        BindingSpec::depth_texture(1, CAPTURE_DEPTH),
    ],
    targets: 2,
    tables: None,
};

pub(crate) fn capture_conversion() -> &'static GraphicsShader {
    &CAPTURE
}

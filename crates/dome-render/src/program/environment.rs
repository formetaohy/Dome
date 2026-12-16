use super::*;
use crate::abi::WORKGROUP;

const PREFILTER: GraphicsShader = GraphicsShader {
    label: "prefilter",
    source: shader!(prefilter),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, PREFILTER_LEVEL),
        BindingSpec::sampled_texture(1, PREFILTER_PANORAMA),
        BindingSpec::filtering_sampler(1, PREFILTER_SAMPLER),
    ],
    targets: 1,
    tables: None,
};

const INTEGRATION: GraphicsShader = GraphicsShader {
    label: "integration",
    source: shader!(irradiance_integrate),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, INTEGRATION_SETUP),
        BindingSpec::writable_storage(0, INTEGRATION_PARTIALS),
        BindingSpec::sampled_texture(1, INTEGRATION_PANORAMA),
        BindingSpec::filtering_sampler(1, INTEGRATION_SAMPLER),
    ],
    targets: 1,
    tables: None,
};

const IRRADIANCE_REDUCTION: ComputeShader = ComputeShader {
    label: "irradiance_reduction",
    source: shader!(irradiance_reduce),
    entry: "compute",
    bindings: &[
        BindingSpec::storage(0, REDUCTION_PARTIALS),
        BindingSpec::writable_storage(0, REDUCTION_TOTAL),
    ],
    workgroup: WORKGROUP,
};

const TRANSMITTANCE: GraphicsShader = GraphicsShader {
    label: "atmosphere_transmittance",
    source: shader!(atmosphere_transmittance),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[BindingSpec::storage(0, ATMOSPHERE_SETUP)],
    targets: 1,
    tables: None,
};

const SCATTERING: GraphicsShader = GraphicsShader {
    label: "atmosphere_scattering",
    source: shader!(atmosphere_scattering),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, ATMOSPHERE_SETUP),
        BindingSpec::sampled_texture(1, ATMOSPHERE_TRANSMITTANCE),
        BindingSpec::filtering_sampler(1, ATMOSPHERE_LUT_SAMPLER),
    ],
    targets: 1,
    tables: None,
};

const ATMOSPHERE_SKY: GraphicsShader = GraphicsShader {
    label: "atmosphere_sky",
    source: shader!(atmosphere_sky),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, ATMOSPHERE_SETUP),
        BindingSpec::sampled_texture(1, ATMOSPHERE_TRANSMITTANCE),
        BindingSpec::sampled_texture(1, ATMOSPHERE_SCATTERING),
        BindingSpec::filtering_sampler(1, ATMOSPHERE_SKY_SAMPLER),
    ],
    targets: 1,
    tables: None,
};

pub(crate) fn prefiltering() -> &'static GraphicsShader {
    &PREFILTER
}

pub(crate) fn integrating() -> &'static GraphicsShader {
    &INTEGRATION
}

pub(crate) fn irradiance_reduction_program() -> &'static ComputeShader {
    &IRRADIANCE_REDUCTION
}

pub(crate) fn atmosphere_transmittance_program() -> &'static GraphicsShader {
    &TRANSMITTANCE
}

pub(crate) fn atmosphere_scattering_program() -> &'static GraphicsShader {
    &SCATTERING
}

pub(crate) fn atmosphere_sky_program() -> &'static GraphicsShader {
    &ATMOSPHERE_SKY
}

const ATMOSPHERE_LIVE: GraphicsShader = GraphicsShader {
    label: "atmosphere_live",
    source: shader!(atmosphere_live),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, SKY_VIEW),
        BindingSpec::storage(1, LIVE_SETUP),
        BindingSpec::sampled_texture(1, ATMOSPHERE_TRANSMITTANCE),
        BindingSpec::sampled_texture(1, ATMOSPHERE_SCATTERING),
        BindingSpec::filtering_sampler(1, ATMOSPHERE_SKY_SAMPLER),
    ],
    targets: 2,
    tables: None,
};

pub(crate) fn atmosphere_live_program() -> &'static GraphicsShader {
    &ATMOSPHERE_LIVE
}

macro_rules! shader {
    ($name:ident) => {
        include_str!(concat!(
            env!("OUT_DIR"),
            "/shaders/",
            stringify!($name),
            ".wgsl"
        ))
    };
}

mod capture;
mod compute;
mod environment;
mod forward;
mod hzb;
mod post;

pub(crate) use capture::capture_conversion;
pub(crate) use compute::{
    capture_culling, cluster_appending, culling, depth_culling, octa_blending, probe_wide_blur,
    shadow_occluding, skinning, ssao, vsm_blur_horizontal, vsm_blur_vertical,
};
pub(crate) use environment::{
    atmosphere_live_program, atmosphere_scattering_program, atmosphere_sky_program,
    atmosphere_transmittance_program, integrating, irradiance_reduction_program, prefiltering,
};
pub(crate) use forward::{
    capturing, debug_lines, depth_prepass, instancing, octa_baking, picking, shadow_clear,
    shadowing,
};
pub(crate) use hzb::{hzb_base, hzb_reduce};
pub(crate) use post::{
    bloom_down, bloom_extract, bloom_up, capture_resolve, depth_copy, reflection_gain_reduce,
    reflection_gain_tiles, sky_program, ssao_blur, temporal_resolve, tonemap, transmission_down,
    transparency_resolve,
};

pub(crate) use crate::abi::{
    ATMOSPHERE_LUT_SAMPLER, ATMOSPHERE_SCATTERING, ATMOSPHERE_SETUP, ATMOSPHERE_SKY_SAMPLER,
    ATMOSPHERE_TRANSMITTANCE, BATCH_MORPHS, BATCH_SKINS, BATCH_VERTICES, BLOOM_SETTINGS,
    CAPTURE_ATLAS, CAPTURE_DEPTH, CAPTURE_SAMPLER, CAPTURE_SETUP, CLUSTER_IDS, CLUSTER_POINTS,
    CLUSTER_RANGES, CLUSTER_RESERVED, CLUSTER_STATS, CLUSTER_VIEW, CULL_ARGUMENTS, CULL_BASES,
    CULL_FILTER, CULL_HZB, CULL_INSTANCES, CULL_LOD, CULL_LOD_COUNTS, CULL_PALETTE, CULL_STATS,
    CULL_VIEW, CULL_VISIBLE, DEPTH_FILTER, DEPTH_SOURCE, DOWN_FILTER, DOWN_SOURCE, DRAW_AO,
    DRAW_CASCADES, DRAW_CONTROL, DRAW_DEPTH, DRAW_HEADS, DRAW_INSTANCES, DRAW_LIGHT,
    DRAW_LIGHT_IDS, DRAW_LIGHTS, DRAW_MATERIALS, DRAW_MOMENTS, DRAW_MOTION, DRAW_NODES,
    DRAW_PALETTE, DRAW_POINT_LIGHTS, DRAW_PROBE_ATLAS, DRAW_PROBE_GRID, DRAW_PROBE_SLOTS,
    DRAW_PROBE_WIDE, DRAW_SETTINGS, DRAW_SHADOW_PAGES, DRAW_TRANSMISSION,
    DRAW_TRANSMISSION_SAMPLER, EXTRACT_FILTER, EXTRACT_SOURCE, GAIN_CURRENT, GAIN_PARTIALS,
    GAIN_PREVIOUS, GAIN_REDUCE_PARTIALS, GAIN_TOTAL, HZB_ORIENTATION_BINDING, HZB_SAMPLER_BINDING,
    HZB_SOURCE_BINDING, INTEGRATION_PANORAMA, INTEGRATION_PARTIALS, INTEGRATION_SAMPLER,
    INTEGRATION_SETUP, LINE_SEGMENTS, LINE_VIEW, LIVE_SETUP, MIP_FILTER, MIP_SOURCE, OCTA_PANORAMA,
    OCTA_SAMPLER, OCTBLEND_ATLAS, OCTBLEND_DEST, OCTBLEND_PARAMS, OCTBLEND_SOURCE, PREFILTER_LEVEL,
    PREFILTER_PANORAMA, PREFILTER_SAMPLER, PROBEWIDE_DEST, PROBEWIDE_SOURCE, REDUCTION_PARTIALS,
    REDUCTION_TOTAL, RESOLVE_DEPTH, RESOLVE_FILTER, RESOLVE_HEADS, RESOLVE_NODES, RESOLVE_SETTINGS,
    RESOLVE_SOURCE, SCENE_INSTANCES, SCENE_MATERIALS, SCENE_PALETTE, SHADE_BRDF,
    SHADE_BRDF_SAMPLER, SHADE_RADIANCE, SHADE_RADIANCE_SAMPLER, SHADOW_SAMPLER, SHADOW_SHADOW,
    SKIN_BINDS, SKIN_PALETTES, SKIN_WORLDS, SKY_RADIANCE, SKY_SAMPLER, SKY_VIEW, SSAO_BLUR_SOURCE,
    SSAO_DEPTH, SSAO_DEST, SSAO_FRAME, TABLE_SAMPLERS, TABLE_TEXTURES, TEMPORAL_FILTER,
    TEMPORAL_FRAME, TEMPORAL_HISTORY, TEMPORAL_MOTION, TEMPORAL_NEAREST, TEMPORAL_PREVIOUS,
    TEMPORAL_SOURCE, TONEMAP_BLOOM, TONEMAP_COVER, TONEMAP_FILTER, TONEMAP_LIT, TONEMAP_SETTINGS,
    TRANSMIT_FILTER, TRANSMIT_SOURCE, UP_FILTER, UP_HIGH, UP_LOW, VIEW_VIEW, VIEW_VISIBLE,
    VSM_BOUNDS, VSM_DEST, VSM_SOURCE,
};
use crate::material;
use dome_gpu::{
    BindingKind, BindingSpec, ComputeShader, Device, GpuUnavailable, GraphicsShader, TableCapacity,
};

pub(crate) fn table_capacity(device: &Device) -> Result<TableCapacity, GpuUnavailable> {
    let declarations = forward::declarations();
    let texture_tables = declarations
        .iter()
        .map(|shader| tables(shader, BindingKind::TextureTable))
        .max()
        .unwrap_or(0);
    let sampler_tables = declarations
        .iter()
        .map(|shader| tables(shader, BindingKind::SamplerTable))
        .max()
        .unwrap_or(0);
    let capacity =
        TableCapacity::of(device.limits(), texture_tables, sampler_tables).ok_or_else(|| {
            GpuUnavailable::NoAdapter(format!(
                "the adapter binds no resource tables: {:?}",
                device.limits()
            ))
        })?;
    let page_textures = material::DEFAULT_TEXTURES + material::IMAGE_SLOTS;
    let page_samplers = material::DEFAULT_SAMPLERS + material::IMAGE_SLOTS;
    if capacity.textures < page_textures {
        return Err(GpuUnavailable::NoAdapter(format!(
            "the adapter binds {} images per table where a material page holds {page_textures}",
            capacity.textures,
        )));
    }
    if capacity.samplers < page_samplers {
        return Err(GpuUnavailable::NoAdapter(format!(
            "the adapter binds {} samplers per table where a material page holds {page_samplers}",
            capacity.samplers,
        )));
    }
    Ok(capacity)
}

fn tables(shader: &GraphicsShader, kind: BindingKind) -> u32 {
    shader
        .bindings
        .iter()
        .filter(|binding| binding.kind == kind)
        .count() as u32
}

const MIP: GraphicsShader = GraphicsShader {
    label: "mip",
    source: shader!(mip),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::sampled_texture(0, MIP_SOURCE),
        BindingSpec::filtering_sampler(0, MIP_FILTER),
    ],
    targets: 1,
    tables: None,
};

pub(crate) fn mip() -> &'static GraphicsShader {
    &MIP
}

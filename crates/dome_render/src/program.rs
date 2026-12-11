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
    cluster_counting, cluster_scanning, cluster_scattering, cube_culling, culling, depth_culling,
    shadow_occluding, shadow_remaining,
};
pub(crate) use environment::{
    atmosphere_scattering_program, atmosphere_sky_program, atmosphere_transmittance_program,
    integrating, irradiance_reduction_program, prefiltering,
};
pub(crate) use forward::{
    capturing, debug_lines, depth_prepass, instancing, picking, shadow_clear, shadowing,
};
pub(crate) use hzb::{hzb_base, hzb_reduce};
pub(crate) use post::{
    bloom_down, bloom_extract, bloom_up, capture_resolve, sky_program, temporal_resolve, tonemap,
    transparency_resolve, upsample,
};

pub(crate) use crate::abi::{
    ATMOSPHERE_LUT_SAMPLER, ATMOSPHERE_SCATTERING, ATMOSPHERE_SETUP, ATMOSPHERE_SKY_SAMPLER,
    ATMOSPHERE_TRANSMITTANCE, BATCH_SKINS, BATCH_VERTICES, BLOOM_SETTINGS, CAPTURE_ATLAS,
    CAPTURE_DEPTH, CAPTURE_SAMPLER, CAPTURE_SETUP, CLUSTER_COUNTS, CLUSTER_POINTS, CLUSTER_STATS,
    CLUSTER_VIEW, CULL_ARGUMENTS, CULL_BASES, CULL_FILTER, CULL_HZB, CULL_INSTANCES, CULL_STATS,
    CULL_VIEW, CULL_VISIBLE, DOWN_FILTER, DOWN_SOURCE, DRAW_CASCADES, DRAW_CONTROL, DRAW_HEADS,
    DRAW_INSTANCES, DRAW_LIGHT, DRAW_LIGHT_IDS, DRAW_LIGHTS, DRAW_MATERIALS, DRAW_MOTION,
    DRAW_NODES, DRAW_PALETTE, DRAW_POINT_LIGHTS, DRAW_PROBES, DRAW_SETTINGS, EXTRACT_FILTER,
    EXTRACT_SOURCE, HZB_ORIENTATION_BINDING, HZB_SAMPLER_BINDING, HZB_SOURCE_BINDING,
    INTEGRATION_PANORAMA, INTEGRATION_PARTIALS, INTEGRATION_SAMPLER, INTEGRATION_SETUP,
    LINE_SEGMENTS, LINE_VIEW, POINT_SHADOW_SAMPLER, POINT_SHADOW_TEXTURE, PREFILTER_LEVEL,
    PREFILTER_PANORAMA, PREFILTER_SAMPLER, PROBE_SAMPLERS, PROBE_TEXTURES, REDUCTION_PARTIALS,
    REDUCTION_TOTAL, RESOLVE_DEPTH, RESOLVE_FILTER, RESOLVE_HEADS, RESOLVE_NODES, RESOLVE_SETTINGS,
    RESOLVE_SOURCE, SCAN_COUNTS, SCAN_RANGES, SCAN_RESERVED, SCAN_VIEW, SCATTER_COUNTS,
    SCATTER_IDS, SCATTER_POINTS, SCATTER_RANGES, SCATTER_STATS, SCATTER_VIEW, SCENE_INSTANCES,
    SCENE_MATERIALS, SCENE_PALETTE, SHADE_BRDF, SHADE_BRDF_SAMPLER, SHADE_RADIANCE,
    SHADE_RADIANCE_SAMPLER, SHADOW_SAMPLER, SHADOW_SHADOW, SKY_RADIANCE, SKY_SAMPLER, SKY_VIEW,
    TABLE_SAMPLERS, TABLE_TEXTURES, TEMPORAL_FILTER, TEMPORAL_FRAME, TEMPORAL_HISTORY,
    TEMPORAL_MOTION, TEMPORAL_NEAREST, TEMPORAL_PREVIOUS, TEMPORAL_SOURCE, TONEMAP_BLOOM,
    TONEMAP_COVER, TONEMAP_FILTER, TONEMAP_LIT, TONEMAP_SETTINGS, UP_FILTER, UP_HIGH, UP_LOW,
    UPSAMPLE_COVER, UPSAMPLE_DEPTH, UPSAMPLE_SETTINGS, UPSAMPLE_SOURCE, VIEW_VIEW, VIEW_VISIBLE,
};
use crate::material;
use dome_gpu::{BindingKind, BindingSpec, ComputeShader, Device, GraphicsShader, TableCapacity};

pub(crate) fn table_capacity(device: &Device) -> TableCapacity {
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
    let capacity = TableCapacity::of(device.limits(), texture_tables, sampler_tables)
        .unwrap_or_else(|| {
            panic!(
                "the adapter binds no resource tables: {:?}",
                device.limits()
            )
        });
    let page_textures = material::DEFAULT_TEXTURES + material::IMAGE_SLOTS;
    let page_samplers = material::DEFAULT_SAMPLERS + material::IMAGE_SLOTS;
    assert!(
        capacity.textures >= page_textures,
        "the adapter binds {} images per table where a material page holds {page_textures}",
        capacity.textures,
    );
    assert!(
        capacity.samplers >= page_samplers,
        "the adapter binds {} samplers per table where a material page holds {page_samplers}",
        capacity.samplers,
    );
    capacity
}

fn tables(shader: &GraphicsShader, kind: BindingKind) -> u32 {
    shader
        .bindings
        .iter()
        .filter(|binding| binding.kind == kind)
        .count() as u32
}

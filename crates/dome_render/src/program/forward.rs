use super::*;

const INSTANCING_SOURCE: &str = concat!(
    include_str!(concat!(env!("OUT_DIR"), "/constants.wgsl")),
    include_str!("wgsl/abi.wgsl"),
    include_str!("wgsl/instancing.bindings.wgsl"),
    include_str!("wgsl/cutout.wgsl"),
    include_str!("wgsl/skin.wgsl"),
    include_str!("wgsl/instancing.wgsl"),
);

const DRAW_BINDINGS: &[BindingSpec] = &[
    BindingSpec::storage(0, DRAW_LIGHT),
    BindingSpec::storage(0, DRAW_CASCADES),
    BindingSpec::storage(0, DRAW_MATERIALS),
    BindingSpec::storage(0, DRAW_PALETTE),
    BindingSpec::writable_storage(0, DRAW_HEADS),
    BindingSpec::writable_storage(0, DRAW_NODES),
    BindingSpec::storage(0, DRAW_SETTINGS),
    BindingSpec::storage(0, DRAW_PROBES),
    BindingSpec::storage(0, DRAW_LIGHTS),
    BindingSpec::storage(0, DRAW_POINT_LIGHTS),
    BindingSpec::storage(0, DRAW_INSTANCES),
    BindingSpec::storage(0, DRAW_MOTION),
    BindingSpec::writable_storage(0, DRAW_CONTROL),
    BindingSpec::depth_texture(0, SHADOW_SHADOW),
    BindingSpec::comparison_sampler(0, SHADOW_SAMPLER),
    BindingSpec::sampled_texture(0, SHADE_RADIANCE),
    BindingSpec::filtering_sampler(0, SHADE_RADIANCE_SAMPLER),
    BindingSpec::sampled_texture(0, SHADE_BRDF),
    BindingSpec::filtering_sampler(0, SHADE_BRDF_SAMPLER),
    BindingSpec::depth_texture(0, POINT_SHADOW_TEXTURE),
    BindingSpec::comparison_sampler(0, POINT_SHADOW_SAMPLER),
    BindingSpec::texture_table(0, PROBE_TEXTURES),
    BindingSpec::sampler_table(0, PROBE_SAMPLERS),
    BindingSpec::texture_table(1, TABLE_TEXTURES),
    BindingSpec::sampler_table(1, TABLE_SAMPLERS),
    BindingSpec::storage(2, VIEW_VIEW),
    BindingSpec::storage(2, VIEW_VISIBLE),
    BindingSpec::storage(3, BATCH_VERTICES),
    BindingSpec::storage(3, BATCH_SKINS),
];

const INSTANCING: GraphicsShader = GraphicsShader {
    label: "instancing",
    source: INSTANCING_SOURCE,
    vertex: "vertex",
    fragment: "fragment",
    bindings: DRAW_BINDINGS,
    targets: 2,
    tables: None,
};

const CAPTURING: GraphicsShader = GraphicsShader {
    label: "capturing",
    source: INSTANCING_SOURCE,
    vertex: "vertex",
    fragment: "capturing",
    bindings: DRAW_BINDINGS,
    targets: 1,
    tables: None,
};

const GEOMETRY_BINDINGS: &[BindingSpec] = &[
    BindingSpec::storage(0, SCENE_PALETTE),
    BindingSpec::storage(0, SCENE_MATERIALS),
    BindingSpec::storage(0, SCENE_INSTANCES),
    BindingSpec::texture_table(1, TABLE_TEXTURES),
    BindingSpec::sampler_table(1, TABLE_SAMPLERS),
    BindingSpec::storage(2, VIEW_VIEW),
    BindingSpec::storage(2, VIEW_VISIBLE),
    BindingSpec::storage(3, BATCH_VERTICES),
    BindingSpec::storage(3, BATCH_SKINS),
];

const SHADOWING: GraphicsShader = GraphicsShader {
    label: "shadowing",
    source: concat!(
        include_str!(concat!(env!("OUT_DIR"), "/constants.wgsl")),
        include_str!("wgsl/abi.wgsl"),
        include_str!("wgsl/geometry.bindings.wgsl"),
        include_str!("wgsl/cutout.wgsl"),
        include_str!("wgsl/skin.wgsl"),
        include_str!("wgsl/shadowing.wgsl"),
    ),
    vertex: "vertex",
    fragment: "fragment",
    bindings: GEOMETRY_BINDINGS,
    targets: 0,
    tables: None,
};

const DEPTH_PREPASS_SOURCE: &str = concat!(
    include_str!(concat!(env!("OUT_DIR"), "/constants.wgsl")),
    include_str!("wgsl/abi.wgsl"),
    include_str!("wgsl/geometry.bindings.wgsl"),
    include_str!("wgsl/cutout.wgsl"),
    include_str!("wgsl/skin.wgsl"),
    include_str!("wgsl/depth_prepass.wgsl"),
);

const DEPTH_PREPASS: GraphicsShader = GraphicsShader {
    label: "depth_prepass",
    source: DEPTH_PREPASS_SOURCE,
    vertex: "vertex",
    fragment: "fragment",
    bindings: GEOMETRY_BINDINGS,
    targets: 0,
    tables: None,
};

const SHADOW_CLEAR: GraphicsShader = GraphicsShader {
    label: "shadow_clear",
    source: include_str!("wgsl/shadow_clear.wgsl"),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[],
    targets: 0,
    tables: None,
};

const PICKING: GraphicsShader = GraphicsShader {
    label: "picking",
    source: concat!(
        include_str!(concat!(env!("OUT_DIR"), "/constants.wgsl")),
        include_str!("wgsl/abi.wgsl"),
        include_str!("wgsl/geometry.bindings.wgsl"),
        include_str!("wgsl/cutout.wgsl"),
        include_str!("wgsl/skin.wgsl"),
        include_str!("wgsl/picking.wgsl"),
    ),
    vertex: "vertex",
    fragment: "fragment",
    bindings: GEOMETRY_BINDINGS,
    targets: 1,
    tables: None,
};

const DEBUG_LINES: GraphicsShader = GraphicsShader {
    label: "debug_lines",
    source: concat!(
        include_str!(concat!(env!("OUT_DIR"), "/constants.wgsl")),
        include_str!("wgsl/abi.wgsl"),
        include_str!("wgsl/debug_lines.wgsl"),
    ),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::storage(0, LINE_VIEW),
        BindingSpec::storage(0, LINE_SEGMENTS),
    ],
    targets: 1,
    tables: None,
};

pub(crate) fn declarations() -> [&'static GraphicsShader; 7] {
    [
        &INSTANCING,
        &CAPTURING,
        &SHADOWING,
        &DEPTH_PREPASS,
        &SHADOW_CLEAR,
        &PICKING,
        &DEBUG_LINES,
    ]
}

pub(crate) fn instancing(tables: TableCapacity) -> &'static GraphicsShader {
    INSTANCING.specialized(tables)
}
pub(crate) fn capturing(tables: TableCapacity) -> &'static GraphicsShader {
    CAPTURING.specialized(tables)
}
pub(crate) fn shadowing(tables: TableCapacity) -> &'static GraphicsShader {
    SHADOWING.specialized(tables)
}
pub(crate) fn shadow_clear() -> &'static GraphicsShader {
    &SHADOW_CLEAR
}
pub(crate) fn depth_prepass(tables: TableCapacity) -> &'static GraphicsShader {
    DEPTH_PREPASS.specialized(tables)
}
pub(crate) fn picking(tables: TableCapacity) -> &'static GraphicsShader {
    PICKING.specialized(tables)
}
pub(crate) fn debug_lines() -> &'static GraphicsShader {
    &DEBUG_LINES
}

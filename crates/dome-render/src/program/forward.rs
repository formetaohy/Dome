use super::*;

const INSTANCING_SOURCE: &str = shader!(instancing);

const DRAW_BINDINGS: &[BindingSpec] = &[
    BindingSpec::storage(0, DRAW_LIGHT),
    BindingSpec::storage(0, DRAW_CASCADES),
    BindingSpec::storage(0, DRAW_MATERIALS),
    BindingSpec::storage(0, DRAW_PALETTE),
    BindingSpec::writable_storage(0, DRAW_HEADS),
    BindingSpec::writable_storage(0, DRAW_NODES),
    BindingSpec::storage(0, DRAW_SETTINGS),
    BindingSpec::storage(0, DRAW_PROBE_GRID),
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
    BindingSpec::storage(0, DRAW_LIGHT_IDS),
    BindingSpec::unfilterable_texture(0, DRAW_MOMENTS),
    BindingSpec::storage(0, DRAW_SHADOW_PAGES),
    BindingSpec::storage(0, DRAW_PROBE_SLOTS),
    BindingSpec::sampled_texture(0, DRAW_PROBE_ATLAS),
    BindingSpec::sampled_texture(0, DRAW_AO),
    BindingSpec::sampled_texture(0, DRAW_PROBE_WIDE),
    BindingSpec::sampled_texture(0, DRAW_TRANSMISSION),
    BindingSpec::filtering_sampler(0, DRAW_TRANSMISSION_SAMPLER),
    BindingSpec::unfilterable_texture(0, DRAW_DEPTH),
    BindingSpec::texture_table(1, TABLE_TEXTURES),
    BindingSpec::sampler_table(1, TABLE_SAMPLERS),
    BindingSpec::storage(2, VIEW_VIEW),
    BindingSpec::storage(2, VIEW_VISIBLE),
    BindingSpec::storage(3, BATCH_VERTICES),
    BindingSpec::storage(3, BATCH_SKINS),
    BindingSpec::storage(3, BATCH_MORPHS),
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
    BindingSpec::storage(3, BATCH_MORPHS),
];

const SHADOWING: GraphicsShader = GraphicsShader {
    label: "shadowing",
    source: shader!(shadowing),
    vertex: "vertex",
    fragment: "fragment",
    bindings: GEOMETRY_BINDINGS,
    targets: 0,
    tables: None,
};

const DEPTH_PREPASS_SOURCE: &str = shader!(depth_prepass);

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
    source: shader!(shadow_clear),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[],
    targets: 0,
    tables: None,
};

const OCTA_BAKE: GraphicsShader = GraphicsShader {
    label: "octa_bake",
    source: shader!(octa_bake),
    vertex: "vertex",
    fragment: "fragment",
    bindings: &[
        BindingSpec::sampled_texture(0, OCTA_PANORAMA),
        BindingSpec::filtering_sampler(0, OCTA_SAMPLER),
    ],
    targets: 1,
    tables: None,
};

const PICKING: GraphicsShader = GraphicsShader {
    label: "picking",
    source: shader!(picking),
    vertex: "vertex",
    fragment: "fragment",
    bindings: GEOMETRY_BINDINGS,
    targets: 4,
    tables: None,
};

const DEBUG_LINES: GraphicsShader = GraphicsShader {
    label: "debug_lines",
    source: shader!(debug_lines),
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
pub(crate) fn octa_baking() -> &'static GraphicsShader {
    &OCTA_BAKE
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

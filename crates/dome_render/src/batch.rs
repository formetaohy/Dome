use crate::mesh::MeshLibrary;
use crate::program;
use crate::shading::Shading;
use dome_gpu::{
    BindGroup, Binding, BufferBinding, GraphicsPipeline, Sampler, SamplerTable, Texture,
    TextureTable,
};

pub(crate) struct GeometryScene<'a> {
    pub(crate) palette: BufferBinding<'a>,
    pub(crate) materials: BufferBinding<'a>,
    pub(crate) instances: BufferBinding<'a>,
}

pub(crate) struct DrawScene<'a> {
    pub(crate) light: BufferBinding<'a>,
    pub(crate) cascades: BufferBinding<'a>,
    pub(crate) materials: BufferBinding<'a>,
    pub(crate) palette: BufferBinding<'a>,
    pub(crate) heads: BufferBinding<'a>,
    pub(crate) nodes: BufferBinding<'a>,
    pub(crate) settings: BufferBinding<'a>,
    pub(crate) probes: BufferBinding<'a>,
    pub(crate) lighting: BufferBinding<'a>,
    pub(crate) point_light: BufferBinding<'a>,
    pub(crate) instances: BufferBinding<'a>,
    pub(crate) motion: BufferBinding<'a>,
    pub(crate) control: BufferBinding<'a>,
}

pub(crate) fn geometry_scene(pipeline: &GraphicsPipeline, scene: &GeometryScene<'_>) -> BindGroup {
    pipeline.bind_group(
        0,
        &[
            Binding::buffer(program::SCENE_PALETTE, scene.palette),
            Binding::buffer(program::SCENE_MATERIALS, scene.materials),
            Binding::buffer(program::SCENE_INSTANCES, scene.instances),
        ],
    )
}

pub(crate) fn draw_scene(
    pipeline: &GraphicsPipeline,
    scene: &DrawScene<'_>,
    shading: &Shading,
    shadow: (&Texture, &Sampler),
    point_shadow: (&Texture, &Sampler),
    probe_tables: (&TextureTable, &SamplerTable),
) -> BindGroup {
    pipeline.bind_group(
        0,
        &[
            Binding::buffer(program::DRAW_LIGHT, scene.light),
            Binding::buffer(program::DRAW_CASCADES, scene.cascades),
            Binding::buffer(program::DRAW_MATERIALS, scene.materials),
            Binding::buffer(program::DRAW_PALETTE, scene.palette),
            Binding::buffer(program::DRAW_HEADS, scene.heads),
            Binding::buffer(program::DRAW_NODES, scene.nodes),
            Binding::buffer(program::DRAW_SETTINGS, scene.settings),
            Binding::buffer(program::DRAW_PROBES, scene.probes),
            Binding::buffer(program::DRAW_LIGHTS, scene.lighting),
            Binding::buffer(program::DRAW_POINT_LIGHTS, scene.point_light),
            Binding::buffer(program::DRAW_INSTANCES, scene.instances),
            Binding::buffer(program::DRAW_MOTION, scene.motion),
            Binding::buffer(program::DRAW_CONTROL, scene.control),
            Binding::texture(program::SHADOW_SHADOW, shadow.0),
            Binding::sampler(program::SHADOW_SAMPLER, shadow.1),
            Binding::texture(program::SHADE_RADIANCE, shading.radiance()),
            Binding::sampler(program::SHADE_RADIANCE_SAMPLER, shading.sampler()),
            Binding::texture(program::SHADE_BRDF, shading.brdf()),
            Binding::sampler(program::SHADE_BRDF_SAMPLER, shading.brdf_sampler()),
            Binding::texture(program::POINT_SHADOW_TEXTURE, point_shadow.0),
            Binding::sampler(program::POINT_SHADOW_SAMPLER, point_shadow.1),
            Binding::texture_table(program::PROBE_TEXTURES, probe_tables.0),
            Binding::sampler_table(program::PROBE_SAMPLERS, probe_tables.1),
        ],
    )
}

pub(crate) fn view_group(
    pipeline: &GraphicsPipeline,
    view: BufferBinding<'_>,
    visible: BufferBinding<'_>,
) -> BindGroup {
    pipeline.bind_group(
        2,
        &[
            Binding::buffer(program::VIEW_VIEW, view),
            Binding::buffer(program::VIEW_VISIBLE, visible),
        ],
    )
}

pub(crate) fn batch_group(
    pipeline: &GraphicsPipeline,
    meshes: &MeshLibrary,
    mesh: crate::mesh::Mesh,
) -> BindGroup {
    let geometry = meshes.geometry(mesh);
    pipeline.bind_group(
        3,
        &[
            Binding::buffer(program::BATCH_VERTICES, meshes.vertex_binding(geometry)),
            Binding::buffer(program::BATCH_SKINS, meshes.skin_binding(geometry)),
        ],
    )
}

pub(crate) fn table(
    pipeline: &GraphicsPipeline,
    textures: &TextureTable,
    samplers: &SamplerTable,
) -> BindGroup {
    pipeline.bind_group(
        1,
        &[
            Binding::texture_table(program::TABLE_TEXTURES, textures),
            Binding::sampler_table(program::TABLE_SAMPLERS, samplers),
        ],
    )
}

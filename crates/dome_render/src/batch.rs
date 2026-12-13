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

impl<'a> GeometryScene<'a> {
    pub(crate) fn entries(&self) -> [Binding<'a>; 3] {
        [
            Binding::buffer(program::SCENE_PALETTE, self.palette),
            Binding::buffer(program::SCENE_MATERIALS, self.materials),
            Binding::buffer(program::SCENE_INSTANCES, self.instances),
        ]
    }
}

pub(crate) struct DrawScene<'a> {
    pub(crate) light: BufferBinding<'a>,
    pub(crate) cascades: BufferBinding<'a>,
    pub(crate) materials: BufferBinding<'a>,
    pub(crate) palette: BufferBinding<'a>,
    pub(crate) heads: BufferBinding<'a>,
    pub(crate) nodes: BufferBinding<'a>,
    pub(crate) settings: BufferBinding<'a>,
    pub(crate) grid: BufferBinding<'a>,
    pub(crate) slots: BufferBinding<'a>,
    pub(crate) atlas: &'a Texture,
    pub(crate) wide_atlas: &'a Texture,
    pub(crate) ranges: BufferBinding<'a>,
    pub(crate) light_ids: BufferBinding<'a>,
    pub(crate) point_light: BufferBinding<'a>,
    pub(crate) instances: BufferBinding<'a>,
    pub(crate) motion: BufferBinding<'a>,
    pub(crate) control: BufferBinding<'a>,
    pub(crate) moments: &'a Texture,
    pub(crate) pages: BufferBinding<'a>,
    pub(crate) ao: &'a Texture,
    pub(crate) transmission: &'a Texture,
    pub(crate) transmission_sampler: &'a Sampler,
    pub(crate) depth_copy: &'a Texture,
}

impl<'a> DrawScene<'a> {
    pub(crate) fn entries(
        &self,
        shading: &'a Shading,
        shadow: (&'a Texture, &'a Sampler),
    ) -> [Binding<'a>; 29] {
        [
            Binding::buffer(program::DRAW_LIGHT, self.light),
            Binding::buffer(program::DRAW_CASCADES, self.cascades),
            Binding::buffer(program::DRAW_MATERIALS, self.materials),
            Binding::buffer(program::DRAW_PALETTE, self.palette),
            Binding::buffer(program::DRAW_HEADS, self.heads),
            Binding::buffer(program::DRAW_NODES, self.nodes),
            Binding::buffer(program::DRAW_SETTINGS, self.settings),
            Binding::buffer(program::DRAW_PROBE_GRID, self.grid),
            Binding::buffer(program::DRAW_LIGHTS, self.ranges),
            Binding::buffer(program::DRAW_POINT_LIGHTS, self.point_light),
            Binding::buffer(program::DRAW_INSTANCES, self.instances),
            Binding::buffer(program::DRAW_MOTION, self.motion),
            Binding::buffer(program::DRAW_CONTROL, self.control),
            Binding::texture(program::SHADOW_SHADOW, shadow.0),
            Binding::sampler(program::SHADOW_SAMPLER, shadow.1),
            Binding::texture(program::SHADE_RADIANCE, shading.radiance()),
            Binding::sampler(program::SHADE_RADIANCE_SAMPLER, shading.sampler()),
            Binding::texture(program::SHADE_BRDF, shading.brdf()),
            Binding::sampler(program::SHADE_BRDF_SAMPLER, shading.brdf_sampler()),
            Binding::buffer(program::DRAW_LIGHT_IDS, self.light_ids),
            Binding::texture(program::DRAW_MOMENTS, self.moments),
            Binding::buffer(program::DRAW_SHADOW_PAGES, self.pages),
            Binding::buffer(program::DRAW_PROBE_SLOTS, self.slots),
            Binding::texture(program::DRAW_PROBE_ATLAS, self.atlas),
            Binding::texture(program::DRAW_AO, self.ao),
            Binding::texture(program::DRAW_PROBE_WIDE, self.wide_atlas),
            Binding::texture(program::DRAW_TRANSMISSION, self.transmission),
            Binding::sampler(
                program::DRAW_TRANSMISSION_SAMPLER,
                self.transmission_sampler,
            ),
            Binding::texture(program::DRAW_DEPTH, self.depth_copy),
        ]
    }
}

pub(crate) fn view_entries<'a>(
    view: BufferBinding<'a>,
    visible: BufferBinding<'a>,
) -> [Binding<'a>; 2] {
    [
        Binding::buffer(program::VIEW_VIEW, view),
        Binding::buffer(program::VIEW_VISIBLE, visible),
    ]
}

pub(crate) fn batch_entries<'a>(meshes: &'a MeshLibrary) -> [Binding<'a>; 3] {
    [
        Binding::buffer(program::BATCH_VERTICES, meshes.vertex_binding()),
        Binding::buffer(program::BATCH_SKINS, meshes.skin_binding()),
        Binding::buffer(program::BATCH_MORPHS, meshes.morph_binding()),
    ]
}

pub(crate) fn table_entries<'a>(
    textures: &'a TextureTable,
    samplers: &'a SamplerTable,
) -> [Binding<'a>; 2] {
    [
        Binding::texture_table(program::TABLE_TEXTURES, textures),
        Binding::sampler_table(program::TABLE_SAMPLERS, samplers),
    ]
}

pub(crate) fn group(pipeline: &GraphicsPipeline, index: u32, entries: &[Binding<'_>]) -> BindGroup {
    pipeline.bind_group(index, entries)
}

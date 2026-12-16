use super::*;
use crate::shading::{Shading, ShadingIdentity};
use dome_gpu::{
    BindGroup, Binding, BufferUsages, Device, GpuBuffer, GraphicsPipeline, Queue, Texture,
    TextureFormat,
};

pub(super) struct ViewState {
    pub(super) scene_depth: Option<Texture>,
    pub(super) sky_shade: BindGroup,
    pub(super) live_bindings_group: BindGroup,
    pub(super) shading: Shading,
    pub(super) atmospheres: AtmosphereBaker,
    pub(super) ambient: Option<ShadingIdentity>,
    pub(super) hzb: Option<Hzb>,
    pub(super) history: Option<ViewRecord>,
    pub(super) temporality: Temporality,
    pub(super) post: Post,
    pub(super) transparency: Transparency,
    pub(super) views: GpuBuffer,
    pub(super) light: GpuBuffer,
    pub(super) ssao_record: GpuBuffer,
    pub(super) cascades: GpuBuffer,
    pub(super) sky_record: GpuBuffer,
    pub(super) views_up: Upload<ViewRecord>,
    pub(super) cascades_up: Upload<CascadeRecord>,
    pub(super) light_up: Upload<LightRecord>,
    pub(super) sky_up: Upload<SkyRecord>,
    pub(super) cluster_view: Option<ViewRecord>,
    pub(super) cluster_lights: Vec<PointLightRecord>,
    pub(super) groups: Groups,
}

impl ViewState {
    pub(super) fn new(
        device: &Device,
        queue: &Queue,
        format: TextureFormat,
        sky: &GraphicsPipeline,
        sky_live: &GraphicsPipeline,
    ) -> Self {
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let shading = Shading::new(device, queue);
        let atmospheres = AtmosphereBaker::new(device);
        let sky_shade = shading.sky(sky);
        let live_bindings_group = sky_live.bind_group(
            1,
            &[
                Binding::buffer(program::LIVE_SETUP, shading.live_setup_binding()),
                Binding::texture(
                    program::ATMOSPHERE_TRANSMITTANCE,
                    atmospheres.transmittance(),
                ),
                Binding::texture(program::ATMOSPHERE_SCATTERING, atmospheres.scattering()),
                Binding::sampler(program::ATMOSPHERE_SKY_SAMPLER, atmospheres.sampler()),
            ],
        );
        Self {
            scene_depth: None,
            sky_shade,
            live_bindings_group,
            shading,
            atmospheres,
            ambient: None,
            hzb: None,
            history: None,
            temporality: Temporality::new(device),
            post: Post::new(device, format),
            transparency: Transparency::new(device),
            views: GpuBuffer::new(device, "dome views", 3 * VIEW_BYTES, storage),
            light: GpuBuffer::new(device, "dome light", LIGHT_BYTES, storage),
            ssao_record: GpuBuffer::new(
                device,
                "dome ambient occlusion record",
                crate::temporality::SSAO_BYTES,
                storage,
            ),
            cascades: GpuBuffer::new(
                device,
                "dome cascades",
                u64::from(CASCADE_COUNT) * CASCADE_BYTES,
                storage,
            ),
            sky_record: GpuBuffer::new(device, "dome sky", SKY_BYTES, storage),
            views_up: Upload::default(),
            cascades_up: Upload::default(),
            light_up: Upload::default(),
            sky_up: Upload::default(),
            cluster_view: None,
            cluster_lights: Vec::new(),
            groups: Groups::new(),
        }
    }
}

impl Renderer {
    pub(super) fn make_view_state(&self) -> ViewState {
        ViewState::new(
            &self.device,
            &self.queue,
            self.format,
            &self.sky,
            &self.sky_live,
        )
    }

    pub(super) fn swap_view_state(&mut self, state: &mut ViewState) {
        std::mem::swap(&mut self.scene_depth, &mut state.scene_depth);
        std::mem::swap(&mut self.sky_shade, &mut state.sky_shade);
        std::mem::swap(
            &mut self.live_bindings_group,
            &mut state.live_bindings_group,
        );
        std::mem::swap(&mut self.shading, &mut state.shading);
        std::mem::swap(&mut self.atmospheres, &mut state.atmospheres);
        std::mem::swap(&mut self.ambient, &mut state.ambient);
        std::mem::swap(&mut self.hzb, &mut state.hzb);
        std::mem::swap(&mut self.history, &mut state.history);
        std::mem::swap(&mut self.temporality, &mut state.temporality);
        std::mem::swap(&mut self.post, &mut state.post);
        std::mem::swap(&mut self.transparency, &mut state.transparency);
        std::mem::swap(&mut self.views, &mut state.views);
        std::mem::swap(&mut self.light, &mut state.light);
        std::mem::swap(&mut self.ssao_record, &mut state.ssao_record);
        std::mem::swap(&mut self.cascades, &mut state.cascades);
        std::mem::swap(&mut self.sky_record, &mut state.sky_record);
        std::mem::swap(&mut self.views_up, &mut state.views_up);
        std::mem::swap(&mut self.cascades_up, &mut state.cascades_up);
        std::mem::swap(&mut self.light_up, &mut state.light_up);
        std::mem::swap(&mut self.sky_up, &mut state.sky_up);
        std::mem::swap(&mut self.cluster_view, &mut state.cluster_view);
        std::mem::swap(&mut self.cluster_lights, &mut state.cluster_lights);
        std::mem::swap(&mut self.groups, &mut state.groups);
    }
}

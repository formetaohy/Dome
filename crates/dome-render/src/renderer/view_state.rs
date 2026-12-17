use super::*;
use crate::shading::{Shading, ShadingIdentity};
use dome_gpu::{
    BindGroup, Binding, BufferUsages, Device, GpuBuffer, GraphicsPipeline, Queue, Texture,
};

pub(super) struct ViewState {
    pub(super) resolution: (u32, u32),
    pub(super) scene_depth: Option<Texture>,
    pub(super) sky_shade: BindGroup,
    pub(super) live_bindings_group: BindGroup,
    pub(super) shading: Shading,
    pub(super) atmospheres: AtmosphereBaker,
    pub(super) ambient: Option<ShadingIdentity>,
    pub(super) hzb: Option<Hzb>,
    pub(super) history: Option<ViewRecord>,
    pub(super) temporality: Temporality,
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
            resolution: (0, 0),
            scene_depth: None,
            sky_shade,
            live_bindings_group,
            shading,
            atmospheres,
            ambient: None,
            hzb: None,
            history: None,
            temporality: Temporality::new(device),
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

    pub(super) fn reuse(&mut self, device: &Device, queue: &Queue) -> Result<(), RenderFailure> {
        self.ambient = None;
        self.hzb = None;
        self.history = None;
        self.cluster_view = None;
        self.cluster_lights.clear();
        self.temporality.reset(device, queue)?;
        self.transparency.reset();
        self.groups = Groups::new();
        Ok(())
    }
}

impl Renderer {
    pub(super) fn make_view_state(&self) -> ViewState {
        ViewState::new(&self.device, &self.queue, &self.sky, &self.sky_live)
    }

    pub(super) fn acquire_view_state(
        &mut self,
        resolution: (u32, u32),
    ) -> Result<ViewState, RenderFailure> {
        let reused = self
            .view_pool
            .get_mut(&resolution)
            .and_then(|pool| pool.pop());
        let mut state = match reused {
            Some(mut held) => {
                held.reuse(&self.device, &self.queue)?;
                held
            }
            None => self.make_view_state(),
        };
        state.resolution = resolution;
        Ok(state)
    }

    pub(super) fn release_view_state(&mut self, state: ViewState) {
        if state.resolution == (0, 0) {
            return;
        }
        let total: usize = self.view_pool.values().map(Vec::len).sum();
        if let Some(pool) = self.view_pool.get_mut(&state.resolution) {
            if pool.len() < crate::abi::MAX_VIEWS as usize {
                pool.push(state);
            }
        } else if total < crate::abi::MAX_VIEWS as usize {
            self.view_pool.insert(state.resolution, vec![state]);
        }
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

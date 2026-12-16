use crate::abi::AtmosphereRecord;
use crate::environment::{BRDF_SIZE, Environment};
use crate::program;
use dome_gpu::{
    AddressMode, BindGroup, Binding, BufferBinding, BufferUsages, Device, FilterMode, GpuBuffer,
    GraphicsPipeline, MipFilter, Queue, ResourceId, Sampler, SamplerDesc, Texture, TextureFormat,
    TextureRange, TextureUsages,
};
use half::f16;
use std::mem::size_of;

pub(crate) type ShadingIdentity = (TextureRange, TextureRange, ResourceId);

const LIVE_BYTES: u64 = size_of::<AtmosphereRecord>() as u64;

pub(crate) struct Shading {
    fallback: Texture,
    radiance: Texture,
    panorama: Texture,
    sampler: Sampler,
    brdf: Texture,
    brdf_sampler: Sampler,
    identity: Option<ShadingIdentity>,
    live: bool,
    live_setup: GpuBuffer,
}

impl Shading {
    pub(crate) fn new(device: &Device, queue: &Queue) -> Self {
        let brdf = Texture::new(
            device,
            "dome brdf",
            BRDF_SIZE,
            BRDF_SIZE,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let codes = crate::environment::brdf(BRDF_SIZE)
            .iter()
            .flat_map(|texel| texel.iter())
            .map(|value| f16::from_f32(*value).to_bits())
            .collect::<Vec<u16>>();
        brdf.write(queue, bytemuck::cast_slice(&codes));
        let brdf_sampler = Sampler::new(
            device,
            SamplerDesc {
                min_filter: FilterMode::Linear,
                mag_filter: FilterMode::Linear,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: None,
            },
        );
        let fallback = Texture::new(
            device,
            "dome radiance",
            1,
            1,
            1,
            TextureFormat::Rgba16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let clear = [0u16, 0u16, 0u16, f16::from_f32(1.0).to_bits()];
        fallback.write(queue, bytemuck::cast_slice(&clear));
        let sampler = Sampler::new(
            device,
            SamplerDesc {
                min_filter: FilterMode::Linear,
                mag_filter: FilterMode::Linear,
                mip_filter: MipFilter::Linear,
                address_mode_u: AddressMode::Repeat,
                address_mode_v: AddressMode::ClampToEdge,
                compare: None,
            },
        );
        let live_setup = GpuBuffer::new(
            device,
            "dome live atmosphere",
            LIVE_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        Self {
            radiance: fallback.clone(),
            panorama: fallback.clone(),
            fallback,
            sampler,
            brdf,
            brdf_sampler,
            identity: None,
            live: false,
            live_setup,
        }
    }

    pub(crate) fn live(&self) -> bool {
        self.live
    }

    pub(crate) fn write_live(&self, queue: &Queue, record: &AtmosphereRecord) {
        self.live_setup.write(queue, bytemuck::bytes_of(record));
    }

    pub(crate) fn live_setup_binding(&self) -> BufferBinding<'_> {
        self.live_setup.binding(0, LIVE_BYTES)
    }

    pub(crate) fn follow(&mut self, environment: Option<&Environment>) {
        self.live = environment.is_some_and(|held| held.atmosphere.is_some());
        let (radiance, panorama, sampler) = match environment {
            Some(held) => (
                held.radiance.clone(),
                held.panorama.clone(),
                held.sampler.clone(),
            ),
            None => (
                self.fallback.clone(),
                self.fallback.clone(),
                self.sampler.clone(),
            ),
        };
        let identity = (radiance.range(), panorama.range(), sampler.identity());
        if self.identity == Some(identity) {
            return;
        }
        self.radiance = radiance;
        self.panorama = panorama;
        self.sampler = sampler;
        self.identity = Some(identity);
    }

    pub(crate) fn identity(&self) -> Option<ShadingIdentity> {
        self.identity
    }

    pub(crate) fn radiance(&self) -> &Texture {
        &self.radiance
    }

    pub(crate) fn brdf(&self) -> &Texture {
        &self.brdf
    }

    pub(crate) fn brdf_sampler(&self) -> &Sampler {
        &self.brdf_sampler
    }

    pub(crate) fn sky(&self, pipeline: &GraphicsPipeline) -> BindGroup {
        pipeline.bind_group(
            1,
            &[
                Binding::texture(program::SKY_RADIANCE, &self.panorama),
                Binding::sampler(program::SKY_SAMPLER, &self.sampler),
            ],
        )
    }

    pub(crate) fn sampler(&self) -> &Sampler {
        &self.sampler
    }
}

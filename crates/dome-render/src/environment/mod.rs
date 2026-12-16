use dome_ecs::{State, StateHasher};
mod atmosphere;
mod bake;
mod brdf;
mod panorama;
mod sample;

use dome_gpu::{ResourceId, Sampler, Texture, TextureFormat, TextureRange};
use dome_math::Vec3;

pub use atmosphere::{Atmosphere, MODEL_VERSION, PANORAMA_HEIGHT, PANORAMA_WIDTH};
pub use bake::Baked;
pub use brdf::brdf;
pub use panorama::Panorama;

pub(crate) use atmosphere::{AtmosphereBaker, AtmospherePanorama};
pub(crate) use bake::{BakeJob, Baker, IRRADIANCE_FRAME_BUDGET};

pub struct BakeRequest {
    job: Option<BakeJob>,
}

impl BakeRequest {
    pub(crate) fn new(job: BakeJob) -> Self {
        Self { job: Some(job) }
    }

    pub(crate) fn job(&mut self) -> Option<&mut BakeJob> {
        self.job.as_mut()
    }

    pub(crate) fn claim(&mut self) {
        self.job = None;
    }

    pub(crate) fn take(mut self) -> Option<BakeJob> {
        self.job.take()
    }
}

pub use crate::abi::{BRDF_SAMPLES, BRDF_SIZE, SPECULAR_LEVELS, SPECULAR_SAMPLES, SPECULAR_WIDTH};

pub type ProbeIdentity = (TextureRange, TextureRange, ResourceId, Option<TextureRange>);

#[derive(Clone)]
pub struct Environment {
    pub radiance: Texture,
    pub panorama: Texture,
    pub sampler: Sampler,
    pub levels: u32,
    pub irradiance: [Vec3; 9],
    pub intensity: f32,
    pub background: bool,
    pub local: bool,
    pub blend: f32,
    pub fog_density: f32,
    pub fog_height: f32,
    pub fog_scale: f32,
    pub fog_color: Vec3,
    pub fog_volume: f32,
    pub atmosphere: Option<Atmosphere>,
    pub(crate) reach: Option<Texture>,
}

impl Environment {
    pub fn new(
        radiance: Texture,
        panorama: Texture,
        sampler: Sampler,
        levels: u32,
        irradiance: [Vec3; 9],
    ) -> Self {
        assert!(
            levels > 0,
            "an environment of radiance prefiltered to no level lights nothing",
        );
        assert_eq!(
            radiance.format(),
            TextureFormat::Rgba16Float,
            "an environment of radiance holds half float texels",
        );
        assert_eq!(
            radiance.mip_count(),
            levels,
            "an environment of {levels} levels holds a texture of {} levels",
            radiance.mip_count(),
        );
        assert_eq!(
            panorama.format(),
            TextureFormat::Rgba16Float,
            "an environment of panorama holds half float texels",
        );
        Self {
            radiance,
            panorama,
            sampler,
            levels,
            irradiance,
            intensity: 1.0,
            background: true,
            local: false,
            blend: 1.0,
            fog_density: 0.0,
            fog_height: 0.0,
            fog_scale: 1.0,
            fog_color: Vec3::ZERO,
            fog_volume: 0.0,
            atmosphere: None,
            reach: None,
        }
    }

    pub fn air(mut self, atmosphere: Atmosphere) -> Self {
        self.atmosphere = Some(atmosphere);
        self
    }

    pub fn lit(mut self, intensity: f32, background: bool) -> Self {
        assert!(
            intensity > 0.0 && intensity.is_finite(),
            "an environment of intensity {intensity} lights nothing",
        );
        self.intensity = intensity;
        self.background = background;
        self
    }

    pub fn fog(mut self, density: f32, height: f32, scale: f32, color: Vec3, volume: f32) -> Self {
        assert!(
            density.is_finite()
                && density >= 0.0
                && height.is_finite()
                && scale.is_finite()
                && scale > 0.0
                && color.x.is_finite()
                && color.y.is_finite()
                && color.z.is_finite()
                && color.x >= 0.0
                && color.y >= 0.0
                && color.z >= 0.0
                && volume.is_finite()
                && volume >= 0.0,
            "an environment fog of density {density} at height {height} over scale {scale} in color {color:?} and volume {volume} lies outside its range",
        );
        self.fog_density = density;
        self.fog_height = height;
        self.fog_scale = scale;
        self.fog_color = color;
        self.fog_volume = volume;
        self
    }

    pub fn local(mut self, blend: f32) -> Self {
        assert!(
            blend > 0.0 && blend.is_finite(),
            "a local environment of blend {blend} fades over no distance",
        );
        self.local = true;
        self.blend = blend;
        self
    }

    pub fn identity(&self) -> ProbeIdentity {
        (
            self.radiance.range(),
            self.panorama.range(),
            self.sampler.identity(),
            self.reach.as_ref().map(Texture::range),
        )
    }
}

impl State for Environment {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(self.levels);
        self.irradiance.feed_state(state);
        state.feed_f32(self.intensity);
        state.feed_bool(self.background);
        state.feed_bool(self.local);
        state.feed_f32(self.blend);
        state.feed_f32(self.fog_density);
        state.feed_f32(self.fog_height);
        state.feed_f32(self.fog_scale);
        state.feed_vec3(self.fog_color);
        state.feed_f32(self.fog_volume);
        self.atmosphere.feed_state(state);
    }
}

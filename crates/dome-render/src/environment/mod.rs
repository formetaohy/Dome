use dome_ecs::{State, StateHasher};
mod atmosphere;
mod bake;
mod brdf;
mod panorama;
mod sample;

use dome_gpu::{ResourceId, Sampler, Texture, TextureFormat, TextureRange};
use dome_material::{AddressMode, CompareFunction, FilterMode, MipFilter, SamplerDesc};
use dome_math::Vec3;

pub use atmosphere::{
    Atmosphere, AtmospherePanorama, MODEL_VERSION, PANORAMA_HEIGHT, PANORAMA_WIDTH,
};
pub use bake::{BakeFailure, BakeStats, Baked};
pub use brdf::brdf;
pub use panorama::Panorama;

pub(crate) use atmosphere::{AtmosphereBaker, AtmosphereLuts};
pub(crate) use bake::{BakeJob, Baker, IRRADIANCE_FRAME_BUDGET};

pub struct BakeRequest {
    job: Option<BakeJob>,
}

impl BakeRequest {
    pub(crate) fn new(job: BakeJob) -> Self {
        Self { job: Some(job) }
    }

    pub fn failed(&self) -> Option<&BakeFailure> {
        self.job.as_ref().and_then(|job| job.failure.as_ref())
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextureState {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) mip_count: u32,
    pub(crate) format_code: u32,
    pub(crate) base: u32,
    pub(crate) levels: u32,
}

impl TextureState {
    pub(crate) fn of(texture: &Texture) -> Self {
        let range = texture.range();
        Self {
            width: texture.width(),
            height: texture.height(),
            mip_count: texture.mip_count(),
            format_code: texture.format_code(),
            base: range.base,
            levels: range.levels,
        }
    }
}

impl State for TextureState {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(self.width);
        state.feed_u32(self.height);
        state.feed_u32(self.mip_count);
        state.feed_u32(self.format_code);
        state.feed_u32(self.base);
        state.feed_u32(self.levels);
    }
}

pub(crate) fn sampler_state(sampler: &Sampler) -> SamplerDesc {
    let desc = sampler.desc();
    SamplerDesc {
        min_filter: match desc.min_filter {
            dome_gpu::FilterMode::Linear => FilterMode::Linear,
            dome_gpu::FilterMode::Nearest => FilterMode::Nearest,
        },
        mag_filter: match desc.mag_filter {
            dome_gpu::FilterMode::Linear => FilterMode::Linear,
            dome_gpu::FilterMode::Nearest => FilterMode::Nearest,
        },
        mip_filter: match desc.mip_filter {
            dome_gpu::MipFilter::None => MipFilter::None,
            dome_gpu::MipFilter::Nearest => MipFilter::Nearest,
            dome_gpu::MipFilter::Linear => MipFilter::Linear,
        },
        address_mode_u: match desc.address_mode_u {
            dome_gpu::AddressMode::Repeat => AddressMode::Repeat,
            dome_gpu::AddressMode::MirrorRepeat => AddressMode::MirrorRepeat,
            dome_gpu::AddressMode::ClampToEdge => AddressMode::ClampToEdge,
            other => panic!("a sampler holds the unknown u address mode {other:?}"),
        },
        address_mode_v: match desc.address_mode_v {
            dome_gpu::AddressMode::Repeat => AddressMode::Repeat,
            dome_gpu::AddressMode::MirrorRepeat => AddressMode::MirrorRepeat,
            dome_gpu::AddressMode::ClampToEdge => AddressMode::ClampToEdge,
            other => panic!("a sampler holds the unknown v address mode {other:?}"),
        },
        compare: desc.compare.map(|function| match function {
            dome_gpu::CompareFunction::Never => CompareFunction::Never,
            dome_gpu::CompareFunction::Less => CompareFunction::Less,
            dome_gpu::CompareFunction::Equal => CompareFunction::Equal,
            dome_gpu::CompareFunction::LessEqual => CompareFunction::LessEqual,
            dome_gpu::CompareFunction::Greater => CompareFunction::Greater,
            dome_gpu::CompareFunction::NotEqual => CompareFunction::NotEqual,
            dome_gpu::CompareFunction::GreaterEqual => CompareFunction::GreaterEqual,
            dome_gpu::CompareFunction::Always => CompareFunction::Always,
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct EnvironmentState {
    radiance: TextureState,
    panorama: TextureState,
    sampler: SamplerDesc,
    reach: Option<TextureState>,
    levels: u32,
    irradiance: [Vec3; 9],
    intensity: f32,
    background: bool,
    local: bool,
    blend: f32,
    fog_density: f32,
    fog_height: f32,
    fog_scale: f32,
    fog_color: Vec3,
    fog_volume: f32,
    atmosphere: Option<Atmosphere>,
}

impl State for EnvironmentState {
    fn feed_state(&self, state: &mut StateHasher) {
        self.radiance.feed_state(state);
        self.panorama.feed_state(state);
        self.sampler.feed_state(state);
        self.reach.feed_state(state);
        state.feed_u32(self.levels);
        self.irradiance.feed_state(state);
        state.feed_f32(self.intensity);
        state.feed_bool(self.background);
        state.feed_bool(self.local);
        state.feed_f32(self.blend);
        state.feed_f32(self.fog_density);
        state.feed_f32(self.fog_height);
        state.feed_f32(self.fog_scale);
        self.fog_color.feed_state(state);
        state.feed_f32(self.fog_volume);
        self.atmosphere.feed_state(state);
    }
}

impl Environment {
    fn deterministic(&self) -> EnvironmentState {
        EnvironmentState {
            radiance: TextureState::of(&self.radiance),
            panorama: TextureState::of(&self.panorama),
            sampler: sampler_state(&self.sampler),
            reach: self.reach.as_ref().map(TextureState::of),
            levels: self.levels,
            irradiance: self.irradiance,
            intensity: self.intensity,
            background: self.background,
            local: self.local,
            blend: self.blend,
            fog_density: self.fog_density,
            fog_height: self.fog_height,
            fog_scale: self.fog_scale,
            fog_color: self.fog_color,
            fog_volume: self.fog_volume,
            atmosphere: self.atmosphere,
        }
    }
}

impl State for Environment {
    fn feed_state(&self, state: &mut StateHasher) {
        self.deterministic().feed_state(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::StateHasher;
    use dome_gpu::TextureFormatExt;

    fn digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    fn texture() -> TextureState {
        TextureState {
            width: 4,
            height: 2,
            mip_count: 3,
            format_code: TextureFormat::Rgba16Float.stable_code(),
            base: 0,
            levels: 3,
        }
    }

    fn sample() -> EnvironmentState {
        EnvironmentState {
            radiance: texture(),
            panorama: texture(),
            sampler: SamplerDesc::default(),
            reach: Some(texture()),
            levels: 3,
            irradiance: [Vec3::ZERO; 9],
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
        }
    }

    #[test]
    fn every_texture_state_field_reaches_the_digest() {
        let before = digest(&texture());
        let mut held = texture();
        held.width += 1;
        assert_ne!(before, digest(&held), "width");
        let mut held = texture();
        held.height += 1;
        assert_ne!(before, digest(&held), "height");
        let mut held = texture();
        held.mip_count += 1;
        assert_ne!(before, digest(&held), "mip_count");
        let mut held = texture();
        held.format_code = TextureFormat::Rgba8Unorm.stable_code();
        assert_ne!(before, digest(&held), "format_code");
        let mut held = texture();
        held.base += 1;
        assert_ne!(before, digest(&held), "base");
        let mut held = texture();
        held.levels += 1;
        assert_ne!(before, digest(&held), "levels");
    }

    #[test]
    fn identical_texture_content_states_share_a_digest() {
        let held = TextureState {
            width: 8,
            height: 4,
            mip_count: 4,
            format_code: TextureFormat::Rgba16Float.stable_code(),
            base: 1,
            levels: 3,
        };
        assert_eq!(digest(&texture()), digest(&texture()));
        assert_eq!(digest(&held), digest(&held));
        assert_ne!(digest(&texture()), digest(&held));
    }

    #[test]
    fn every_environment_state_field_reaches_the_digest() {
        let before = digest(&sample());
        let mut held = sample();
        held.radiance.width += 1;
        assert_ne!(before, digest(&held), "radiance");
        let mut held = sample();
        held.panorama.height += 1;
        assert_ne!(before, digest(&held), "panorama");
        let mut held = sample();
        held.sampler.mip_filter = MipFilter::Nearest;
        assert_ne!(before, digest(&held), "sampler");
        let mut held = sample();
        held.reach = None;
        assert_ne!(before, digest(&held), "reach");
        let mut held = sample();
        held.levels += 1;
        assert_ne!(before, digest(&held), "levels");
        let mut held = sample();
        held.irradiance[0] = Vec3::X;
        assert_ne!(before, digest(&held), "irradiance");
        let mut held = sample();
        held.intensity = 2.0;
        assert_ne!(before, digest(&held), "intensity");
        let mut held = sample();
        held.background = false;
        assert_ne!(before, digest(&held), "background");
        let mut held = sample();
        held.local = true;
        assert_ne!(before, digest(&held), "local");
        let mut held = sample();
        held.blend = 0.5;
        assert_ne!(before, digest(&held), "blend");
        let mut held = sample();
        held.fog_density = 0.1;
        assert_ne!(before, digest(&held), "fog_density");
        let mut held = sample();
        held.fog_height = 1.0;
        assert_ne!(before, digest(&held), "fog_height");
        let mut held = sample();
        held.fog_scale = 2.0;
        assert_ne!(before, digest(&held), "fog_scale");
        let mut held = sample();
        held.fog_color = Vec3::Y;
        assert_ne!(before, digest(&held), "fog_color");
        let mut held = sample();
        held.fog_volume = 0.5;
        assert_ne!(before, digest(&held), "fog_volume");
        let mut held = sample();
        held.atmosphere = Some(Atmosphere::default());
        assert_ne!(before, digest(&held), "atmosphere");
    }
}

use crate::abi::Fvec4;
use crate::abi::{ALPHA_BLEND, ALPHA_MASK, ALPHA_OPAQUE, MaterialRecord, MaterialTextureRecord};
use crate::stats::Footprint;
use crate::watermark::Watermark;
use dome_gpu::{
    AddressMode, Device, FilterMode, MipFilter, Queue, Sampler, SamplerDesc, SamplerTable,
    TableCapacity, Texture, TextureFormat, TextureRange, TextureTable, TextureUsages,
};
use dome_math::{Vec2, Vec3, Vec4};

const UNWATCHED: u32 = u32::MAX;
const WHITE: [u8; 4] = [255, 255, 255, 255];
const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];
const ANISOTROPY_DEFAULT: [u8; 4] = [255, 128, 255, 255];

pub(crate) const DEFAULT_TEXTURES: u32 = 4;
pub(crate) const DEFAULT_SAMPLERS: u32 = 1;
pub(crate) const IMAGE_SLOTS: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
}

impl AlphaMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::Mask => "mask",
            Self::Blend => "blend",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        match name {
            "opaque" => Some(Self::Opaque),
            "mask" => Some(Self::Mask),
            "blend" => Some(Self::Blend),
            _ => None,
        }
    }

    pub(crate) const fn code(self) -> u32 {
        match self {
            Self::Opaque => ALPHA_OPAQUE,
            Self::Mask => ALPHA_MASK,
            Self::Blend => ALPHA_BLEND,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureCoordinate {
    First,
    Second,
}

impl TextureCoordinate {
    pub const fn index(self) -> u32 {
        match self {
            Self::First => crate::abi::TEXTURE_COORDINATE_FIRST,
            Self::Second => crate::abi::TEXTURE_COORDINATE_SECOND,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureTransform {
    pub offset: Vec2,
    pub rotation: f32,
    pub scale: Vec2,
}

impl TextureTransform {
    pub const IDENTITY: Self = Self {
        offset: Vec2::ZERO,
        rotation: 0.0,
        scale: Vec2::ONE,
    };

    fn record(self) -> (Fvec4, Fvec4) {
        let (sine, cosine) = self.rotation.sin_cos();
        (
            Fvec4 {
                x: self.offset.x,
                y: self.offset.y,
                z: self.scale.x,
                w: self.scale.y,
            },
            Fvec4 {
                x: cosine,
                y: sine,
                z: 0.0,
                w: 0.0,
            },
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Material {
    index: u32,
    generation: u64,
}

impl Material {
    pub(crate) fn index(self) -> u32 {
        self.index
    }
}

#[derive(Clone)]
pub struct MaterialImage {
    texture: Texture,
    sampler: Sampler,
    coordinate: TextureCoordinate,
    transform: TextureTransform,
}

impl MaterialImage {
    pub fn new(texture: Texture, sampler: Sampler) -> Self {
        assert!(
            texture.usages().contains(TextureUsages::TEXTURE_BINDING),
            "a material image holds an unsampled texture",
        );
        Self {
            texture,
            sampler,
            coordinate: TextureCoordinate::First,
            transform: TextureTransform::IDENTITY,
        }
    }

    pub fn coordinate(mut self, coordinate: TextureCoordinate) -> Self {
        self.coordinate = coordinate;
        self
    }

    pub fn transform(mut self, transform: TextureTransform) -> Self {
        assert!(
            transform.offset.x.is_finite()
                && transform.offset.y.is_finite()
                && transform.scale.x.is_finite()
                && transform.scale.y.is_finite()
                && transform.rotation.is_finite(),
            "a material image holds a texture transform of no finite number",
        );
        self.transform = transform;
        self
    }
}

pub struct MaterialDesc {
    base_color: Vec3,
    alpha: f32,
    alpha_mode: AlphaMode,
    alpha_cutoff: f32,
    double_sided: bool,
    base_color_image: Option<MaterialImage>,
    metallic: f32,
    roughness: f32,
    metallic_roughness_image: Option<MaterialImage>,
    normal_image: Option<MaterialImage>,
    normal_scale: f32,
    occlusion_image: Option<MaterialImage>,
    occlusion_strength: f32,
    emissive: Vec3,
    emissive_strength: f32,
    emissive_image: Option<MaterialImage>,
    dielectric: f32,
    specular: f32,
    specular_color: Vec3,
    specular_color_image: Option<MaterialImage>,
    specular_image: Option<MaterialImage>,
    unlit: bool,
    clearcoat: f32,
    clearcoat_roughness: f32,
    clearcoat_image: Option<MaterialImage>,
    clearcoat_roughness_image: Option<MaterialImage>,
    clearcoat_normal_image: Option<MaterialImage>,
    clearcoat_normal_scale: f32,
    sheen_color: Vec3,
    sheen_roughness: f32,
    sheen_color_image: Option<MaterialImage>,
    sheen_roughness_image: Option<MaterialImage>,
    anisotropy: f32,
    anisotropy_rotation: f32,
    anisotropy_image: Option<MaterialImage>,
    ior: f32,
    transmission: f32,
    transmission_image: Option<MaterialImage>,
    thickness: f32,
    thickness_image: Option<MaterialImage>,
    attenuation_color: Vec3,
    attenuation_distance: f32,
    iridescence: f32,
    iridescence_ior: f32,
    iridescence_thickness_minimum: f32,
    iridescence_thickness_maximum: f32,
    iridescence_image: Option<MaterialImage>,
    iridescence_thickness_image: Option<MaterialImage>,
    dispersion: f32,
}

impl MaterialDesc {
    pub fn new(base_color: Vec3) -> Self {
        assert!(
            (0.0..=1.0).contains(&base_color.x)
                && (0.0..=1.0).contains(&base_color.y)
                && (0.0..=1.0).contains(&base_color.z),
            "a material of base color {base_color:?} lies outside the unit cube",
        );
        Self {
            base_color,
            alpha: 1.0,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            base_color_image: None,
            metallic: 0.0,
            roughness: 1.0,
            metallic_roughness_image: None,
            normal_image: None,
            normal_scale: 1.0,
            occlusion_image: None,
            occlusion_strength: 1.0,
            emissive: Vec3::ZERO,
            emissive_strength: 1.0,
            emissive_image: None,
            dielectric: 0.04,
            specular: 1.0,
            specular_color: Vec3::ONE,
            specular_color_image: None,
            specular_image: None,
            unlit: false,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            clearcoat_image: None,
            clearcoat_roughness_image: None,
            clearcoat_normal_image: None,
            clearcoat_normal_scale: 1.0,
            sheen_color: Vec3::ZERO,
            sheen_roughness: 0.0,
            sheen_color_image: None,
            sheen_roughness_image: None,
            anisotropy: 0.0,
            anisotropy_rotation: 0.0,
            anisotropy_image: None,
            ior: 1.5,
            transmission: 0.0,
            transmission_image: None,
            thickness: 0.0,
            thickness_image: None,
            attenuation_color: Vec3::ONE,
            attenuation_distance: f32::INFINITY,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness_minimum: 100.0,
            iridescence_thickness_maximum: 400.0,
            iridescence_image: None,
            iridescence_thickness_image: None,
            dispersion: 0.0,
        }
    }

    pub fn dispersion(mut self, dispersion: f32) -> Self {
        assert!(
            dispersion.is_finite() && dispersion >= 0.0,
            "a material dispersion of {dispersion} is no finite non-negative number",
        );
        self.dispersion = dispersion;
        self
    }

    pub fn double_sided(mut self, double_sided: bool) -> Self {
        self.double_sided = double_sided;
        self
    }

    pub fn base_color_image(mut self, image: MaterialImage) -> Self {
        self.base_color_image = Some(image);
        self
    }

    pub fn alpha(mut self, alpha: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&alpha),
            "a material of alpha {alpha} lies outside the unit range",
        );
        self.alpha = alpha;
        self
    }

    pub fn alpha_mode(mut self, mode: AlphaMode) -> Self {
        self.alpha_mode = mode;
        self
    }

    pub fn alpha_cutoff(mut self, cutoff: f32) -> Self {
        assert!(
            cutoff.is_finite() && cutoff >= 0.0,
            "a material of alpha cutoff {cutoff} lies below zero",
        );
        self.alpha_cutoff = cutoff;
        self
    }

    pub fn metallic(mut self, metallic: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&metallic),
            "a material of metallic {metallic} lies outside the metallic range",
        );
        self.metallic = metallic;
        self
    }

    pub fn roughness(mut self, roughness: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&roughness),
            "a material of roughness {roughness} lies outside the scatter range",
        );
        self.roughness = roughness;
        self
    }

    pub fn metallic_roughness_image(mut self, image: MaterialImage) -> Self {
        self.metallic_roughness_image = Some(image);
        self
    }

    pub fn normal_image(mut self, image: MaterialImage) -> Self {
        self.normal_image = Some(image);
        self
    }

    pub fn normal_scale(mut self, scale: f32) -> Self {
        assert!(
            scale.is_finite(),
            "a material of normal scale {scale} scales no normal",
        );
        self.normal_scale = scale;
        self
    }

    pub fn occlusion_image(mut self, image: MaterialImage) -> Self {
        self.occlusion_image = Some(image);
        self
    }

    pub fn occlusion_strength(mut self, strength: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&strength),
            "a material of occlusion strength {strength} lies outside the unit range",
        );
        self.occlusion_strength = strength;
        self
    }

    pub fn emissive(mut self, emissive: Vec3) -> Self {
        assert!(
            emissive.x >= 0.0 && emissive.y >= 0.0 && emissive.z >= 0.0,
            "a material emits the light {emissive:?}",
        );
        self.emissive = emissive;
        self
    }

    pub fn emissive_strength(mut self, strength: f32) -> Self {
        assert!(
            strength.is_finite() && strength >= 0.0,
            "a material emissive strength {strength} lies below zero",
        );
        self.emissive_strength = strength;
        self
    }

    pub fn emissive_image(mut self, image: MaterialImage) -> Self {
        self.emissive_image = Some(image);
        self
    }

    pub fn unlit(mut self, unlit: bool) -> Self {
        self.unlit = unlit;
        self
    }

    pub fn clearcoat(mut self, clearcoat: f32, clearcoat_roughness: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&clearcoat) && (0.0..=1.0).contains(&clearcoat_roughness),
            "a material clearcoat of {clearcoat} and roughness {clearcoat_roughness} lies outside the unit cube",
        );
        self.clearcoat = clearcoat;
        self.clearcoat_roughness = clearcoat_roughness;
        self
    }

    pub fn specular(mut self, specular: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&specular),
            "a material specular factor {specular} lies outside the unit range",
        );
        self.specular = specular;
        self
    }

    pub fn specular_color(mut self, specular_color: Vec3) -> Self {
        assert!(
            specular_color.x >= 0.0
                && specular_color.y >= 0.0
                && specular_color.z >= 0.0
                && specular_color.x.is_finite()
                && specular_color.y.is_finite()
                && specular_color.z.is_finite(),
            "a material specular color {specular_color:?} lies outside the non-negative range",
        );
        self.specular_color = specular_color;
        self
    }

    pub fn specular_color_image(mut self, image: MaterialImage) -> Self {
        self.specular_color_image = Some(image);
        self
    }

    pub fn specular_image(mut self, image: MaterialImage) -> Self {
        self.specular_image = Some(image);
        self
    }

    pub fn clearcoat_image(mut self, image: MaterialImage) -> Self {
        self.clearcoat_image = Some(image);
        self
    }

    pub fn clearcoat_roughness_image(mut self, image: MaterialImage) -> Self {
        self.clearcoat_roughness_image = Some(image);
        self
    }

    pub fn clearcoat_normal_image(mut self, image: MaterialImage) -> Self {
        self.clearcoat_normal_image = Some(image);
        self
    }

    pub fn clearcoat_normal_scale(mut self, scale: f32) -> Self {
        assert!(
            scale.is_finite(),
            "a material clearcoat normal scale {scale} scales no normal",
        );
        self.clearcoat_normal_scale = scale;
        self
    }

    pub fn sheen(mut self, color: Vec3, roughness: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&color.x)
                && (0.0..=1.0).contains(&color.y)
                && (0.0..=1.0).contains(&color.z)
                && (0.0..=1.0).contains(&roughness),
            "a material sheen of {color:?} and roughness {roughness} lies outside the unit cube",
        );
        self.sheen_color = color;
        self.sheen_roughness = roughness;
        self
    }

    pub fn sheen_color_image(mut self, image: MaterialImage) -> Self {
        self.sheen_color_image = Some(image);
        self
    }

    pub fn sheen_roughness_image(mut self, image: MaterialImage) -> Self {
        self.sheen_roughness_image = Some(image);
        self
    }

    pub fn anisotropy(mut self, strength: f32, rotation: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&strength) && rotation.is_finite(),
            "a material anisotropy of {strength} at rotation {rotation} lies outside its range",
        );
        self.anisotropy = strength;
        self.anisotropy_rotation = rotation;
        self
    }

    pub fn anisotropy_image(mut self, image: MaterialImage) -> Self {
        self.anisotropy_image = Some(image);
        self
    }

    pub fn transmission(
        mut self,
        transmission: f32,
        ior: f32,
        thickness: f32,
        attenuation_color: Vec3,
        attenuation_distance: f32,
    ) -> Self {
        assert!(
            (0.0..=1.0).contains(&transmission)
                && ior.is_finite()
                && ior >= 1.0
                && thickness.is_finite()
                && thickness >= 0.0
                && (0.0..=1.0).contains(&attenuation_color.x)
                && (0.0..=1.0).contains(&attenuation_color.y)
                && (0.0..=1.0).contains(&attenuation_color.z)
                && attenuation_distance > 0.0,
            "a material transmission of {transmission} at index of refraction {ior} and thickness {thickness} over attenuation distance {attenuation_distance} lies outside its range",
        );
        self.transmission = transmission;
        self.ior = ior;
        self.thickness = thickness;
        self.attenuation_color = attenuation_color;
        self.attenuation_distance = attenuation_distance;
        self
    }

    pub fn transmission_image(mut self, image: MaterialImage) -> Self {
        self.transmission_image = Some(image);
        self
    }

    pub fn thickness_image(mut self, image: MaterialImage) -> Self {
        self.thickness_image = Some(image);
        self
    }

    pub fn iridescence(
        mut self,
        strength: f32,
        ior: f32,
        thickness_minimum: f32,
        thickness_maximum: f32,
    ) -> Self {
        assert!(
            (0.0..=1.0).contains(&strength)
                && ior.is_finite()
                && ior >= 1.0
                && thickness_minimum.is_finite()
                && thickness_minimum >= 0.0
                && thickness_maximum.is_finite()
                && thickness_maximum >= 0.0,
            "a material iridescence of {strength} at index of refraction {ior} over thickness {thickness_minimum}..{thickness_maximum} lies outside its range",
        );
        self.iridescence = strength;
        self.iridescence_ior = ior;
        self.iridescence_thickness_minimum = thickness_minimum;
        self.iridescence_thickness_maximum = thickness_maximum;
        self
    }

    pub fn iridescence_image(mut self, image: MaterialImage) -> Self {
        self.iridescence_image = Some(image);
        self
    }

    pub fn iridescence_thickness_image(mut self, image: MaterialImage) -> Self {
        self.iridescence_thickness_image = Some(image);
        self
    }

    pub fn dielectric(mut self, dielectric: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&dielectric),
            "a material dielectric reflectance {dielectric} lies outside the unit cube",
        );
        self.dielectric = dielectric;
        self
    }

    fn images(&self) -> [Option<&MaterialImage>; IMAGE_SLOTS as usize] {
        [
            self.base_color_image.as_ref(),
            self.metallic_roughness_image.as_ref(),
            self.normal_image.as_ref(),
            self.occlusion_image.as_ref(),
            self.emissive_image.as_ref(),
            self.specular_image.as_ref(),
            self.clearcoat_image.as_ref(),
            self.clearcoat_roughness_image.as_ref(),
            self.clearcoat_normal_image.as_ref(),
            self.sheen_color_image.as_ref(),
            self.sheen_roughness_image.as_ref(),
            self.anisotropy_image.as_ref(),
            self.transmission_image.as_ref(),
            self.thickness_image.as_ref(),
            self.iridescence_image.as_ref(),
            self.iridescence_thickness_image.as_ref(),
        ]
    }
}

#[derive(Clone)]
struct Defaults {
    white_srgb: Texture,
    white_linear: Texture,
    flat_normal: Texture,
    anisotropy: Texture,
    clamp: Sampler,
}

#[derive(Clone, Copy)]
struct Demand {
    textures: u32,
    samplers: u32,
}

struct Page {
    textures: TextureTable,
    samplers: SamplerTable,
    texture_counts: Vec<u32>,
    sampler_counts: Vec<u32>,
    defaults: Defaults,
    white_srgb_index: u32,
    white_linear_index: u32,
    flat_normal_index: u32,
    anisotropy_index: u32,
    clamp_index: u32,
}

impl Page {
    fn bytes(&self) -> u64 {
        self.textures.bytes()
            + self.samplers.bytes()
            + (self.texture_counts.capacity() + self.sampler_counts.capacity()) as u64
                * std::mem::size_of::<u32>() as u64
    }

    fn new(device: &Device, capacity: TableCapacity, defaults: &Defaults) -> Self {
        let mut textures = TextureTable::new(device, capacity.textures, &defaults.white_srgb);
        let mut samplers = SamplerTable::new(device, capacity.samplers, &defaults.clamp);
        let mut texture_counts = vec![0; capacity.textures as usize];
        let white_srgb_index = textures.add(&defaults.white_srgb);
        let white_linear_index = textures.add(&defaults.white_linear);
        let flat_normal_index = textures.add(&defaults.flat_normal);
        let anisotropy_index = textures.add(&defaults.anisotropy);
        for index in [
            white_srgb_index,
            white_linear_index,
            flat_normal_index,
            anisotropy_index,
        ] {
            texture_counts[index as usize] = 1;
        }
        let mut sampler_counts = vec![0; capacity.samplers as usize];
        let clamp_index = samplers.add(&defaults.clamp);
        sampler_counts[clamp_index as usize] = 1;
        Self {
            textures,
            samplers,
            texture_counts,
            sampler_counts,
            defaults: defaults.clone(),
            white_srgb_index,
            white_linear_index,
            flat_normal_index,
            anisotropy_index,
            clamp_index,
        }
    }

    fn demand(&self, desc: &MaterialDesc) -> Demand {
        let mut textures = Vec::new();
        let mut samplers: Vec<SamplerDesc> = Vec::new();
        for image in desc.images().into_iter().flatten() {
            let identity = image.texture.range();
            if !textures.contains(&identity) && self.textures.position(&image.texture).is_none() {
                textures.push(identity);
            }
            let sampler = image.sampler.desc();
            if !samplers.contains(&sampler) && self.samplers.position(sampler).is_none() {
                samplers.push(sampler);
            }
        }
        Demand {
            textures: textures.len() as u32,
            samplers: samplers.len() as u32,
        }
    }

    fn fits(&self, demand: Demand) -> bool {
        demand.textures <= self.textures.capacity() - self.textures.filled()
            && demand.samplers <= self.samplers.capacity() - self.samplers.filled()
    }

    fn accepts(&self, desc: &MaterialDesc) -> bool {
        self.fits(self.demand(desc))
    }

    fn record(&mut self, desc: &MaterialDesc) -> MaterialRecord {
        let (white_srgb, white_linear, flat_normal, anisotropy_default, clamp) = (
            self.white_srgb_index,
            self.white_linear_index,
            self.flat_normal_index,
            self.anisotropy_index,
            self.clamp_index,
        );
        MaterialRecord {
            base_color: Fvec4 {
                x: desc.base_color.x,
                y: desc.base_color.y,
                z: desc.base_color.z,
                w: desc.alpha,
            },
            emissive: vector(desc.emissive),
            base_color_texture: self.texture(desc.base_color_image.as_ref(), white_srgb, clamp),
            metallic_roughness_texture: self.texture(
                desc.metallic_roughness_image.as_ref(),
                white_linear,
                clamp,
            ),
            normal_texture: self.texture(desc.normal_image.as_ref(), flat_normal, clamp),
            occlusion_texture: self.texture(desc.occlusion_image.as_ref(), white_linear, clamp),
            emissive_texture: self.texture(desc.emissive_image.as_ref(), white_srgb, clamp),
            specular_texture: self.texture(desc.specular_image.as_ref(), white_linear, clamp),
            specular_color_texture: self.texture(
                desc.specular_color_image.as_ref(),
                white_srgb,
                clamp,
            ),
            clearcoat_texture: self.texture(desc.clearcoat_image.as_ref(), white_linear, clamp),
            clearcoat_roughness_texture: self.texture(
                desc.clearcoat_roughness_image.as_ref(),
                white_linear,
                clamp,
            ),
            clearcoat_normal_texture: self.texture(
                desc.clearcoat_normal_image.as_ref(),
                flat_normal,
                clamp,
            ),
            sheen_color_texture: self.texture(desc.sheen_color_image.as_ref(), white_srgb, clamp),
            sheen_roughness_texture: self.texture(
                desc.sheen_roughness_image.as_ref(),
                white_linear,
                clamp,
            ),
            anisotropy_texture: self.texture(
                desc.anisotropy_image.as_ref(),
                anisotropy_default,
                clamp,
            ),
            transmission_texture: self.texture(
                desc.transmission_image.as_ref(),
                white_linear,
                clamp,
            ),
            thickness_texture: self.texture(desc.thickness_image.as_ref(), white_linear, clamp),
            iridescence_texture: self.texture(desc.iridescence_image.as_ref(), white_linear, clamp),
            iridescence_thickness_texture: self.texture(
                desc.iridescence_thickness_image.as_ref(),
                white_linear,
                clamp,
            ),
            metallic: desc.metallic,
            roughness: desc.roughness,
            normal_scale: desc.normal_scale,
            occlusion_strength: desc.occlusion_strength,
            alpha_mode: desc.alpha_mode.code(),
            alpha_cutoff: desc.alpha_cutoff,
            double_sided: u32::from(desc.double_sided),
            dielectric: desc.dielectric,
            unlit: u32::from(desc.unlit),
            clearcoat: desc.clearcoat,
            clearcoat_roughness: desc.clearcoat_roughness,
            specular: desc.specular,
            clearcoat_normal_scale: desc.clearcoat_normal_scale,
            sheen_color: vector(desc.sheen_color),
            sheen_roughness: desc.sheen_roughness,
            anisotropy: desc.anisotropy,
            anisotropy_rotation: desc.anisotropy_rotation,
            attenuation_color: vector(desc.attenuation_color),
            emissive_strength: desc.emissive_strength,
            transmission: desc.transmission,
            ior: desc.ior,
            thickness: desc.thickness,
            attenuation_distance: desc.attenuation_distance,
            iridescence: desc.iridescence,
            iridescence_ior: desc.iridescence_ior,
            iridescence_thickness_minimum: desc.iridescence_thickness_minimum,
            iridescence_thickness_maximum: desc.iridescence_thickness_maximum,
            dispersion: desc.dispersion,
            specular_color: vector(desc.specular_color),
            pad0: 0,
            pad1: 0,
            pad2: 0,
            pad3: 0,
            pad4: 0,
            pad5: 0,
        }
    }

    fn texture(
        &mut self,
        image: Option<&MaterialImage>,
        texture: u32,
        sampler: u32,
    ) -> MaterialTextureRecord {
        let (image, sampler, coordinate, (placement, rotation)) = match image {
            Some(image) => (
                self.acquire_texture(&image.texture),
                self.acquire_sampler(&image.sampler),
                image.coordinate.index(),
                image.transform.record(),
            ),
            None => {
                self.acquire_texture_index(texture);
                self.acquire_sampler_index(sampler);
                (
                    texture,
                    sampler,
                    TextureCoordinate::First.index(),
                    TextureTransform::IDENTITY.record(),
                )
            }
        };
        MaterialTextureRecord {
            image,
            sampler,
            coordinate,
            pad0: 0,
            placement,
            rotation,
        }
    }

    fn acquire_texture(&mut self, texture: &Texture) -> u32 {
        match self.textures.position(texture) {
            Some(index) => {
                self.acquire_texture_index(index);
                index
            }
            None => {
                let index = self.textures.add(texture);
                self.texture_counts[index as usize] = 1;
                index
            }
        }
    }

    fn acquire_texture_index(&mut self, index: u32) {
        self.texture_counts[index as usize] += 1;
    }

    fn release_texture(&mut self, index: u32) {
        let count = &mut self.texture_counts[index as usize];
        assert!(*count > 0, "a material page releases an unheld texture");
        *count -= 1;
        if *count == 0 {
            self.textures.release(index, &self.defaults.white_srgb);
        }
    }

    fn acquire_sampler(&mut self, sampler: &Sampler) -> u32 {
        match self.samplers.position(sampler.desc()) {
            Some(index) => {
                self.acquire_sampler_index(index);
                index
            }
            None => {
                let index = self.samplers.add(sampler);
                self.sampler_counts[index as usize] = 1;
                index
            }
        }
    }

    fn acquire_sampler_index(&mut self, index: u32) {
        self.sampler_counts[index as usize] += 1;
    }

    fn release_sampler(&mut self, index: u32) {
        let count = &mut self.sampler_counts[index as usize];
        assert!(*count > 0, "a material page releases an unheld sampler");
        *count -= 1;
        if *count == 0 {
            self.samplers.release(index, &self.defaults.clamp);
        }
    }

    fn release(&mut self, record: &MaterialRecord) {
        for held in [
            record.base_color_texture,
            record.metallic_roughness_texture,
            record.normal_texture,
            record.occlusion_texture,
            record.emissive_texture,
            record.specular_texture,
            record.clearcoat_texture,
            record.clearcoat_roughness_texture,
            record.clearcoat_normal_texture,
            record.sheen_color_texture,
            record.sheen_roughness_texture,
            record.anisotropy_texture,
            record.transmission_texture,
            record.thickness_texture,
            record.iridescence_texture,
            record.iridescence_thickness_texture,
        ] {
            self.release_texture(held.image);
            self.release_sampler(held.sampler);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ShadowTexture {
    image: Option<TextureRange>,
    coordinate: u32,
    placement: [u32; 4],
    rotation: [u32; 4],
}

impl ShadowTexture {
    fn of(desc: &MaterialDesc) -> Self {
        let (coordinate, (placement, rotation)) = match &desc.base_color_image {
            Some(image) => (image.coordinate.index(), image.transform.record()),
            None => (
                TextureCoordinate::First.index(),
                TextureTransform::IDENTITY.record(),
            ),
        };
        Self {
            image: desc
                .base_color_image
                .as_ref()
                .map(|image| image.texture.range()),
            coordinate,
            placement: [
                placement.x.to_bits(),
                placement.y.to_bits(),
                placement.z.to_bits(),
                placement.w.to_bits(),
            ],
            rotation: [
                rotation.x.to_bits(),
                rotation.y.to_bits(),
                rotation.z.to_bits(),
                rotation.w.to_bits(),
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ShadowMaterial {
    mask: bool,
    cutoff: u32,
    alpha: u32,
    texture: ShadowTexture,
}

impl ShadowMaterial {
    fn of(desc: &MaterialDesc) -> Self {
        Self {
            mask: desc.alpha_mode == AlphaMode::Mask,
            cutoff: desc.alpha_cutoff.to_bits(),
            alpha: desc.alpha.to_bits(),
            texture: ShadowTexture::of(desc),
        }
    }

    fn differs(self, other: Self) -> bool {
        (self.mask || other.mask) && self != other
    }
}

fn shadow_texture_of(desc: &MaterialDesc) -> Option<(Texture, u64)> {
    let texture = desc.base_color_image.as_ref()?.texture.clone();
    let revision = texture.revision();
    Some((texture, revision))
}

#[derive(Clone)]
struct Held {
    page: u32,
    mode: AlphaMode,
    sided: bool,
    transmission_effective: f32,
    unlit: bool,
    metallic_authored: f32,
    roughness_authored: f32,
    roughness_effective: f32,
    emissive: Vec3,
    emissive_strength: f32,
    dispersion: f32,
    sheen_color: Vec3,
    sheen_roughness: f32,
    clearcoat: f32,
    clearcoat_roughness: f32,
    iridescence: f32,
    ior: f32,
    transmission: f32,
    specular: f32,
    specular_color: Vec3,
    attenuation_color: Vec3,
    attenuation_distance: f32,
    thickness: f32,
    iridescence_ior: f32,
    iridescence_thickness_minimum: f32,
    iridescence_thickness_maximum: f32,
    base_color: Vec3,
    alpha: f32,
    shadow: ShadowMaterial,
    shadow_texture: Option<(Texture, u64)>,
}

struct Slot {
    generation: u64,
    held: Option<Held>,
}

pub(crate) struct MaterialLibrary {
    device: Device,
    capacity: TableCapacity,
    defaults: Defaults,
    pages: Vec<Page>,
    records: Vec<MaterialRecord>,
    slots: Vec<Slot>,
    neutral: Option<MaterialRecord>,
    shadow_dirty: Vec<u32>,
    shadow_watch: Vec<u32>,
    watch_at: Vec<u32>,
    free: Vec<u32>,
    dirty: Vec<u32>,
    watermark: Watermark,
}

impl MaterialLibrary {
    pub(crate) fn new(device: &Device, queue: &Queue, capacity: TableCapacity) -> Self {
        assert!(
            capacity.textures >= DEFAULT_TEXTURES,
            "a material page of {} images opens without the {DEFAULT_TEXTURES} default images every material samples",
            capacity.textures,
        );
        assert!(
            capacity.samplers >= DEFAULT_SAMPLERS,
            "a material page of {} samplers opens without the {DEFAULT_SAMPLERS} default sampler every material samples",
            capacity.samplers,
        );
        let white_srgb = Texture::new(
            device,
            "dome material white",
            1,
            1,
            1,
            TextureFormat::Rgba8UnormSrgb,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        white_srgb.write(queue, &WHITE);
        let white_linear = Texture::new(
            device,
            "dome material linear white",
            1,
            1,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        white_linear.write(queue, &WHITE);
        let flat_normal = Texture::new(
            device,
            "dome material flat normal",
            1,
            1,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        flat_normal.write(queue, &FLAT_NORMAL);
        let anisotropy = Texture::new(
            device,
            "dome material anisotropy direction",
            1,
            1,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        anisotropy.write(queue, &ANISOTROPY_DEFAULT);
        let clamp = Sampler::new(
            device,
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                mag_filter: FilterMode::Nearest,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: None,
            },
        );
        Self {
            device: device.clone(),
            capacity,
            defaults: Defaults {
                white_srgb,
                white_linear,
                flat_normal,
                anisotropy,
                clamp,
            },
            pages: Vec::new(),
            records: Vec::new(),
            slots: Vec::new(),
            neutral: None,
            shadow_dirty: Vec::new(),
            shadow_watch: Vec::new(),
            watch_at: Vec::new(),
            free: Vec::new(),
            dirty: Vec::new(),
            watermark: Watermark::new(),
        }
    }

    fn page_for(&mut self, desc: &MaterialDesc) -> u32 {
        if let Some(page) = (0..self.pages.len()).find(|page| self.pages[*page].accepts(desc)) {
            return page as u32;
        }
        let mut page = Page::new(&self.device, self.capacity, &self.defaults);
        let demand = page.demand(desc);
        assert!(
            page.fits(demand),
            "a material of {} images and {} samplers outruns the {} images and {} samplers of an empty page",
            demand.textures,
            demand.samplers,
            self.capacity.textures,
            self.capacity.samplers,
        );
        if self.neutral.is_none() {
            let held = page.record(&MaterialDesc::new(Vec3::ONE));
            page.release(&held);
            self.neutral = Some(held);
        }
        self.pages.push(page);
        (self.pages.len() - 1) as u32
    }

    pub(crate) fn add(&mut self, desc: MaterialDesc) -> Material {
        self.validate(&desc);
        let page = self.page_for(&desc);
        let record = self.pages[page as usize].record(&desc);
        let held = held_of(page, &desc);
        let index = match self.free.pop() {
            Some(index) => {
                let at = index as usize;
                let generation = self.slots[at]
                    .generation
                    .checked_add(1)
                    .unwrap_or_else(|| panic!("material {index} exhausts its generations"));
                if held.shadow.mask {
                    self.shadow_dirty.push(index);
                }
                self.records[at] = record;
                self.slots[at] = Slot {
                    generation,
                    held: Some(held),
                };
                index
            }
            None => {
                let index = self.records.len() as u32;
                self.records.push(record);
                self.slots.push(Slot {
                    generation: 1,
                    held: Some(held),
                });
                self.watch_at.push(UNWATCHED);
                index
            }
        };
        self.watch(index);
        self.touch(index);
        Material {
            index,
            generation: self.slots[index as usize].generation,
        }
    }

    pub(crate) fn remove(&mut self, material: Material) {
        let held = self.held(material).clone();
        let at = material.index as usize;
        let record = self.records[at];
        self.pages[held.page as usize].release(&record);
        self.records[at] = self
            .neutral
            .expect("a material table that frees a slot holds its neutral record");
        self.slots[at].held = None;
        self.watch(material.index);
        self.shadow_dirty.push(material.index);
        self.free.push(material.index);
        self.touch(material.index);
    }

    pub(crate) fn set(&mut self, material: Material, desc: MaterialDesc) {
        self.validate(&desc);
        let previous = self.held(material).clone();
        let at = material.index as usize;
        let record = self.records[at];
        self.pages[previous.page as usize].release(&record);
        let page = self.page_for(&desc);
        self.records[at] = self.pages[page as usize].record(&desc);
        let held = held_of(page, &desc);
        if previous.shadow.differs(held.shadow) {
            self.shadow_dirty.push(material.index);
        }
        self.slots[at].held = Some(held);
        self.watch(material.index);
        self.touch(material.index);
    }

    fn watch(&mut self, index: u32) {
        let watched = self.slots[index as usize]
            .held
            .as_ref()
            .is_some_and(|held| held.shadow.mask && held.shadow_texture.is_some());
        let at = self.watch_at[index as usize];
        if watched && at == UNWATCHED {
            self.watch_at[index as usize] = self.shadow_watch.len() as u32;
            self.shadow_watch.push(index);
        } else if !watched && at != UNWATCHED {
            let last = *self
                .shadow_watch
                .last()
                .expect("a watched slot stands in the shadow watch");
            self.shadow_watch.pop();
            if last != index {
                self.shadow_watch[at as usize] = last;
                self.watch_at[last as usize] = at;
            }
            self.watch_at[index as usize] = UNWATCHED;
        }
    }

    pub(crate) fn take_shadow_dirty(&mut self, out: &mut Vec<u32>) -> bool {
        let Self {
            slots,
            shadow_dirty,
            shadow_watch,
            ..
        } = self;
        for &index in shadow_watch.iter() {
            let held = slots[index as usize]
                .held
                .as_mut()
                .expect("a watched slot holds its material");
            let (texture, snapshot) = held
                .shadow_texture
                .as_mut()
                .expect("a watched slot holds its shadow texture");
            let revision = texture.revision();
            if revision == *snapshot {
                continue;
            }
            *snapshot = revision;
            shadow_dirty.push(index);
        }
        out.clear();
        out.append(shadow_dirty);
        !out.is_empty()
    }

    fn assert_held(&self, material: Material) {
        assert!(
            self.slots
                .get(material.index as usize)
                .is_some_and(|slot| slot.generation == material.generation && slot.held.is_some()),
            "material {} belongs to another renderer",
            material.index
        );
    }

    fn held(&self, material: Material) -> &Held {
        self.assert_held(material);
        self.slots[material.index as usize]
            .held
            .as_ref()
            .expect("a held material slot holds its state")
    }

    fn touch(&mut self, index: u32) {
        self.dirty.push(index);
    }

    pub(crate) fn take_dirty(&mut self, out: &mut Vec<u32>) {
        out.clear();
        out.append(&mut self.dirty);
    }

    fn validate(&self, desc: &MaterialDesc) {
        assert!(
            desc.base_color_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8UnormSrgb),
            "a material samples a base color image of another format",
        );
        assert!(
            desc.emissive_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8UnormSrgb),
            "a material samples an emissive image of another format",
        );
        assert!(
            desc.metallic_roughness_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8Unorm),
            "a material samples a metallic roughness image of another format",
        );
        assert!(
            desc.normal_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8Unorm),
            "a material samples a normal image of another format",
        );
        assert!(
            desc.occlusion_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8Unorm),
            "a material samples an occlusion image of another format",
        );
        assert!(
            desc.sheen_color_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8UnormSrgb),
            "a material samples a sheen color image of another format",
        );
        assert!(
            desc.specular_color_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8UnormSrgb),
            "a material samples a specular color image of another format",
        );
        for (image, name) in [
            (
                &desc.specular_image,
                "a material samples a specular image of another format",
            ),
            (
                &desc.clearcoat_image,
                "a material samples a clearcoat image of another format",
            ),
            (
                &desc.clearcoat_roughness_image,
                "a material samples a clearcoat roughness image of another format",
            ),
            (
                &desc.clearcoat_normal_image,
                "a material samples a clearcoat normal image of another format",
            ),
            (
                &desc.sheen_roughness_image,
                "a material samples a sheen roughness image of another format",
            ),
            (
                &desc.anisotropy_image,
                "a material samples an anisotropy image of another format",
            ),
            (
                &desc.transmission_image,
                "a material samples a transmission image of another format",
            ),
            (
                &desc.thickness_image,
                "a material samples a thickness image of another format",
            ),
            (
                &desc.iridescence_image,
                "a material samples an iridescence image of another format",
            ),
            (
                &desc.iridescence_thickness_image,
                "a material samples an iridescence thickness image of another format",
            ),
        ] {
            assert!(
                image
                    .as_ref()
                    .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8Unorm),
                "{name}",
            );
        }
        assert!(
            desc.alpha.is_finite() && (0.0..=1.0).contains(&desc.alpha),
            "a material of alpha {} lies outside the unit range",
            desc.alpha,
        );
        assert!(
            desc.alpha_cutoff.is_finite() && desc.alpha_cutoff >= 0.0,
            "a material of alpha cutoff {} lies below zero",
            desc.alpha_cutoff,
        );
    }

    pub(crate) fn mode(&self, material: Material) -> AlphaMode {
        self.held(material).mode
    }

    pub(crate) fn double_sided(&self, material: Material) -> bool {
        self.held(material).sided
    }

    pub(crate) fn transmissive(&self, material: Material) -> bool {
        let held = self.held(material);
        held.transmission_effective > 0.0 && held.mode != AlphaMode::Blend
    }

    pub(crate) fn reflective(&self, material: Material) -> bool {
        let held = self.held(material);
        held.roughness_effective < crate::abi::SSR_ROUGHNESS_MAX
            && !held.unlit
            && held.mode != AlphaMode::Blend
    }

    pub(crate) fn set_metallic_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).metallic_authored;
        let metallic = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&metallic),
            "a material metallic factor {metallic} lies outside the unit range",
        );
        let record = &mut self.records[material.index as usize];
        if record.metallic != metallic {
            record.metallic = metallic;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_roughness_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).roughness_authored;
        let roughness = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&roughness),
            "a material roughness factor {roughness} lies outside the unit range",
        );
        let held = self
            .slots
            .get_mut(material.index as usize)
            .and_then(|slot| slot.held.as_mut())
            .expect("a held material slot holds its state");
        held.roughness_effective = roughness;
        let record = &mut self.records[material.index as usize];
        if record.roughness != roughness {
            record.roughness = roughness;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_emissive_override(
        &mut self,
        material: Material,
        value: Option<(Vec3, f32)>,
    ) -> bool {
        let authored = self.held(material).emissive;
        let factor = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            factor.x.is_finite()
                && factor.y.is_finite()
                && factor.z.is_finite()
                && factor.x >= 0.0
                && factor.y >= 0.0
                && factor.z >= 0.0,
            "a material emissive of {factor:?} lies outside the non-negative range",
        );
        let record = &mut self.records[material.index as usize];
        let patched = vector(factor);
        if record.emissive != patched {
            record.emissive = patched;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_emissive_strength_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).emissive_strength;
        let strength = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            strength.is_finite() && strength >= 0.0,
            "a material emissive strength {strength} lies outside the non-negative range",
        );
        let record = &mut self.records[material.index as usize];
        if record.emissive_strength != strength {
            record.emissive_strength = strength;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_dispersion_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).dispersion;
        let dispersion = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            dispersion.is_finite() && dispersion >= 0.0,
            "a material dispersion {dispersion} is no finite non-negative number",
        );
        let record = &mut self.records[material.index as usize];
        if record.dispersion != dispersion {
            record.dispersion = dispersion;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_sheen_color_override(
        &mut self,
        material: Material,
        value: Option<(Vec3, f32)>,
    ) -> bool {
        let authored = self.held(material).sheen_color;
        let factor = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&factor.x)
                && (0.0..=1.0).contains(&factor.y)
                && (0.0..=1.0).contains(&factor.z),
            "a material sheen color {factor:?} lies outside the unit cube",
        );
        let record = &mut self.records[material.index as usize];
        let patched = vector(factor);
        if record.sheen_color != patched {
            record.sheen_color = patched;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_sheen_roughness_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).sheen_roughness;
        let roughness = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&roughness),
            "a material sheen roughness {roughness} lies outside the unit range",
        );
        let record = &mut self.records[material.index as usize];
        if record.sheen_roughness != roughness {
            record.sheen_roughness = roughness;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_clearcoat_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).clearcoat;
        let clearcoat = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&clearcoat),
            "a material clearcoat {clearcoat} lies outside the unit range",
        );
        let record = &mut self.records[material.index as usize];
        if record.clearcoat != clearcoat {
            record.clearcoat = clearcoat;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_clearcoat_roughness_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).clearcoat_roughness;
        let roughness = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&roughness),
            "a material clearcoat roughness {roughness} lies outside the unit range",
        );
        let record = &mut self.records[material.index as usize];
        if record.clearcoat_roughness != roughness {
            record.clearcoat_roughness = roughness;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_iridescence_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).iridescence;
        let iridescence = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&iridescence),
            "a material iridescence {iridescence} lies outside the unit range",
        );
        let record = &mut self.records[material.index as usize];
        if record.iridescence != iridescence {
            record.iridescence = iridescence;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_ior_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).ior;
        let ior = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            ior >= 1.0 && ior.is_finite(),
            "a material index of refraction {ior} lies outside the range from 1.0",
        );
        let record = &mut self.records[material.index as usize];
        if record.ior != ior {
            record.ior = ior;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_iridescence_ior_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).iridescence_ior;
        let iridescence_ior = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            iridescence_ior >= 1.0 && iridescence_ior.is_finite(),
            "a material iridescence index of refraction {iridescence_ior} lies outside the range from 1.0",
        );
        let record = &mut self.records[material.index as usize];
        if record.iridescence_ior != iridescence_ior {
            record.iridescence_ior = iridescence_ior;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_iridescence_thickness_minimum_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).iridescence_thickness_minimum;
        let iridescence_thickness_minimum = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            iridescence_thickness_minimum >= 0.0 && iridescence_thickness_minimum.is_finite(),
            "a material iridescence thickness minimum {iridescence_thickness_minimum} lies outside the non-negative range",
        );
        let record = &mut self.records[material.index as usize];
        if record.iridescence_thickness_minimum != iridescence_thickness_minimum {
            record.iridescence_thickness_minimum = iridescence_thickness_minimum;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_iridescence_thickness_maximum_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).iridescence_thickness_maximum;
        let iridescence_thickness_maximum = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            iridescence_thickness_maximum >= 0.0 && iridescence_thickness_maximum.is_finite(),
            "a material iridescence thickness maximum {iridescence_thickness_maximum} lies outside the non-negative range",
        );
        let record = &mut self.records[material.index as usize];
        if record.iridescence_thickness_maximum != iridescence_thickness_maximum {
            record.iridescence_thickness_maximum = iridescence_thickness_maximum;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_transmission_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).transmission;
        let transmission = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&transmission),
            "a material transmission factor {transmission} lies outside the unit range",
        );
        let held = self
            .slots
            .get_mut(material.index as usize)
            .and_then(|slot| slot.held.as_mut())
            .expect("a held material slot holds its state");
        held.transmission_effective = transmission;
        let record = &mut self.records[material.index as usize];
        if record.transmission != transmission {
            record.transmission = transmission;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_specular_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).specular;
        let specular = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&specular),
            "a material specular factor {specular} lies outside the unit range",
        );
        let record = &mut self.records[material.index as usize];
        if record.specular != specular {
            record.specular = specular;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_specular_color_override(
        &mut self,
        material: Material,
        value: Option<(Vec3, f32)>,
    ) -> bool {
        let authored = self.held(material).specular_color;
        let factor = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            factor.x >= 0.0
                && factor.y >= 0.0
                && factor.z >= 0.0
                && factor.x.is_finite()
                && factor.y.is_finite()
                && factor.z.is_finite(),
            "a material specular color {factor:?} lies outside the non-negative range",
        );
        let record = &mut self.records[material.index as usize];
        let patched = vector(factor);
        if record.specular_color != patched {
            record.specular_color = patched;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_attenuation_color_override(
        &mut self,
        material: Material,
        value: Option<(Vec3, f32)>,
    ) -> bool {
        let authored = self.held(material).attenuation_color;
        let factor = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            (0.0..=1.0).contains(&factor.x)
                && (0.0..=1.0).contains(&factor.y)
                && (0.0..=1.0).contains(&factor.z),
            "a material attenuation color {factor:?} lies outside the unit cube",
        );
        let record = &mut self.records[material.index as usize];
        let patched = vector(factor);
        if record.attenuation_color != patched {
            record.attenuation_color = patched;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_attenuation_distance_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).attenuation_distance;
        let distance = value.map_or(authored, |(held, weight)| {
            if weight >= 1.0 || !authored.is_finite() {
                held
            } else {
                authored + (held - authored) * weight
            }
        });
        assert!(
            distance > 0.0,
            "a material attenuation distance {distance} lies outside the positive range",
        );
        let record = &mut self.records[material.index as usize];
        if record.attenuation_distance != distance {
            record.attenuation_distance = distance;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_thickness_override(
        &mut self,
        material: Material,
        value: Option<(f32, f32)>,
    ) -> bool {
        let authored = self.held(material).thickness;
        let thickness = value.map_or(authored, |(held, weight)| {
            authored + (held - authored) * weight
        });
        assert!(
            thickness >= 0.0 && thickness.is_finite(),
            "a material thickness {thickness} lies outside the non-negative range",
        );
        let record = &mut self.records[material.index as usize];
        if record.thickness != thickness {
            record.thickness = thickness;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_base_color_override(
        &mut self,
        material: Material,
        value: Option<(Vec4, f32)>,
    ) -> bool {
        let held = self.held(material);
        let authored = Fvec4 {
            x: held.base_color.x,
            y: held.base_color.y,
            z: held.base_color.z,
            w: held.alpha,
        };
        let blend = |from: f32, to: f32, weight: f32| from + (to - from) * weight;
        let factor = value.map_or(authored, |(next, weight)| Fvec4 {
            x: blend(authored.x, next.x, weight),
            y: blend(authored.y, next.y, weight),
            z: blend(authored.z, next.z, weight),
            w: blend(authored.w, next.w, weight),
        });
        assert!(
            (0.0..=1.0).contains(&factor.x)
                && (0.0..=1.0).contains(&factor.y)
                && (0.0..=1.0).contains(&factor.z)
                && (0.0..=1.0).contains(&factor.w),
            "a material base color {factor:?} lies outside the unit cube",
        );
        let record = &mut self.records[material.index as usize];
        if record.base_color != factor {
            record.base_color = factor;
            self.touch(material.index);
            true
        } else {
            false
        }
    }

    pub(crate) fn page(&self, material: Material) -> u32 {
        self.held(material).page
    }

    pub(crate) fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    pub(crate) fn reclaim(&mut self) {
        if !self
            .watermark
            .due(self.footprint().resident, self.footprint().used)
        {
            return;
        }
        while self.pages.len() > 1 && self.trailing_page_empty() {
            self.pages.pop();
        }
    }

    fn trailing_page_empty(&self) -> bool {
        let last = self.pages.len() as u32 - 1;
        !self
            .slots
            .iter()
            .any(|slot| slot.held.as_ref().is_some_and(|held| held.page == last))
    }

    pub(crate) fn footprint(&self) -> Footprint {
        let rows = (self.records.capacity() * std::mem::size_of::<MaterialRecord>()) as u64;
        let slots = (self.slots.capacity() * std::mem::size_of::<Slot>()) as u64;
        let pages = self.pages.iter().map(Page::bytes).sum::<u64>();
        let used = (self.records.len() - self.free.len()) as u64
            * std::mem::size_of::<MaterialRecord>() as u64;
        Footprint::of(rows + slots + pages, used)
    }

    pub(crate) fn textures(&self, page: u32) -> &TextureTable {
        &self.pages[page as usize].textures
    }

    pub(crate) fn samplers(&self, page: u32) -> &SamplerTable {
        &self.pages[page as usize].samplers
    }

    pub(crate) fn records(&self) -> &[MaterialRecord] {
        &self.records
    }
}

fn held_of(page: u32, desc: &MaterialDesc) -> Held {
    Held {
        page,
        mode: desc.alpha_mode,
        sided: desc.double_sided,
        transmission_effective: desc.transmission,
        unlit: desc.unlit,
        metallic_authored: desc.metallic,
        roughness_authored: desc.roughness,
        roughness_effective: desc.roughness,
        emissive: desc.emissive,
        emissive_strength: desc.emissive_strength,
        dispersion: desc.dispersion,
        sheen_color: desc.sheen_color,
        sheen_roughness: desc.sheen_roughness,
        clearcoat: desc.clearcoat,
        clearcoat_roughness: desc.clearcoat_roughness,
        iridescence: desc.iridescence,
        ior: desc.ior,
        transmission: desc.transmission,
        specular: desc.specular,
        specular_color: desc.specular_color,
        attenuation_color: desc.attenuation_color,
        attenuation_distance: desc.attenuation_distance,
        thickness: desc.thickness,
        iridescence_ior: desc.iridescence_ior,
        iridescence_thickness_minimum: desc.iridescence_thickness_minimum,
        iridescence_thickness_maximum: desc.iridescence_thickness_maximum,
        base_color: desc.base_color,
        alpha: desc.alpha,
        shadow: ShadowMaterial::of(desc),
        shadow_texture: shadow_texture_of(desc),
    }
}

fn vector(value: Vec3) -> Fvec4 {
    Fvec4 {
        x: value.x,
        y: value.y,
        z: value.z,
        w: 0.0,
    }
}

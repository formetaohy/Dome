use crate::reference::ImageId;
use dome_math::Vec3;
use dome_render::{AlphaMode, TextureCoordinate, TextureTransform};

pub const TEXTURE_SLOTS: usize = 17;
pub const TEXTURE_SLOT_NAMES: [&str; TEXTURE_SLOTS] = [
    "base_color",
    "metallic_roughness",
    "normal",
    "occlusion",
    "emissive",
    "specular",
    "clearcoat",
    "clearcoat_roughness",
    "clearcoat_normal",
    "sheen_color",
    "sheen_roughness",
    "anisotropy",
    "transmission",
    "thickness",
    "iridescence",
    "iridescence_thickness",
    "specular_color",
];

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialTexture {
    pub image: ImageId,
    pub coordinate: TextureCoordinate,
    pub transform: TextureTransform,
}

impl MaterialTexture {
    pub fn new(image: ImageId) -> Self {
        Self {
            image,
            coordinate: TextureCoordinate::First,
            transform: TextureTransform::IDENTITY,
        }
    }

    pub fn coordinate(mut self, coordinate: TextureCoordinate) -> Self {
        self.coordinate = coordinate;
        self
    }

    pub fn transform(mut self, transform: TextureTransform) -> Self {
        self.transform = transform;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialAsset {
    pub base_color: Vec3,
    pub alpha: f32,
    pub alpha_mode: AlphaMode,
    pub alpha_cutoff: f32,
    pub double_sided: bool,
    pub base_color_image: Option<MaterialTexture>,
    pub metallic: f32,
    pub roughness: f32,
    pub metallic_roughness_image: Option<MaterialTexture>,
    pub normal_image: Option<MaterialTexture>,
    pub normal_scale: f32,
    pub occlusion_image: Option<MaterialTexture>,
    pub occlusion_strength: f32,
    pub emissive: Vec3,
    pub emissive_image: Option<MaterialTexture>,
    pub emissive_strength: f32,
    pub dielectric: f32,
    pub specular: f32,
    pub specular_color: Vec3,
    pub specular_color_image: Option<MaterialTexture>,
    pub specular_image: Option<MaterialTexture>,
    pub unlit: bool,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub clearcoat_image: Option<MaterialTexture>,
    pub clearcoat_roughness_image: Option<MaterialTexture>,
    pub clearcoat_normal_image: Option<MaterialTexture>,
    pub clearcoat_normal_scale: f32,
    pub sheen_color: Vec3,
    pub sheen_roughness: f32,
    pub sheen_color_image: Option<MaterialTexture>,
    pub sheen_roughness_image: Option<MaterialTexture>,
    pub anisotropy: f32,
    pub anisotropy_rotation: f32,
    pub anisotropy_image: Option<MaterialTexture>,
    pub ior: f32,
    pub transmission: f32,
    pub transmission_image: Option<MaterialTexture>,
    pub thickness: f32,
    pub thickness_image: Option<MaterialTexture>,
    pub attenuation_color: Vec3,
    pub attenuation_distance: f32,
    pub iridescence: f32,
    pub iridescence_ior: f32,
    pub iridescence_thickness_minimum: f32,
    pub iridescence_thickness_maximum: f32,
    pub iridescence_image: Option<MaterialTexture>,
    pub iridescence_thickness_image: Option<MaterialTexture>,
    pub dispersion: f32,
}

impl MaterialAsset {
    pub fn grey() -> Self {
        Self {
            base_color: Vec3::new(0.72, 0.72, 0.75),
            alpha: 1.0,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            base_color_image: None,
            metallic: 0.0,
            roughness: 0.6,
            metallic_roughness_image: None,
            normal_image: None,
            normal_scale: 1.0,
            occlusion_image: None,
            occlusion_strength: 1.0,
            emissive: Vec3::ZERO,
            emissive_image: None,
            emissive_strength: 1.0,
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

    pub fn references_image(&self, id: &str) -> bool {
        self.textures()
            .into_iter()
            .flatten()
            .any(|held| held.image.as_str() == id)
    }

    pub fn textures(&self) -> [&Option<MaterialTexture>; TEXTURE_SLOTS] {
        [
            &self.base_color_image,
            &self.metallic_roughness_image,
            &self.normal_image,
            &self.occlusion_image,
            &self.emissive_image,
            &self.specular_image,
            &self.clearcoat_image,
            &self.clearcoat_roughness_image,
            &self.clearcoat_normal_image,
            &self.sheen_color_image,
            &self.sheen_roughness_image,
            &self.anisotropy_image,
            &self.transmission_image,
            &self.thickness_image,
            &self.iridescence_image,
            &self.iridescence_thickness_image,
            &self.specular_color_image,
        ]
    }

    pub fn texture_of(&self, slot: &str) -> Option<&MaterialTexture> {
        match slot {
            "base_color" => self.base_color_image.as_ref(),
            "metallic_roughness" => self.metallic_roughness_image.as_ref(),
            "normal" => self.normal_image.as_ref(),
            "occlusion" => self.occlusion_image.as_ref(),
            "emissive" => self.emissive_image.as_ref(),
            "specular" => self.specular_image.as_ref(),
            "specular_color" => self.specular_color_image.as_ref(),
            "clearcoat" => self.clearcoat_image.as_ref(),
            "clearcoat_roughness" => self.clearcoat_roughness_image.as_ref(),
            "clearcoat_normal" => self.clearcoat_normal_image.as_ref(),
            "sheen_color" => self.sheen_color_image.as_ref(),
            "sheen_roughness" => self.sheen_roughness_image.as_ref(),
            "anisotropy" => self.anisotropy_image.as_ref(),
            "transmission" => self.transmission_image.as_ref(),
            "thickness" => self.thickness_image.as_ref(),
            "iridescence" => self.iridescence_image.as_ref(),
            "iridescence_thickness" => self.iridescence_thickness_image.as_ref(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialEntry {
    pub id: String,
    pub asset: MaterialAsset,
}

impl MaterialEntry {
    pub fn new(id: impl Into<String>, asset: MaterialAsset) -> Self {
        Self {
            id: id.into(),
            asset,
        }
    }
}

impl crate::table::Identified for MaterialEntry {
    fn id(&self) -> &str {
        &self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_slots_follow_the_declared_names() {
        let slot = |at: usize| Some(MaterialTexture::new(ImageId::new(format!("slot{at}"))));
        let asset = MaterialAsset {
            base_color_image: slot(0),
            metallic_roughness_image: slot(1),
            normal_image: slot(2),
            occlusion_image: slot(3),
            emissive_image: slot(4),
            specular_image: slot(5),
            clearcoat_image: slot(6),
            clearcoat_roughness_image: slot(7),
            clearcoat_normal_image: slot(8),
            sheen_color_image: slot(9),
            sheen_roughness_image: slot(10),
            anisotropy_image: slot(11),
            transmission_image: slot(12),
            thickness_image: slot(13),
            iridescence_image: slot(14),
            iridescence_thickness_image: slot(15),
            specular_color_image: slot(16),
            ..MaterialAsset::grey()
        };
        for (at, name) in TEXTURE_SLOT_NAMES.iter().enumerate() {
            let expected = format!("slot{at}");
            let listed = asset.textures()[at]
                .as_ref()
                .expect("every slot holds its texture");
            assert_eq!(listed.image.as_str(), expected, "slot {at} {name}");
            let named = asset
                .texture_of(name)
                .unwrap_or_else(|| panic!("the material holds no {name} texture"));
            assert_eq!(named.image.as_str(), expected, "named slot {name}");
        }
    }
}

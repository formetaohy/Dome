use crate::reference::ImageId;
use dome_math::Vec3;
use dome_render::{AlphaMode, TextureCoordinate, TextureTransform};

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
    pub unlit: bool,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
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
            unlit: false,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
        }
    }

    pub fn references_image(&self, id: &str) -> bool {
        self.textures()
            .into_iter()
            .flatten()
            .any(|held| held.image.as_str() == id)
    }

    pub fn textures(&self) -> [&Option<MaterialTexture>; 5] {
        [
            &self.base_color_image,
            &self.metallic_roughness_image,
            &self.normal_image,
            &self.occlusion_image,
            &self.emissive_image,
        ]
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

use crate::reference::ImageId;
use dome_material::TextureSlot;
use dome_math::Vec3;
use dome_render::{AlphaMode, TextureCoordinate, TextureTransform};

pub const TEXTURE_SLOTS: usize = TextureSlot::COUNT;
pub const TEXTURE_SLOT_NAMES: [&str; TEXTURE_SLOTS] = TextureSlot::NAMES;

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
    pub textures: [Option<MaterialTexture>; TextureSlot::COUNT],
    pub metallic: f32,
    pub roughness: f32,
    pub normal_scale: f32,
    pub occlusion_strength: f32,
    pub emissive: Vec3,
    pub emissive_strength: f32,
    pub dielectric: f32,
    pub specular: f32,
    pub specular_color: Vec3,
    pub unlit: bool,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub clearcoat_normal_scale: f32,
    pub sheen_color: Vec3,
    pub sheen_roughness: f32,
    pub anisotropy: f32,
    pub anisotropy_rotation: f32,
    pub ior: f32,
    pub transmission: f32,
    pub thickness: f32,
    pub attenuation_color: Vec3,
    pub attenuation_distance: f32,
    pub iridescence: f32,
    pub iridescence_ior: f32,
    pub iridescence_thickness_minimum: f32,
    pub iridescence_thickness_maximum: f32,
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
            textures: std::array::from_fn(|_| None),
            metallic: 0.0,
            roughness: 0.6,
            normal_scale: 1.0,
            occlusion_strength: 1.0,
            emissive: Vec3::ZERO,
            emissive_strength: 1.0,
            dielectric: 0.04,
            specular: 1.0,
            specular_color: Vec3::ONE,
            unlit: false,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            clearcoat_normal_scale: 1.0,
            sheen_color: Vec3::ZERO,
            sheen_roughness: 0.0,
            anisotropy: 0.0,
            anisotropy_rotation: 0.0,
            ior: 1.5,
            transmission: 0.0,
            thickness: 0.0,
            attenuation_color: Vec3::ONE,
            attenuation_distance: f32::INFINITY,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness_minimum: 100.0,
            iridescence_thickness_maximum: 400.0,
            dispersion: 0.0,
        }
    }

    pub fn references_image(&self, id: &str) -> bool {
        self.textures()
            .into_iter()
            .flatten()
            .any(|held| held.image.as_str() == id)
    }

    pub fn textures(&self) -> [&Option<MaterialTexture>; TextureSlot::COUNT] {
        std::array::from_fn(|at| &self.textures[at])
    }

    pub fn texture(&self, slot: TextureSlot) -> Option<&MaterialTexture> {
        self.textures[slot.index()].as_ref()
    }

    pub fn texture_of(&self, slot: &str) -> Option<&MaterialTexture> {
        TextureSlot::of(slot).and_then(|held| self.texture(held))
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
        let mut asset = MaterialAsset::grey();
        for held in TextureSlot::ALL {
            asset.textures[held.index()] = slot(held.index());
        }
        for held in TextureSlot::ALL {
            let expected = format!("slot{}", held.index());
            let listed = asset.textures()[held.index()]
                .as_ref()
                .expect("every slot holds its texture");
            assert_eq!(
                listed.image.as_str(),
                expected,
                "slot {} {}",
                held.index(),
                held.name(),
            );
            let named = asset
                .texture_of(held.name())
                .unwrap_or_else(|| panic!("the material holds no {} texture", held.name()));
            assert_eq!(named.image.as_str(), expected, "named slot {}", held.name());
            assert_eq!(
                asset.texture(held).expect("the named slot").image.as_str(),
                expected,
            );
        }
        assert_eq!(TEXTURE_SLOT_NAMES, TextureSlot::NAMES);
    }
}

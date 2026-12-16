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

impl Default for MaterialAsset {
    fn default() -> Self {
        use dome_material::default as shared;
        Self {
            base_color: shared::BASE_COLOR,
            alpha: shared::ALPHA,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: shared::ALPHA_CUTOFF,
            double_sided: shared::DOUBLE_SIDED,
            textures: std::array::from_fn(|_| None),
            metallic: shared::METALLIC,
            roughness: shared::ROUGHNESS,
            normal_scale: shared::NORMAL_SCALE,
            occlusion_strength: shared::OCCLUSION_STRENGTH,
            emissive: shared::EMISSIVE,
            emissive_strength: shared::EMISSIVE_STRENGTH,
            dielectric: shared::DIELECTRIC,
            specular: shared::SPECULAR,
            specular_color: shared::SPECULAR_COLOR,
            unlit: shared::UNLIT,
            clearcoat: shared::CLEARCOAT,
            clearcoat_roughness: shared::CLEARCOAT_ROUGHNESS,
            clearcoat_normal_scale: shared::CLEARCOAT_NORMAL_SCALE,
            sheen_color: shared::SHEEN_COLOR,
            sheen_roughness: shared::SHEEN_ROUGHNESS,
            anisotropy: shared::ANISOTROPY,
            anisotropy_rotation: shared::ANISOTROPY_ROTATION,
            ior: shared::IOR,
            transmission: shared::TRANSMISSION,
            thickness: shared::THICKNESS,
            attenuation_color: shared::ATTENUATION_COLOR,
            attenuation_distance: shared::ATTENUATION_DISTANCE,
            iridescence: shared::IRIDESCENCE,
            iridescence_ior: shared::IRIDESCENCE_IOR,
            iridescence_thickness_minimum: shared::IRIDESCENCE_THICKNESS_MINIMUM,
            iridescence_thickness_maximum: shared::IRIDESCENCE_THICKNESS_MAXIMUM,
            dispersion: shared::DISPERSION,
        }
    }
}

impl MaterialAsset {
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
        let mut asset = MaterialAsset::default();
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

    #[test]
    fn default_material_follows_the_shared_table() {
        use dome_material::default as shared;
        let asset = MaterialAsset::default();
        assert_eq!(asset.base_color, shared::BASE_COLOR);
        assert_eq!(asset.alpha, shared::ALPHA);
        assert_eq!(asset.alpha_mode, AlphaMode::Opaque);
        assert_eq!(asset.alpha_cutoff, shared::ALPHA_CUTOFF);
        assert_eq!(asset.metallic, shared::METALLIC);
        assert_eq!(asset.roughness, shared::ROUGHNESS);
        assert_eq!(asset.emissive, shared::EMISSIVE);
        assert_eq!(asset.ior, shared::IOR);
        assert_eq!(asset.attenuation_distance, shared::ATTENUATION_DISTANCE);
    }
}

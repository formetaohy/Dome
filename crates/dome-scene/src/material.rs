use crate::reference::ImageId;
use dome_material::{MaterialFactors, TextureSlot};

use dome_render::{TextureCoordinate, TextureTransform};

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
    pub factors: MaterialFactors,
    pub textures: [Option<MaterialTexture>; TextureSlot::COUNT],
}

impl Default for MaterialAsset {
    fn default() -> Self {
        Self {
            factors: MaterialFactors::default(),
            textures: std::array::from_fn(|_| None),
        }
    }
}

impl std::ops::Deref for MaterialAsset {
    type Target = MaterialFactors;

    fn deref(&self) -> &MaterialFactors {
        &self.factors
    }
}

impl std::ops::DerefMut for MaterialAsset {
    fn deref_mut(&mut self) -> &mut MaterialFactors {
        &mut self.factors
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
    use dome_material::default as shared;
    use dome_render::AlphaMode;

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

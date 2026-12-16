use dome_ecs::{State, StateHasher};
use dome_image::ColorSpace;

pub mod default;
mod property;
mod sampler;
mod texture;

pub use property::{
    FACTORS, FactorDefault, FactorField, FactorKind, FactorRange, FactorSpec, FactorValue,
    MATERIAL_PROPERTIES, MATERIAL_PROPERTY_COUNT, MaterialFactors, MaterialOverride,
    MaterialProperty, MaterialPropertyKind, MaterialPropertySpec, OverrideValue,
};
pub use sampler::{AddressMode, CompareFunction, FilterMode, MipFilter, SamplerDesc};
pub use texture::{TextureCoordinate, TextureTransform};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
}

impl AlphaMode {
    pub const ALL: [Self; 3] = [Self::Opaque, Self::Mask, Self::Blend];
    pub const NAMES: &'static [&'static str] = &["opaque", "mask", "blend"];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::Mask => "mask",
            Self::Blend => "blend",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }

    pub const fn code(self) -> u32 {
        match self {
            Self::Opaque => 0,
            Self::Mask => 1,
            Self::Blend => 2,
        }
    }
}

impl State for AlphaMode {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(self.code());
    }
}

#[macro_export]
macro_rules! material_animated_properties {
    ($callback:ident) => {
        $callback! {
            (BaseColor, "baseColorFactor", vector4),
            (Emissive, "emissiveFactor", vector3),
            (EmissiveStrength, "emissiveStrength", scalar),
            (Metallic, "metallicFactor", scalar),
            (Roughness, "roughnessFactor", scalar),
            (Dispersion, "dispersion", scalar),
            (SheenColor, "sheenColorFactor", vector3),
            (SheenRoughness, "sheenRoughnessFactor", scalar),
            (Specular, "specularFactor", scalar),
            (SpecularColor, "specularColorFactor", vector3),
            (Clearcoat, "clearcoatFactor", scalar),
            (ClearcoatRoughness, "clearcoatRoughnessFactor", scalar),
            (Iridescence, "iridescenceFactor", scalar),
            (IridescenceIor, "iridescenceIor", scalar),
            (IridescenceThicknessMinimum, "iridescenceThicknessMinimum", scalar),
            (IridescenceThicknessMaximum, "iridescenceThicknessMaximum", scalar),
            (Ior, "ior", scalar),
            (Transmission, "transmissionFactor", scalar),
            (AttenuationColor, "attenuationColor", vector3),
            (AttenuationDistance, "attenuationDistance", scalar),
            (Thickness, "thicknessFactor", scalar),
        }
    };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum TextureSlot {
    BaseColor = 0,
    MetallicRoughness = 1,
    Normal = 2,
    Occlusion = 3,
    Emissive = 4,
    Specular = 5,
    Clearcoat = 6,
    ClearcoatRoughness = 7,
    ClearcoatNormal = 8,
    SheenColor = 9,
    SheenRoughness = 10,
    Anisotropy = 11,
    Transmission = 12,
    Thickness = 13,
    Iridescence = 14,
    IridescenceThickness = 15,
    SpecularColor = 16,
}

impl TextureSlot {
    pub const COUNT: usize = 17;
    pub const ALL: [Self; Self::COUNT] = [
        Self::BaseColor,
        Self::MetallicRoughness,
        Self::Normal,
        Self::Occlusion,
        Self::Emissive,
        Self::Specular,
        Self::Clearcoat,
        Self::ClearcoatRoughness,
        Self::ClearcoatNormal,
        Self::SheenColor,
        Self::SheenRoughness,
        Self::Anisotropy,
        Self::Transmission,
        Self::Thickness,
        Self::Iridescence,
        Self::IridescenceThickness,
        Self::SpecularColor,
    ];
    pub const NAMES: [&'static str; Self::COUNT] = [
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

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        Self::NAMES[self.index()]
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|slot| slot.name() == name)
    }

    pub const fn srgb(self) -> bool {
        matches!(
            self,
            Self::BaseColor | Self::Emissive | Self::SheenColor | Self::SpecularColor
        )
    }

    pub const fn color_space(self) -> ColorSpace {
        if self.srgb() {
            ColorSpace::Srgb
        } else {
            ColorSpace::Linear
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slot_keeps_its_index_and_unique_name() {
        let mut names = std::collections::HashSet::new();
        for (at, slot) in TextureSlot::ALL.into_iter().enumerate() {
            assert_eq!(slot.index(), at);
            assert_eq!(TextureSlot::of(slot.name()), Some(slot));
            assert!(
                names.insert(slot.name()),
                "the slot {} repeats",
                slot.name()
            );
        }
        assert_eq!(TextureSlot::ALL.len(), TextureSlot::COUNT);
        assert_eq!(TextureSlot::NAMES.len(), TextureSlot::COUNT);
    }

    #[test]
    fn color_slots_sample_in_srgb_and_the_rest_in_linear() {
        for slot in TextureSlot::ALL {
            let color = match slot {
                TextureSlot::BaseColor
                | TextureSlot::Emissive
                | TextureSlot::SheenColor
                | TextureSlot::SpecularColor => ColorSpace::Srgb,
                _ => ColorSpace::Linear,
            };
            assert_eq!(slot.color_space(), color, "slot {}", slot.name());
        }
    }
}

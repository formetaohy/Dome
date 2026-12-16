use dome_image::ColorSpace;

pub mod default;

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

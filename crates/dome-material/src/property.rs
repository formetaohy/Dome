use crate::AlphaMode;
use crate::default as shared;
use dome_ecs::{State, StateHasher};
use dome_math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorKind {
    Number,
    Vector3,
    Bool,
    Mode,
}

impl FactorKind {
    pub const fn components(self) -> usize {
        match self {
            Self::Number => 1,
            Self::Vector3 => 3,
            Self::Bool | Self::Mode => 0,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Vector3 => "vector",
            Self::Bool => "boolean",
            Self::Mode => "text",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorRange {
    Finite,
    Unit,
    NonNegative,
    Positive,
    PositiveInfinite,
    AtLeastOne,
}

impl FactorRange {
    pub fn contains(self, value: f32) -> bool {
        if value.is_nan() {
            return false;
        }
        match self {
            Self::Finite => value.is_finite(),
            Self::Unit => value.is_finite() && (0.0..=1.0).contains(&value),
            Self::NonNegative => value.is_finite() && value >= 0.0,
            Self::Positive => value.is_finite() && value > 0.0,
            Self::PositiveInfinite => value > 0.0,
            Self::AtLeastOne => value.is_finite() && value >= 1.0,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Finite => "finite",
            Self::Unit => "unit",
            Self::NonNegative => "non_negative",
            Self::Positive => "positive",
            Self::PositiveInfinite => "positive_infinite",
            Self::AtLeastOne => "at_least_one",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FactorDefault {
    Number(f32),
    Vector3(Vec3),
    Bool(bool),
    Mode(AlphaMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorValue {
    Number(u32),
    Vector3([u32; 3]),
    Bool(bool),
    Mode(AlphaMode),
}

impl FactorValue {
    pub fn number(value: f32) -> Self {
        Self::Number(value.to_bits())
    }

    pub fn vector3(value: Vec3) -> Self {
        Self::Vector3(value.to_array().map(f32::to_bits))
    }

    pub fn number_value(self) -> Option<f32> {
        match self {
            Self::Number(bits) => Some(f32::from_bits(bits)),
            _ => None,
        }
    }

    pub fn vector3_value(self) -> Option<Vec3> {
        match self {
            Self::Vector3(bits) => Some(Vec3::new(
                f32::from_bits(bits[0]),
                f32::from_bits(bits[1]),
                f32::from_bits(bits[2]),
            )),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FactorSpec {
    pub field: FactorField,
    pub kind: FactorKind,
    pub range: Option<FactorRange>,
    pub default: FactorDefault,
}

impl FactorSpec {
    pub fn check(&self, value: FactorValue, what: &str) -> Result<(), String> {
        match (self.kind, value) {
            (FactorKind::Number, FactorValue::Number(bits)) => {
                self.check_scalar(f32::from_bits(bits), what)
            }
            (FactorKind::Vector3, FactorValue::Vector3(bits)) => {
                for bits in bits {
                    self.check_scalar(f32::from_bits(bits), what)?;
                }
                Ok(())
            }
            (FactorKind::Bool, FactorValue::Bool(_)) => Ok(()),
            (FactorKind::Mode, FactorValue::Mode(_)) => Ok(()),
            (kind, value) => Err(format!(
                "{what} holds the {} value inside a {} field",
                value.name(),
                kind.name(),
            )),
        }
    }

    pub fn default_value(&self) -> FactorValue {
        match self.default {
            FactorDefault::Number(value) => FactorValue::Number(value.to_bits()),
            FactorDefault::Vector3(value) => {
                FactorValue::Vector3(value.to_array().map(f32::to_bits))
            }
            FactorDefault::Bool(value) => FactorValue::Bool(value),
            FactorDefault::Mode(value) => FactorValue::Mode(value),
        }
    }

    fn check_scalar(&self, value: f32, what: &str) -> Result<(), String> {
        match self.range {
            Some(range) if !range.contains(value) => {
                Err(format!("{what} holds {value} outside its range"))
            }
            _ => Ok(()),
        }
    }
}

impl FactorValue {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Number(_) => "number",
            Self::Vector3(_) => "vector",
            Self::Bool(_) => "boolean",
            Self::Mode(_) => "mode",
        }
    }
}

macro_rules! factor_range {
    (finite) => {
        Some(FactorRange::Finite)
    };
    (unit) => {
        Some(FactorRange::Unit)
    };
    (non_negative) => {
        Some(FactorRange::NonNegative)
    };
    (positive) => {
        Some(FactorRange::Positive)
    };
    (positive_infinite) => {
        Some(FactorRange::PositiveInfinite)
    };
    (at_least_one) => {
        Some(FactorRange::AtLeastOne)
    };
    (none) => {
        None
    };
}

macro_rules! factor_type {
    (number) => {
        f32
    };
    (vector3) => {
        Vec3
    };
    (boolean) => {
        bool
    };
    (mode) => {
        AlphaMode
    };
}

macro_rules! factor_default {
    (number, $default:ident) => {
        shared::$default
    };
    (vector3, $default:ident) => {
        shared::$default
    };
    (boolean, $default:ident) => {
        shared::$default
    };
    (mode, $default:ident) => {
        AlphaMode::Opaque
    };
}

macro_rules! factor_spec {
    ($variant:ident, $field:ident, $name:literal, number, $range:ident, $default:ident) => {
        FactorSpec {
            field: FactorField::$variant,
            kind: FactorKind::Number,
            range: factor_range!($range),
            default: FactorDefault::Number(shared::$default),
        }
    };
    ($variant:ident, $field:ident, $name:literal, vector3, $range:ident, $default:ident) => {
        FactorSpec {
            field: FactorField::$variant,
            kind: FactorKind::Vector3,
            range: factor_range!($range),
            default: FactorDefault::Vector3(shared::$default),
        }
    };
    ($variant:ident, $field:ident, $name:literal, boolean, $range:ident, $default:ident) => {
        FactorSpec {
            field: FactorField::$variant,
            kind: FactorKind::Bool,
            range: factor_range!($range),
            default: FactorDefault::Bool(shared::$default),
        }
    };
    ($variant:ident, $field:ident, $name:literal, mode, $range:ident, $default:ident) => {
        FactorSpec {
            field: FactorField::$variant,
            kind: FactorKind::Mode,
            range: factor_range!($range),
            default: FactorDefault::Mode(AlphaMode::Opaque),
        }
    };
}

macro_rules! material_factor_table {
    ($($variant:ident, $field:ident, $name:literal, $kind:ident, $range:ident, $default:ident;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(usize)]
        pub enum FactorField {
            $($variant),*
        }

        impl FactorField {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),*
                }
            }

            pub const fn index(self) -> usize {
                self as usize
            }

            pub const fn spec(self) -> &'static FactorSpec {
                &FACTORS[self.index()]
            }
        }

        pub const FACTORS: &[FactorSpec] = &[
            $(factor_spec!($variant, $field, $name, $kind, $range, $default)),*
        ];

        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct MaterialFactors {
            $(pub $field: factor_type!($kind)),*
        }

        impl Default for MaterialFactors {
            fn default() -> Self {
                Self {
                    $($field: factor_default!($kind, $default)),*
                }
            }
        }
    };
}

material_factor_table! {
    BaseColor, base_color, "base_color", vector3, unit, BASE_COLOR;
    Alpha, alpha, "alpha", number, unit, ALPHA;
    AlphaMode, alpha_mode, "alpha_mode", mode, none, ALPHA_MODE;
    AlphaCutoff, alpha_cutoff, "alpha_cutoff", number, unit, ALPHA_CUTOFF;
    DoubleSided, double_sided, "double_sided", boolean, none, DOUBLE_SIDED;
    Metallic, metallic, "metallic", number, unit, METALLIC;
    Roughness, roughness, "roughness", number, unit, ROUGHNESS;
    NormalScale, normal_scale, "normal_scale", number, finite, NORMAL_SCALE;
    OcclusionStrength, occlusion_strength, "occlusion_strength", number, unit, OCCLUSION_STRENGTH;
    Emissive, emissive, "emissive", vector3, unit, EMISSIVE;
    EmissiveStrength, emissive_strength, "emissive_strength", number, non_negative, EMISSIVE_STRENGTH;
    Dielectric, dielectric, "dielectric", number, unit, DIELECTRIC;
    Specular, specular, "specular", number, unit, SPECULAR;
    SpecularColor, specular_color, "specular_color", vector3, non_negative, SPECULAR_COLOR;
    Unlit, unlit, "unlit", boolean, none, UNLIT;
    Clearcoat, clearcoat, "clearcoat", number, unit, CLEARCOAT;
    ClearcoatRoughness, clearcoat_roughness, "clearcoat_roughness", number, unit, CLEARCOAT_ROUGHNESS;
    ClearcoatNormalScale, clearcoat_normal_scale, "clearcoat_normal_scale", number, finite, CLEARCOAT_NORMAL_SCALE;
    SheenColor, sheen_color, "sheen_color", vector3, unit, SHEEN_COLOR;
    SheenRoughness, sheen_roughness, "sheen_roughness", number, unit, SHEEN_ROUGHNESS;
    Anisotropy, anisotropy, "anisotropy", number, unit, ANISOTROPY;
    AnisotropyRotation, anisotropy_rotation, "anisotropy_rotation", number, finite, ANISOTROPY_ROTATION;
    Ior, ior, "ior", number, at_least_one, IOR;
    Transmission, transmission, "transmission", number, unit, TRANSMISSION;
    Thickness, thickness, "thickness", number, non_negative, THICKNESS;
    AttenuationColor, attenuation_color, "attenuation_color", vector3, unit, ATTENUATION_COLOR;
    AttenuationDistance, attenuation_distance, "attenuation_distance", number, positive_infinite, ATTENUATION_DISTANCE;
    Iridescence, iridescence, "iridescence", number, unit, IRIDESCENCE;
    IridescenceIor, iridescence_ior, "iridescence_ior", number, at_least_one, IRIDESCENCE_IOR;
    IridescenceThicknessMinimum, iridescence_thickness_minimum, "iridescence_thickness_minimum", number, non_negative, IRIDESCENCE_THICKNESS_MINIMUM;
    IridescenceThicknessMaximum, iridescence_thickness_maximum, "iridescence_thickness_maximum", number, non_negative, IRIDESCENCE_THICKNESS_MAXIMUM;
    Dispersion, dispersion, "dispersion", number, non_negative, DISPERSION;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum MaterialProperty {
    BaseColor,
    Emissive,
    EmissiveStrength,
    Metallic,
    Roughness,
    Dispersion,
    SheenColor,
    SheenRoughness,
    Specular,
    SpecularColor,
    Clearcoat,
    ClearcoatRoughness,
    Iridescence,
    IridescenceIor,
    IridescenceThicknessMinimum,
    IridescenceThicknessMaximum,
    Ior,
    Transmission,
    AttenuationColor,
    AttenuationDistance,
    Thickness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialPropertyKind {
    Scalar,
    Vector3,
    Vector4,
}

impl MaterialPropertyKind {
    pub const fn components(self) -> usize {
        match self {
            Self::Scalar => 1,
            Self::Vector3 => 3,
            Self::Vector4 => 4,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::Vector3 => "vector3",
            Self::Vector4 => "vector4",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialPropertySpec {
    pub property: MaterialProperty,
    pub gltf: &'static str,
    pub kind: MaterialPropertyKind,
    pub factor: FactorField,
}

impl MaterialPropertySpec {
    pub const fn components(self) -> usize {
        self.kind.components()
    }
}

macro_rules! property_kind {
    (scalar) => {
        MaterialPropertyKind::Scalar
    };
    (vector3) => {
        MaterialPropertyKind::Vector3
    };
    (vector4) => {
        MaterialPropertyKind::Vector4
    };
}

macro_rules! property_spec {
    ($variant:ident, $gltf:literal, $kind:ident, $factor:ident) => {
        MaterialPropertySpec {
            property: MaterialProperty::$variant,
            gltf: $gltf,
            kind: property_kind!($kind),
            factor: FactorField::$factor,
        }
    };
}

macro_rules! material_property_table {
    ($($variant:ident, $gltf:literal, $kind:ident, $factor:ident;)*) => {
        impl MaterialProperty {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];
            pub const COUNT: usize = [$(stringify!($variant)),*].len();

            pub const fn index(self) -> usize {
                self as usize
            }

            pub const fn spec(self) -> &'static MaterialPropertySpec {
                &MATERIAL_PROPERTIES[self.index()]
            }

            pub const fn components(self) -> usize {
                self.spec().components()
            }

            pub const fn gltf_name(self) -> &'static str {
                self.spec().gltf
            }

            pub const fn factor(self) -> FactorField {
                self.spec().factor
            }
        }

        pub const MATERIAL_PROPERTIES: &[MaterialPropertySpec] = &[
            $(property_spec!($variant, $gltf, $kind, $factor)),*
        ];

        pub const MATERIAL_PROPERTY_COUNT: usize = [$(stringify!($variant)),*].len();
    };
}

material_property_table! {
    BaseColor, "baseColorFactor", vector4, BaseColor;
    Emissive, "emissiveFactor", vector3, Emissive;
    EmissiveStrength, "emissiveStrength", scalar, EmissiveStrength;
    Metallic, "metallicFactor", scalar, Metallic;
    Roughness, "roughnessFactor", scalar, Roughness;
    Dispersion, "dispersion", scalar, Dispersion;
    SheenColor, "sheenColorFactor", vector3, SheenColor;
    SheenRoughness, "sheenRoughnessFactor", scalar, SheenRoughness;
    Specular, "specularFactor", scalar, Specular;
    SpecularColor, "specularColorFactor", vector3, SpecularColor;
    Clearcoat, "clearcoatFactor", scalar, Clearcoat;
    ClearcoatRoughness, "clearcoatRoughnessFactor", scalar, ClearcoatRoughness;
    Iridescence, "iridescenceFactor", scalar, Iridescence;
    IridescenceIor, "iridescenceIor", scalar, IridescenceIor;
    IridescenceThicknessMinimum, "iridescenceThicknessMinimum", scalar, IridescenceThicknessMinimum;
    IridescenceThicknessMaximum, "iridescenceThicknessMaximum", scalar, IridescenceThicknessMaximum;
    Ior, "ior", scalar, Ior;
    Transmission, "transmissionFactor", scalar, Transmission;
    AttenuationColor, "attenuationColor", vector3, AttenuationColor;
    AttenuationDistance, "attenuationDistance", scalar, AttenuationDistance;
    Thickness, "thicknessFactor", scalar, Thickness;
}

impl MaterialFactors {
    pub fn factor(&self, field: FactorField) -> FactorValue {
        match field {
            FactorField::BaseColor => FactorValue::vector3(self.base_color),
            FactorField::Alpha => FactorValue::number(self.alpha),
            FactorField::AlphaMode => FactorValue::Mode(self.alpha_mode),
            FactorField::AlphaCutoff => FactorValue::number(self.alpha_cutoff),
            FactorField::DoubleSided => FactorValue::Bool(self.double_sided),
            FactorField::Metallic => FactorValue::number(self.metallic),
            FactorField::Roughness => FactorValue::number(self.roughness),
            FactorField::NormalScale => FactorValue::number(self.normal_scale),
            FactorField::OcclusionStrength => FactorValue::number(self.occlusion_strength),
            FactorField::Emissive => FactorValue::vector3(self.emissive),
            FactorField::EmissiveStrength => FactorValue::number(self.emissive_strength),
            FactorField::Dielectric => FactorValue::number(self.dielectric),
            FactorField::Specular => FactorValue::number(self.specular),
            FactorField::SpecularColor => FactorValue::vector3(self.specular_color),
            FactorField::Unlit => FactorValue::Bool(self.unlit),
            FactorField::Clearcoat => FactorValue::number(self.clearcoat),
            FactorField::ClearcoatRoughness => FactorValue::number(self.clearcoat_roughness),
            FactorField::ClearcoatNormalScale => FactorValue::number(self.clearcoat_normal_scale),
            FactorField::SheenColor => FactorValue::vector3(self.sheen_color),
            FactorField::SheenRoughness => FactorValue::number(self.sheen_roughness),
            FactorField::Anisotropy => FactorValue::number(self.anisotropy),
            FactorField::AnisotropyRotation => FactorValue::number(self.anisotropy_rotation),
            FactorField::Ior => FactorValue::number(self.ior),
            FactorField::Transmission => FactorValue::number(self.transmission),
            FactorField::Thickness => FactorValue::number(self.thickness),
            FactorField::AttenuationColor => FactorValue::vector3(self.attenuation_color),
            FactorField::AttenuationDistance => FactorValue::number(self.attenuation_distance),
            FactorField::Iridescence => FactorValue::number(self.iridescence),
            FactorField::IridescenceIor => FactorValue::number(self.iridescence_ior),
            FactorField::IridescenceThicknessMinimum => {
                FactorValue::number(self.iridescence_thickness_minimum)
            }
            FactorField::IridescenceThicknessMaximum => {
                FactorValue::number(self.iridescence_thickness_maximum)
            }
            FactorField::Dispersion => FactorValue::number(self.dispersion),
        }
    }

    pub fn set_factor(&mut self, field: FactorField, value: FactorValue) {
        match (field, value) {
            (FactorField::BaseColor, FactorValue::Vector3(bits)) => {
                self.base_color = Vec3::new(
                    f32::from_bits(bits[0]),
                    f32::from_bits(bits[1]),
                    f32::from_bits(bits[2]),
                )
            }
            (FactorField::Alpha, FactorValue::Number(bits)) => self.alpha = f32::from_bits(bits),
            (FactorField::AlphaMode, FactorValue::Mode(mode)) => self.alpha_mode = mode,
            (FactorField::AlphaCutoff, FactorValue::Number(bits)) => {
                self.alpha_cutoff = f32::from_bits(bits)
            }
            (FactorField::DoubleSided, FactorValue::Bool(value)) => self.double_sided = value,
            (FactorField::Metallic, FactorValue::Number(bits)) => {
                self.metallic = f32::from_bits(bits)
            }
            (FactorField::Roughness, FactorValue::Number(bits)) => {
                self.roughness = f32::from_bits(bits)
            }
            (FactorField::NormalScale, FactorValue::Number(bits)) => {
                self.normal_scale = f32::from_bits(bits)
            }
            (FactorField::OcclusionStrength, FactorValue::Number(bits)) => {
                self.occlusion_strength = f32::from_bits(bits)
            }
            (FactorField::Emissive, FactorValue::Vector3(bits)) => {
                self.emissive = Vec3::new(
                    f32::from_bits(bits[0]),
                    f32::from_bits(bits[1]),
                    f32::from_bits(bits[2]),
                )
            }
            (FactorField::EmissiveStrength, FactorValue::Number(bits)) => {
                self.emissive_strength = f32::from_bits(bits)
            }
            (FactorField::Dielectric, FactorValue::Number(bits)) => {
                self.dielectric = f32::from_bits(bits)
            }
            (FactorField::Specular, FactorValue::Number(bits)) => {
                self.specular = f32::from_bits(bits)
            }
            (FactorField::SpecularColor, FactorValue::Vector3(bits)) => {
                self.specular_color = Vec3::new(
                    f32::from_bits(bits[0]),
                    f32::from_bits(bits[1]),
                    f32::from_bits(bits[2]),
                )
            }
            (FactorField::Unlit, FactorValue::Bool(value)) => self.unlit = value,
            (FactorField::Clearcoat, FactorValue::Number(bits)) => {
                self.clearcoat = f32::from_bits(bits)
            }
            (FactorField::ClearcoatRoughness, FactorValue::Number(bits)) => {
                self.clearcoat_roughness = f32::from_bits(bits)
            }
            (FactorField::ClearcoatNormalScale, FactorValue::Number(bits)) => {
                self.clearcoat_normal_scale = f32::from_bits(bits)
            }
            (FactorField::SheenColor, FactorValue::Vector3(bits)) => {
                self.sheen_color = Vec3::new(
                    f32::from_bits(bits[0]),
                    f32::from_bits(bits[1]),
                    f32::from_bits(bits[2]),
                )
            }
            (FactorField::SheenRoughness, FactorValue::Number(bits)) => {
                self.sheen_roughness = f32::from_bits(bits)
            }
            (FactorField::Anisotropy, FactorValue::Number(bits)) => {
                self.anisotropy = f32::from_bits(bits)
            }
            (FactorField::AnisotropyRotation, FactorValue::Number(bits)) => {
                self.anisotropy_rotation = f32::from_bits(bits)
            }
            (FactorField::Ior, FactorValue::Number(bits)) => self.ior = f32::from_bits(bits),
            (FactorField::Transmission, FactorValue::Number(bits)) => {
                self.transmission = f32::from_bits(bits)
            }
            (FactorField::Thickness, FactorValue::Number(bits)) => {
                self.thickness = f32::from_bits(bits)
            }
            (FactorField::AttenuationColor, FactorValue::Vector3(bits)) => {
                self.attenuation_color = Vec3::new(
                    f32::from_bits(bits[0]),
                    f32::from_bits(bits[1]),
                    f32::from_bits(bits[2]),
                )
            }
            (FactorField::AttenuationDistance, FactorValue::Number(bits)) => {
                self.attenuation_distance = f32::from_bits(bits)
            }
            (FactorField::Iridescence, FactorValue::Number(bits)) => {
                self.iridescence = f32::from_bits(bits)
            }
            (FactorField::IridescenceIor, FactorValue::Number(bits)) => {
                self.iridescence_ior = f32::from_bits(bits)
            }
            (FactorField::IridescenceThicknessMinimum, FactorValue::Number(bits)) => {
                self.iridescence_thickness_minimum = f32::from_bits(bits)
            }
            (FactorField::IridescenceThicknessMaximum, FactorValue::Number(bits)) => {
                self.iridescence_thickness_maximum = f32::from_bits(bits)
            }
            (FactorField::Dispersion, FactorValue::Number(bits)) => {
                self.dispersion = f32::from_bits(bits)
            }
            (field, _) => panic!(
                "the factor {} takes another value kind than its spec",
                field.name()
            ),
        }
    }

    pub fn value(&self, property: MaterialProperty) -> [f32; 4] {
        match property {
            MaterialProperty::BaseColor => [
                self.base_color.x,
                self.base_color.y,
                self.base_color.z,
                self.alpha,
            ],
            MaterialProperty::Emissive => self.emissive.to_array().map_field_4(),
            MaterialProperty::EmissiveStrength => scalar_value(self.emissive_strength),
            MaterialProperty::Metallic => scalar_value(self.metallic),
            MaterialProperty::Roughness => scalar_value(self.roughness),
            MaterialProperty::Dispersion => scalar_value(self.dispersion),
            MaterialProperty::SheenColor => self.sheen_color.to_array().map_field_4(),
            MaterialProperty::SheenRoughness => scalar_value(self.sheen_roughness),
            MaterialProperty::Specular => scalar_value(self.specular),
            MaterialProperty::SpecularColor => self.specular_color.to_array().map_field_4(),
            MaterialProperty::Clearcoat => scalar_value(self.clearcoat),
            MaterialProperty::ClearcoatRoughness => scalar_value(self.clearcoat_roughness),
            MaterialProperty::Iridescence => scalar_value(self.iridescence),
            MaterialProperty::IridescenceIor => scalar_value(self.iridescence_ior),
            MaterialProperty::IridescenceThicknessMinimum => {
                scalar_value(self.iridescence_thickness_minimum)
            }
            MaterialProperty::IridescenceThicknessMaximum => {
                scalar_value(self.iridescence_thickness_maximum)
            }
            MaterialProperty::Ior => scalar_value(self.ior),
            MaterialProperty::Transmission => scalar_value(self.transmission),
            MaterialProperty::AttenuationColor => self.attenuation_color.to_array().map_field_4(),
            MaterialProperty::AttenuationDistance => scalar_value(self.attenuation_distance),
            MaterialProperty::Thickness => scalar_value(self.thickness),
        }
    }

    pub fn set_value(&mut self, property: MaterialProperty, value: [f32; 4]) {
        match property {
            MaterialProperty::BaseColor => {
                self.base_color = Vec3::new(value[0], value[1], value[2]);
                self.alpha = value[3];
            }
            MaterialProperty::Emissive => self.emissive = Vec3::new(value[0], value[1], value[2]),
            MaterialProperty::EmissiveStrength => self.emissive_strength = value[0],
            MaterialProperty::Metallic => self.metallic = value[0],
            MaterialProperty::Roughness => self.roughness = value[0],
            MaterialProperty::Dispersion => self.dispersion = value[0],
            MaterialProperty::SheenColor => {
                self.sheen_color = Vec3::new(value[0], value[1], value[2])
            }
            MaterialProperty::SheenRoughness => self.sheen_roughness = value[0],
            MaterialProperty::Specular => self.specular = value[0],
            MaterialProperty::SpecularColor => {
                self.specular_color = Vec3::new(value[0], value[1], value[2])
            }
            MaterialProperty::Clearcoat => self.clearcoat = value[0],
            MaterialProperty::ClearcoatRoughness => self.clearcoat_roughness = value[0],
            MaterialProperty::Iridescence => self.iridescence = value[0],
            MaterialProperty::IridescenceIor => self.iridescence_ior = value[0],
            MaterialProperty::IridescenceThicknessMinimum => {
                self.iridescence_thickness_minimum = value[0]
            }
            MaterialProperty::IridescenceThicknessMaximum => {
                self.iridescence_thickness_maximum = value[0]
            }
            MaterialProperty::Ior => self.ior = value[0],
            MaterialProperty::Transmission => self.transmission = value[0],
            MaterialProperty::AttenuationColor => {
                self.attenuation_color = Vec3::new(value[0], value[1], value[2])
            }
            MaterialProperty::AttenuationDistance => self.attenuation_distance = value[0],
            MaterialProperty::Thickness => self.thickness = value[0],
        }
    }

    pub fn blend(&mut self, property: MaterialProperty, value: [f32; 4], weight: f32) {
        let authored = self.value(property);
        let mut blended = authored;
        match property {
            MaterialProperty::AttenuationDistance => {
                blended[0] = if weight >= 1.0 || !authored[0].is_finite() {
                    value[0]
                } else {
                    authored[0] + (value[0] - authored[0]) * weight
                };
            }
            _ => {
                for at in 0..property.components() {
                    blended[at] = authored[at] + (value[at] - authored[at]) * weight;
                }
            }
        }
        self.set_value(property, blended);
    }

    pub fn try_set(&mut self, field: FactorField, value: FactorValue) -> Result<(), String> {
        let spec = field.spec();
        spec.check(value, &format!("the {} of the material", field.name()))?;
        self.set_factor(field, value);
        Ok(())
    }

    pub fn set_checked(&mut self, field: FactorField, value: FactorValue) {
        if let Err(error) = self.try_set(field, value) {
            panic!("{error}");
        }
    }

    pub fn validate(&self, what: &str) -> Result<(), String> {
        for spec in FACTORS {
            spec.check(
                self.factor(spec.field),
                &format!("the {} of {what}", spec.field.name()),
            )?;
        }
        Ok(())
    }
}

fn scalar_value(value: f32) -> [f32; 4] {
    [value, 0.0, 0.0, 0.0]
}

trait MapField4 {
    fn map_field_4(self) -> [f32; 4];
}

impl MapField4 for [f32; 3] {
    fn map_field_4(self) -> [f32; 4] {
        [self[0], self[1], self[2], 0.0]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverrideValue {
    pub value: [f32; 4],
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialOverride {
    slots: [Option<OverrideValue>; MATERIAL_PROPERTY_COUNT],
}

impl Default for MaterialOverride {
    fn default() -> Self {
        Self {
            slots: [None; MATERIAL_PROPERTY_COUNT],
        }
    }
}

impl MaterialOverride {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, property: MaterialProperty) -> Option<OverrideValue> {
        self.slots[property.index()]
    }

    pub fn set(&mut self, property: MaterialProperty, value: [f32; 4], weight: f32) {
        assert!(
            weight.is_finite(),
            "a material override of weight {weight} weights no blend",
        );
        self.slots[property.index()] = Some(OverrideValue { value, weight });
    }

    pub fn with_scalar(mut self, property: MaterialProperty, value: f32, weight: f32) -> Self {
        assert_eq!(
            property.components(),
            1,
            "the material property {} holds no scalar",
            property.gltf_name(),
        );
        self.set(property, scalar_value(value), weight);
        self
    }

    pub fn with_vector3(mut self, property: MaterialProperty, value: Vec3, weight: f32) -> Self {
        assert_eq!(
            property.components(),
            3,
            "the material property {} holds no three dimensional vector",
            property.gltf_name(),
        );
        self.set(property, value.to_array().map_field_4(), weight);
        self
    }

    pub fn with_vector4(
        mut self,
        property: MaterialProperty,
        value: [f32; 4],
        weight: f32,
    ) -> Self {
        assert_eq!(
            property.components(),
            4,
            "the material property {} holds no four dimensional vector",
            property.gltf_name(),
        );
        self.set(property, value, weight);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    pub fn active(&self) -> impl Iterator<Item = (MaterialProperty, OverrideValue)> + '_ {
        MaterialProperty::ALL
            .iter()
            .copied()
            .filter_map(|property| self.get(property).map(|value| (property, value)))
    }
}

impl State for MaterialOverride {
    fn feed_state(&self, state: &mut StateHasher) {
        for slot in self.slots {
            match slot {
                Some(value) => {
                    state.feed_bool(true);
                    state.feed_vec4(dome_math::Vec4::from_array(value.value));
                    state.feed_f32(value.weight);
                }
                None => state.feed_bool(false),
            }
        }
    }
}

impl State for MaterialFactors {
    fn feed_state(&self, state: &mut StateHasher) {
        for spec in FACTORS {
            match self.factor(spec.field) {
                FactorValue::Number(bits) => state.feed_u32(bits),
                FactorValue::Vector3(bits) => {
                    for bits in bits {
                        state.feed_u32(bits);
                    }
                }
                FactorValue::Bool(value) => state.feed_bool(value),
                FactorValue::Mode(mode) => mode.feed_state(state),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factor_table_covers_every_field_once() {
        assert_eq!(FACTORS.len(), FactorField::ALL.len());
        let mut names = Vec::new();
        for field in FactorField::ALL {
            let matches = FACTORS.iter().filter(|spec| spec.field == *field).count();
            assert_eq!(
                matches,
                1,
                "the factor {} stands once in the table",
                field.name()
            );
            assert_eq!(field.spec().field, *field);
            names.push(field.name());
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), FactorField::ALL.len());
        let defaults = MaterialFactors::default();
        defaults.validate("the default material").unwrap();
        for spec in FACTORS {
            assert_eq!(
                defaults.factor(spec.field),
                factor_default_value(spec.default),
                "the default of {}",
                spec.field.name(),
            );
        }
    }

    fn factor_default_value(default: FactorDefault) -> FactorValue {
        match default {
            FactorDefault::Number(value) => FactorValue::number(value),
            FactorDefault::Vector3(value) => FactorValue::vector3(value),
            FactorDefault::Bool(value) => FactorValue::Bool(value),
            FactorDefault::Mode(value) => FactorValue::Mode(value),
        }
    }

    #[test]
    fn factor_metadata_bounds_checked_values_at_the_boundaries() {
        let in_range = |range: FactorRange| -> Vec<f32> {
            match range {
                FactorRange::Finite => vec![-1.0, 0.0, 1.0],
                FactorRange::Unit => vec![0.0, 0.5, 1.0],
                FactorRange::NonNegative => vec![0.0, f32::MAX],
                FactorRange::Positive => vec![f32::MIN_POSITIVE, 1.0, f32::MAX],
                FactorRange::PositiveInfinite => vec![f32::MIN_POSITIVE, f32::INFINITY],
                FactorRange::AtLeastOne => vec![1.0, f32::MAX],
            }
        };
        let out_of_range = |range: FactorRange| -> Vec<f32> {
            match range {
                FactorRange::Finite => vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
                FactorRange::Unit => vec![-f32::MIN_POSITIVE, 1.0 + f32::EPSILON, f32::NAN],
                FactorRange::NonNegative => vec![-f32::MIN_POSITIVE, f32::INFINITY, f32::NAN],
                FactorRange::Positive => vec![0.0, -1.0, f32::INFINITY, f32::NAN],
                FactorRange::PositiveInfinite => vec![0.0, -1.0, f32::NAN],
                FactorRange::AtLeastOne => vec![1.0 - f32::EPSILON, 0.0, f32::INFINITY, f32::NAN],
            }
        };
        for spec in FACTORS {
            let Some(range) = spec.range else {
                continue;
            };
            for value in in_range(range) {
                let accepted = match spec.kind {
                    FactorKind::Number => {
                        let mut factors = MaterialFactors::default();
                        factors
                            .try_set(spec.field, FactorValue::number(value))
                            .is_ok()
                    }
                    FactorKind::Vector3 => {
                        let mut factors = MaterialFactors::default();
                        factors
                            .try_set(spec.field, FactorValue::vector3(Vec3::splat(value)))
                            .is_ok()
                    }
                    FactorKind::Bool | FactorKind::Mode => true,
                };
                assert!(accepted, "{} accepts {value}", spec.field.name());
            }
            for value in out_of_range(range) {
                let rejected = match spec.kind {
                    FactorKind::Number => {
                        let mut factors = MaterialFactors::default();
                        factors
                            .try_set(spec.field, FactorValue::number(value))
                            .is_err()
                    }
                    FactorKind::Vector3 => {
                        let mut factors = MaterialFactors::default();
                        factors
                            .try_set(spec.field, FactorValue::vector3(Vec3::splat(value)))
                            .is_err()
                    }
                    FactorKind::Bool | FactorKind::Mode => false,
                };
                assert!(rejected, "{} rejects {value}", spec.field.name());
            }
        }
        let mut factors = MaterialFactors::default();
        let before = factors;
        assert!(
            factors
                .try_set(FactorField::Alpha, FactorValue::number(2.0))
                .is_err()
        );
        assert_eq!(factors, before);
    }

    #[test]
    fn property_table_covers_every_property_once() {
        assert_eq!(MATERIAL_PROPERTIES.len(), MaterialProperty::ALL.len());
        assert_eq!(MaterialProperty::COUNT, MaterialProperty::ALL.len());
        let mut gltf = Vec::new();
        for property in MaterialProperty::ALL {
            let spec = property.spec();
            assert_eq!(spec.property, *property);
            assert_eq!(property.gltf_name(), spec.gltf);
            assert_eq!(property.components(), spec.kind.components());
            gltf.push(spec.gltf);
            let factor = FACTORS
                .iter()
                .find(|held| held.field == spec.factor)
                .expect("a material property names a factor field");
            match property {
                MaterialProperty::BaseColor => {
                    assert_eq!(spec.factor, FactorField::BaseColor);
                    assert_eq!(spec.kind, MaterialPropertyKind::Vector4);
                    assert_eq!(factor.kind, FactorKind::Vector3);
                }
                _ => {
                    let expected = match spec.kind {
                        MaterialPropertyKind::Scalar => FactorKind::Number,
                        MaterialPropertyKind::Vector3 => FactorKind::Vector3,
                        MaterialPropertyKind::Vector4 => panic!("only base color holds four lanes"),
                    };
                    assert_eq!(factor.kind, expected, "{}", spec.gltf);
                }
            }
        }
        gltf.sort_unstable();
        gltf.dedup();
        assert_eq!(gltf.len(), MATERIAL_PROPERTIES.len());
    }

    #[test]
    fn factors_roundtrip_every_property_and_factor() {
        let mut factors = MaterialFactors::default();
        for spec in FACTORS {
            let value = factors.factor(spec.field);
            factors.set_factor(spec.field, value);
            assert_eq!(factors.factor(spec.field), value);
        }
        for property in MaterialProperty::ALL {
            let value = factors.value(*property);
            factors.set_value(*property, value);
            assert_eq!(factors.value(*property), value);
        }
    }

    #[test]
    fn overrides_blend_every_material_property() {
        let mut factors = MaterialFactors::default();
        for property in MaterialProperty::ALL {
            let spec = property.spec();
            let mut override_component = MaterialOverride::new();
            let value = [0.25, 0.5, 0.75, 1.0];
            let weight = 0.5;
            override_component.set(*property, value, weight);
            if let Some(held) = override_component.get(*property) {
                factors.blend(*property, held.value, held.weight);
            }
            let authored = MaterialFactors::default().value(*property);
            let blended = factors.value(*property);
            for at in 0..spec.components() {
                let expected = if *property == MaterialProperty::AttenuationDistance {
                    value[at]
                } else {
                    authored[at] + (value[at] - authored[at]) * weight
                };
                assert!(
                    (blended[at] - expected).abs() < 1e-5,
                    "{} lane {at}",
                    property.gltf_name(),
                );
            }
            assert_eq!(override_component.active().count(), 1);
            assert!(!override_component.is_empty());
            factors = MaterialFactors::default();
        }
    }
}

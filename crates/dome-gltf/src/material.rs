use crate::document::{
    Document, Extensions, NormalTextureInfo, TextureInfo, TextureTransform as Spec,
};
use crate::texture::Texture;
pub use dome_material::AlphaMode;
use dome_material::default as shared;
use dome_material::{MaterialFactors, TextureSlot as Slot};
use dome_math::{Vec2, Vec3};

const TEXTURE_TRANSFORM: &str = "KHR_texture_transform";
const EMISSIVE_STRENGTH: &str = "KHR_materials_emissive_strength";
const SPECULAR: &str = "KHR_materials_specular";
const IOR: &str = "KHR_materials_ior";
const UNLIT: &str = "KHR_materials_unlit";
const CLEARCOAT: &str = "KHR_materials_clearcoat";
const SHEEN: &str = "KHR_materials_sheen";
const ANISOTROPY: &str = "KHR_materials_anisotropy";
const TRANSMISSION: &str = "KHR_materials_transmission";
const VOLUME: &str = "KHR_materials_volume";
const IRIDESCENCE: &str = "KHR_materials_iridescence";
const DISPERSION: &str = "KHR_materials_dispersion";
const MATERIAL_EXTENSIONS: [&str; 11] = [
    EMISSIVE_STRENGTH,
    SPECULAR,
    IOR,
    UNLIT,
    CLEARCOAT,
    SHEEN,
    ANISOTROPY,
    TRANSMISSION,
    VOLUME,
    IRIDESCENCE,
    DISPERSION,
];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct EmissiveStrength {
    emissive_strength: Option<f32>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Specular {
    specular_factor: Option<f32>,
    specular_color_factor: Option<[f32; 3]>,
    specular_color_texture: Option<TextureInfo>,
    specular_texture: Option<TextureInfo>,
    dielectric_factor: Option<f32>,
}

#[derive(serde::Deserialize)]
struct Ior {
    ior: Option<f32>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Clearcoat {
    clearcoat_factor: Option<f32>,
    clearcoat_roughness_factor: Option<f32>,
    clearcoat_texture: Option<TextureInfo>,
    clearcoat_roughness_texture: Option<TextureInfo>,
    clearcoat_normal_texture: Option<NormalTextureInfo>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sheen {
    sheen_color_factor: Option<[f32; 3]>,
    sheen_color_texture: Option<TextureInfo>,
    sheen_roughness_factor: Option<f32>,
    sheen_roughness_texture: Option<TextureInfo>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transmission {
    transmission_factor: Option<f32>,
    transmission_texture: Option<TextureInfo>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Volume {
    thickness_factor: Option<f32>,
    thickness_texture: Option<TextureInfo>,
    attenuation_distance: Option<f32>,
    attenuation_color: Option<[f32; 3]>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Iridescence {
    iridescence_factor: Option<f32>,
    iridescence_texture: Option<TextureInfo>,
    iridescence_ior: Option<f32>,
    iridescence_thickness_minimum: Option<f32>,
    iridescence_thickness_maximum: Option<f32>,
    iridescence_thickness_texture: Option<TextureInfo>,
}

#[derive(serde::Deserialize)]
struct Dispersion {
    dispersion: Option<f32>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Anisotropy {
    anisotropy_strength: Option<f32>,
    anisotropy_rotation: Option<f32>,
    anisotropy_texture: Option<TextureInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureCoordinate {
    First,
    Second,
}

impl TextureCoordinate {
    pub fn index(self) -> usize {
        match self {
            Self::First => 0,
            Self::Second => 1,
        }
    }

    fn of(index: u32, what: &str) -> Result<Self, String> {
        match index {
            0 => Ok(Self::First),
            1 => Ok(Self::Second),
            held => Err(format!("{what} samples the texture coordinate set {held}")),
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
        offset: shared::TRANSFORM_OFFSET,
        rotation: shared::TRANSFORM_ROTATION,
        scale: shared::TRANSFORM_SCALE,
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureSlot {
    pub texture: usize,
    pub coordinate: TextureCoordinate,
    pub transform: TextureTransform,
}

pub struct Material {
    pub factors: MaterialFactors,
    pub textures: [Option<TextureSlot>; Slot::COUNT],
}

impl std::ops::Deref for Material {
    type Target = MaterialFactors;

    fn deref(&self) -> &MaterialFactors {
        &self.factors
    }
}

impl std::ops::DerefMut for Material {
    fn deref_mut(&mut self) -> &mut MaterialFactors {
        &mut self.factors
    }
}
impl Material {
    pub fn texture(&self, slot: Slot) -> Option<TextureSlot> {
        self.textures[slot.index()]
    }

    pub fn slots(&self) -> [Option<TextureSlot>; Slot::COUNT] {
        self.textures
    }

    pub fn coordinates(&self) -> [bool; 2] {
        let mut held = [false; 2];
        for slot in self.slots().into_iter().flatten() {
            held[slot.coordinate.index()] = true;
        }
        held
    }
}

pub(crate) fn build(
    document: &Document,
    sources: &[Texture],
    what: &str,
) -> Result<Vec<Material>, String> {
    document
        .materials
        .iter()
        .enumerate()
        .map(|(index, material)| {
            let held = format!("material {index} of {what}");
            let alpha_mode = match material.alpha_mode.as_deref() {
                None | Some("OPAQUE") => AlphaMode::Opaque,
                Some("MASK") => AlphaMode::Mask,
                Some("BLEND") => AlphaMode::Blend,
                Some(mode) => return Err(format!("{held} holds the alpha mode {mode}")),
            };
            let mut factors = MaterialFactors {
                alpha_mode,
                ..MaterialFactors::default()
            };
            let pbr = material.pbr_metallic_roughness.as_ref();
            if let Some(base_color) = pbr.and_then(|pbr| pbr.base_color_factor) {
                factors.base_color =
                    Vec3::from_array([base_color[0], base_color[1], base_color[2]]);
                factors.alpha = base_color[3];
            }
            if let Some(alpha_cutoff) = material.alpha_cutoff {
                factors.alpha_cutoff = alpha_cutoff;
            }
            let mut slots = [None; Slot::COUNT];
            slots[Slot::BaseColor.index()] = pbr
                .and_then(|pbr| pbr.base_color_texture.as_ref())
                .map(|info| slot(info, sources, &held))
                .transpose()?;
            slots[Slot::MetallicRoughness.index()] = pbr
                .and_then(|pbr| pbr.metallic_roughness_texture.as_ref())
                .map(|info| slot(info, sources, &held))
                .transpose()?;
            if let Some(metallic) = pbr.and_then(|pbr| pbr.metallic_factor) {
                factors.metallic = metallic;
            }
            if let Some(roughness) = pbr.and_then(|pbr| pbr.roughness_factor) {
                factors.roughness = roughness;
            }
            slots[Slot::Normal.index()] = material
                .normal_texture
                .as_ref()
                .map(|info| slot(&info.info, sources, &held))
                .transpose()?;
            if let Some(scale) = material.normal_texture.as_ref().and_then(|info| info.scale) {
                factors.normal_scale = scale;
            }
            slots[Slot::Occlusion.index()] = material
                .occlusion_texture
                .as_ref()
                .map(|info| slot(&info.info, sources, &held))
                .transpose()?;
            if let Some(strength) = material
                .occlusion_texture
                .as_ref()
                .and_then(|info| info.strength)
            {
                factors.occlusion_strength = strength;
            }
            if let Some(emissive) = material.emissive_factor {
                factors.emissive = Vec3::from_array(emissive);
            }
            slots[Slot::Emissive.index()] = material
                .emissive_texture
                .as_ref()
                .map(|info| slot(info, sources, &held))
                .transpose()?;
            if let Some(double_sided) = material.double_sided {
                factors.double_sided = double_sided;
            }
            extensions(material, &mut slots, sources, &held, &mut factors)?;
            factors.validate(&held)?;
            Ok(Material {
                factors,
                textures: slots,
            })
        })
        .collect()
}

fn extensions(
    material: &crate::document::Material,
    slots: &mut [Option<TextureSlot>; Slot::COUNT],
    sources: &[Texture],
    what: &str,
    factors: &mut MaterialFactors,
) -> Result<(), String> {
    let Some(extensions) = &material.extensions else {
        return Ok(());
    };
    if let Some(name) = extensions
        .names()
        .find(|name| !MATERIAL_EXTENSIONS.contains(&name.as_str()))
    {
        return Err(format!("{what} uses the extension {name}"));
    }
    if let Some(strength) = extensions
        .parse::<EmissiveStrength>(EMISSIVE_STRENGTH)
        .map_err(|error| format!("{what} holds the emissive strength {error}"))?
        .and_then(|item| item.emissive_strength)
    {
        factors.emissive_strength = strength;
    }
    let ior = extensions
        .parse::<Ior>(IOR)
        .map_err(|error| format!("{what} holds the index of refraction {error}"))?
        .and_then(|item| item.ior)
        .unwrap_or(factors.ior);
    if !ior.is_finite() || ior < 1.0 {
        return Err(format!("{what} holds the index of refraction {ior}"));
    }
    let ratio = (ior - 1.0) / (ior + 1.0);
    factors.dielectric = ratio * ratio;
    factors.ior = ior;
    if let Some(specular) = extensions
        .parse::<Specular>(SPECULAR)
        .map_err(|error| format!("{what} holds the specular extension {error}"))?
    {
        if let Some(factor) = specular.specular_factor {
            factors.specular = factor;
        }
        if let Some(color) = specular.specular_color_factor {
            factors.specular_color = Vec3::from_array(color);
        }
        if let Some(dielectric_factor) = specular.dielectric_factor {
            factors.dielectric = ratio * ratio * dielectric_factor;
        }
        slots[Slot::Specular.index()] = specular
            .specular_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
        slots[Slot::SpecularColor.index()] = specular
            .specular_color_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
    }
    if let Some(clearcoat) = extensions
        .parse::<Clearcoat>(CLEARCOAT)
        .map_err(|error| format!("{what} holds the clearcoat extension {error}"))?
    {
        if let Some(factor) = clearcoat.clearcoat_factor {
            factors.clearcoat = factor;
        }
        if let Some(roughness) = clearcoat.clearcoat_roughness_factor {
            factors.clearcoat_roughness = roughness;
        }
        if let Some(scale) = clearcoat
            .clearcoat_normal_texture
            .as_ref()
            .and_then(|info| info.scale)
        {
            factors.clearcoat_normal_scale = scale;
        }
        slots[Slot::Clearcoat.index()] = clearcoat
            .clearcoat_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
        slots[Slot::ClearcoatRoughness.index()] = clearcoat
            .clearcoat_roughness_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
        slots[Slot::ClearcoatNormal.index()] = clearcoat
            .clearcoat_normal_texture
            .as_ref()
            .map(|info| slot(&info.info, sources, what))
            .transpose()?;
    }
    if let Some(sheen) = extensions
        .parse::<Sheen>(SHEEN)
        .map_err(|error| format!("{what} holds the sheen extension {error}"))?
    {
        if let Some(color) = sheen.sheen_color_factor {
            factors.sheen_color = Vec3::from_array(color);
        }
        if let Some(roughness) = sheen.sheen_roughness_factor {
            factors.sheen_roughness = roughness;
        }
        slots[Slot::SheenColor.index()] = sheen
            .sheen_color_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
        slots[Slot::SheenRoughness.index()] = sheen
            .sheen_roughness_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
    }
    if let Some(anisotropy) = extensions
        .parse::<Anisotropy>(ANISOTROPY)
        .map_err(|error| format!("{what} holds the anisotropy extension {error}"))?
    {
        if let Some(strength) = anisotropy.anisotropy_strength {
            factors.anisotropy = strength;
        }
        if let Some(rotation) = anisotropy.anisotropy_rotation {
            factors.anisotropy_rotation = rotation;
        }
        slots[Slot::Anisotropy.index()] = anisotropy
            .anisotropy_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
    }
    if let Some(transmission) = extensions
        .parse::<Transmission>(TRANSMISSION)
        .map_err(|error| format!("{what} holds the transmission extension {error}"))?
    {
        if let Some(factor) = transmission.transmission_factor {
            factors.transmission = factor;
        }
        slots[Slot::Transmission.index()] = transmission
            .transmission_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
    }
    if let Some(volume) = extensions
        .parse::<Volume>(VOLUME)
        .map_err(|error| format!("{what} holds the volume extension {error}"))?
    {
        if let Some(thickness) = volume.thickness_factor {
            factors.thickness = thickness;
        }
        if let Some(distance) = volume.attenuation_distance {
            factors.attenuation_distance = distance;
        }
        if let Some(color) = volume.attenuation_color {
            factors.attenuation_color = Vec3::from_array(color);
        }
        slots[Slot::Thickness.index()] = volume
            .thickness_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
    }
    if let Some(iridescence) = extensions
        .parse::<Iridescence>(IRIDESCENCE)
        .map_err(|error| format!("{what} holds the iridescence extension {error}"))?
    {
        if let Some(factor) = iridescence.iridescence_factor {
            factors.iridescence = factor;
        }
        if let Some(ior) = iridescence.iridescence_ior {
            factors.iridescence_ior = ior;
        }
        if let Some(minimum) = iridescence.iridescence_thickness_minimum {
            factors.iridescence_thickness_minimum = minimum;
        }
        if let Some(maximum) = iridescence.iridescence_thickness_maximum {
            factors.iridescence_thickness_maximum = maximum;
        }
        slots[Slot::Iridescence.index()] = iridescence
            .iridescence_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
        slots[Slot::IridescenceThickness.index()] = iridescence
            .iridescence_thickness_texture
            .as_ref()
            .map(|info| slot(info, sources, what))
            .transpose()?;
    }
    if let Some(dispersion) = extensions
        .parse::<Dispersion>(DISPERSION)
        .map_err(|error| format!("{what} holds the dispersion extension {error}"))?
        && let Some(value) = dispersion.dispersion
    {
        factors.dispersion = value;
    }
    factors.unlit = extensions.contains(UNLIT);
    Ok(())
}
fn slot(info: &TextureInfo, textures: &[Texture], what: &str) -> Result<TextureSlot, String> {
    let (transform, coordinate) = placement(info.extensions.as_ref(), info.tex_coord, what)?;
    if info.index >= textures.len() {
        return Err(format!("{what} samples no texture {}", info.index));
    }
    if textures[info.index].image().is_none() {
        return Err(format!(
            "{what} samples the texture {} of no image source",
            info.index,
        ));
    }
    Ok(TextureSlot {
        texture: info.index,
        coordinate,
        transform,
    })
}

fn placement(
    extensions: Option<&Extensions>,
    coordinate: Option<u32>,
    what: &str,
) -> Result<(TextureTransform, TextureCoordinate), String> {
    let held = extensions
        .map(|extensions| extensions.parse::<Spec>(TEXTURE_TRANSFORM))
        .transpose()
        .map_err(|error| format!("{what} holds the texture transform {error}"))?
        .flatten();
    let Some(transform) = held else {
        return Ok((
            TextureTransform::IDENTITY,
            TextureCoordinate::of(coordinate.unwrap_or(0), what)?,
        ));
    };
    let offset = Vec2::from_array(
        transform
            .offset
            .unwrap_or(shared::TRANSFORM_OFFSET.to_array()),
    );
    let scale = Vec2::from_array(
        transform
            .scale
            .unwrap_or(shared::TRANSFORM_SCALE.to_array()),
    );
    let rotation = transform.rotation.unwrap_or(shared::TRANSFORM_ROTATION);
    if !offset.x.is_finite()
        || !offset.y.is_finite()
        || !scale.x.is_finite()
        || !scale.y.is_finite()
        || !rotation.is_finite()
    {
        return Err(format!(
            "{what} holds a texture transform of no finite number"
        ));
    }
    let held = TextureTransform {
        offset,
        rotation,
        scale,
    };
    let coordinate = transform.tex_coord.or(coordinate).unwrap_or(0);
    Ok((held, TextureCoordinate::of(coordinate, what)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_defaults_follow_the_shared_table() {
        let held = MaterialFactors::default();
        assert_eq!(held.emissive_strength, shared::EMISSIVE_STRENGTH);
        assert_eq!(held.dielectric, shared::DIELECTRIC);
        assert_eq!(held.specular, shared::SPECULAR);
        assert_eq!(held.specular_color, shared::SPECULAR_COLOR);
        assert_eq!(held.unlit, shared::UNLIT);
        assert_eq!(held.clearcoat, shared::CLEARCOAT);
        assert_eq!(held.clearcoat_roughness, shared::CLEARCOAT_ROUGHNESS);
        assert_eq!(held.clearcoat_normal_scale, shared::CLEARCOAT_NORMAL_SCALE);
        assert_eq!(held.sheen_color, shared::SHEEN_COLOR);
        assert_eq!(held.sheen_roughness, shared::SHEEN_ROUGHNESS);
        assert_eq!(held.anisotropy, shared::ANISOTROPY);
        assert_eq!(held.anisotropy_rotation, shared::ANISOTROPY_ROTATION);
        assert_eq!(held.ior, shared::IOR);
        assert_eq!(held.transmission, shared::TRANSMISSION);
        assert_eq!(held.thickness, shared::THICKNESS);
        assert_eq!(held.attenuation_color, shared::ATTENUATION_COLOR);
        assert_eq!(held.attenuation_distance, shared::ATTENUATION_DISTANCE);
        assert_eq!(held.iridescence, shared::IRIDESCENCE);
        assert_eq!(held.iridescence_ior, shared::IRIDESCENCE_IOR);
        assert_eq!(
            held.iridescence_thickness_minimum,
            shared::IRIDESCENCE_THICKNESS_MINIMUM
        );
        assert_eq!(
            held.iridescence_thickness_maximum,
            shared::IRIDESCENCE_THICKNESS_MAXIMUM
        );
        assert_eq!(held.dispersion, shared::DISPERSION);
        assert_eq!(TextureTransform::IDENTITY.offset, shared::TRANSFORM_OFFSET);
        assert_eq!(
            TextureTransform::IDENTITY.rotation,
            shared::TRANSFORM_ROTATION
        );
        assert_eq!(TextureTransform::IDENTITY.scale, shared::TRANSFORM_SCALE);
    }
}

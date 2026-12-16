use crate::document::{
    Document, Extensions, NormalTextureInfo, TextureInfo, TextureTransform as Spec,
};
use crate::texture::Texture;
use dome_material::TextureSlot as Slot;
use dome_material::default as shared;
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
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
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
    pub base_color: Vec3,
    pub alpha: f32,
    pub alpha_mode: AlphaMode,
    pub alpha_cutoff: f32,
    pub double_sided: bool,
    pub textures: [Option<TextureSlot>; Slot::COUNT],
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
            let pbr = material.pbr_metallic_roughness.as_ref();
            let base_color = pbr.and_then(|pbr| pbr.base_color_factor).unwrap_or([
                shared::BASE_COLOR.x,
                shared::BASE_COLOR.y,
                shared::BASE_COLOR.z,
                shared::ALPHA,
            ]);
            if !base_color.iter().all(|value| (0.0..=1.0).contains(value)) {
                return Err(format!("{held} holds the base color {base_color:?}"));
            }
            let alpha_cutoff = material.alpha_cutoff.unwrap_or(shared::ALPHA_CUTOFF);
            if !alpha_cutoff.is_finite() || alpha_cutoff < 0.0 {
                return Err(format!("{held} holds the alpha cutoff {alpha_cutoff}"));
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
            let metallic = pbr
                .and_then(|pbr| pbr.metallic_factor)
                .unwrap_or(shared::METALLIC);
            let roughness = pbr
                .and_then(|pbr| pbr.roughness_factor)
                .unwrap_or(shared::ROUGHNESS);
            if !(0.0..=1.0).contains(&metallic) {
                return Err(format!("{held} holds metallic {metallic}"));
            }
            if !(0.0..=1.0).contains(&roughness) {
                return Err(format!("{held} holds roughness {roughness}"));
            }
            slots[Slot::Normal.index()] = material
                .normal_texture
                .as_ref()
                .map(|info| slot(&info.info, sources, &held))
                .transpose()?;
            let normal_scale = material
                .normal_texture
                .as_ref()
                .and_then(|info| info.scale)
                .unwrap_or(shared::NORMAL_SCALE);
            if !normal_scale.is_finite() {
                return Err(format!("{held} holds normal scale {normal_scale}"));
            }
            slots[Slot::Occlusion.index()] = material
                .occlusion_texture
                .as_ref()
                .map(|info| slot(&info.info, sources, &held))
                .transpose()?;
            let occlusion_strength = material
                .occlusion_texture
                .as_ref()
                .and_then(|info| info.strength)
                .unwrap_or(shared::OCCLUSION_STRENGTH);
            if !(0.0..=1.0).contains(&occlusion_strength) {
                return Err(format!(
                    "{held} holds occlusion strength {occlusion_strength}"
                ));
            }
            let emissive = material
                .emissive_factor
                .unwrap_or(shared::EMISSIVE.to_array());
            if !emissive.iter().all(|value| (0.0..=1.0).contains(value)) {
                return Err(format!("{held} emits the light {emissive:?}"));
            }
            slots[Slot::Emissive.index()] = material
                .emissive_texture
                .as_ref()
                .map(|info| slot(info, sources, &held))
                .transpose()?;
            let held_ext = extensions(material, &mut slots, sources, &held)?;
            Ok(Material {
                base_color: Vec3::new(base_color[0], base_color[1], base_color[2]),
                alpha: base_color[3],
                alpha_mode,
                alpha_cutoff,
                double_sided: material.double_sided.unwrap_or(shared::DOUBLE_SIDED),
                textures: slots,
                metallic,
                roughness,
                normal_scale,
                occlusion_strength,
                emissive: Vec3::new(emissive[0], emissive[1], emissive[2]),
                emissive_strength: held_ext.strength,
                dielectric: held_ext.dielectric,
                specular: held_ext.specular,
                specular_color: held_ext.specular_color,
                unlit: held_ext.unlit,
                clearcoat: held_ext.clearcoat,
                clearcoat_roughness: held_ext.clearcoat_roughness,
                clearcoat_normal_scale: held_ext.clearcoat_normal_scale,
                sheen_color: held_ext.sheen_color,
                sheen_roughness: held_ext.sheen_roughness,
                anisotropy: held_ext.anisotropy,
                anisotropy_rotation: held_ext.anisotropy_rotation,
                ior: held_ext.ior,
                transmission: held_ext.transmission,
                thickness: held_ext.thickness,
                attenuation_color: held_ext.attenuation_color,
                attenuation_distance: held_ext.attenuation_distance,
                iridescence: held_ext.iridescence,
                iridescence_ior: held_ext.iridescence_ior,
                iridescence_thickness_minimum: held_ext.iridescence_thickness_minimum,
                iridescence_thickness_maximum: held_ext.iridescence_thickness_maximum,
                dispersion: held_ext.dispersion,
            })
        })
        .collect()
}

struct Resolved {
    strength: f32,
    dielectric: f32,
    specular: f32,
    specular_color: Vec3,
    unlit: bool,
    clearcoat: f32,
    clearcoat_roughness: f32,
    clearcoat_normal_scale: f32,
    sheen_color: Vec3,
    sheen_roughness: f32,
    anisotropy: f32,
    anisotropy_rotation: f32,
    ior: f32,
    transmission: f32,
    thickness: f32,
    attenuation_color: Vec3,
    attenuation_distance: f32,
    iridescence: f32,
    iridescence_ior: f32,
    iridescence_thickness_minimum: f32,
    iridescence_thickness_maximum: f32,
    dispersion: f32,
}

impl Default for Resolved {
    fn default() -> Self {
        Self {
            strength: shared::EMISSIVE_STRENGTH,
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

fn unit(value: f32, what: &str, name: &str) -> Result<f32, String> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(format!("{what} holds the {name} factor {value}"));
    }
    Ok(value)
}

fn extensions(
    material: &crate::document::Material,
    slots: &mut [Option<TextureSlot>; Slot::COUNT],
    sources: &[Texture],
    what: &str,
) -> Result<Resolved, String> {
    let mut held = Resolved::default();
    let Some(extensions) = &material.extensions else {
        return Ok(held);
    };
    if let Some(name) = extensions
        .names()
        .find(|name| !MATERIAL_EXTENSIONS.contains(&name.as_str()))
    {
        return Err(format!("{what} uses the extension {name}"));
    }
    held.strength = extensions
        .parse::<EmissiveStrength>(EMISSIVE_STRENGTH)
        .map_err(|error| format!("{what} holds the emissive strength {error}"))?
        .and_then(|item| item.emissive_strength)
        .unwrap_or(shared::EMISSIVE_STRENGTH);
    if !held.strength.is_finite() || held.strength < 0.0 {
        return Err(format!(
            "{what} holds the emissive strength {}",
            held.strength
        ));
    }
    let ior = extensions
        .parse::<Ior>(IOR)
        .map_err(|error| format!("{what} holds the index of refraction {error}"))?
        .and_then(|item| item.ior)
        .unwrap_or(shared::IOR);
    if !ior.is_finite() || ior < 1.0 {
        return Err(format!("{what} holds the index of refraction {ior}"));
    }
    let ratio = (ior - 1.0) / (ior + 1.0);
    held.dielectric = ratio * ratio;
    held.ior = ior;
    if let Some(specular) = extensions
        .parse::<Specular>(SPECULAR)
        .map_err(|error| format!("{what} holds the specular extension {error}"))?
    {
        held.specular = unit(
            specular.specular_factor.unwrap_or(shared::SPECULAR),
            what,
            "specular",
        )?;
        if let Some(color) = specular.specular_color_factor {
            if !color.iter().all(|value| value.is_finite() && *value >= 0.0) {
                return Err(format!("{what} holds the specular color {color:?}"));
            }
            held.specular_color = Vec3::new(color[0], color[1], color[2]);
        }
        let dielectric_factor = unit(
            specular.dielectric_factor.unwrap_or(1.0),
            what,
            "dielectric",
        )?;
        held.dielectric = ratio * ratio * dielectric_factor;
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
        held.clearcoat = unit(
            clearcoat.clearcoat_factor.unwrap_or(shared::CLEARCOAT),
            what,
            "clearcoat",
        )?;
        held.clearcoat_roughness = unit(
            clearcoat
                .clearcoat_roughness_factor
                .unwrap_or(shared::CLEARCOAT_ROUGHNESS),
            what,
            "clearcoat roughness",
        )?;
        held.clearcoat_normal_scale = clearcoat
            .clearcoat_normal_texture
            .as_ref()
            .and_then(|info| info.scale)
            .unwrap_or(shared::CLEARCOAT_NORMAL_SCALE);
        if !held.clearcoat_normal_scale.is_finite() {
            return Err(format!(
                "{what} holds the clearcoat normal scale {}",
                held.clearcoat_normal_scale
            ));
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
        let color = sheen
            .sheen_color_factor
            .unwrap_or(shared::SHEEN_COLOR.to_array());
        if !color.iter().all(|value| (0.0..=1.0).contains(value)) {
            return Err(format!("{what} holds the sheen color {color:?}"));
        }
        held.sheen_color = Vec3::new(color[0], color[1], color[2]);
        held.sheen_roughness = unit(
            sheen
                .sheen_roughness_factor
                .unwrap_or(shared::SHEEN_ROUGHNESS),
            what,
            "sheen roughness",
        )?;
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
        held.anisotropy = unit(
            anisotropy.anisotropy_strength.unwrap_or(shared::ANISOTROPY),
            what,
            "anisotropy strength",
        )?;
        held.anisotropy_rotation = anisotropy
            .anisotropy_rotation
            .unwrap_or(shared::ANISOTROPY_ROTATION);
        if !held.anisotropy_rotation.is_finite() {
            return Err(format!(
                "{what} holds the anisotropy rotation {}",
                held.anisotropy_rotation
            ));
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
        held.transmission = unit(
            transmission
                .transmission_factor
                .unwrap_or(shared::TRANSMISSION),
            what,
            "transmission",
        )?;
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
        held.thickness = volume.thickness_factor.unwrap_or(shared::THICKNESS);
        if !held.thickness.is_finite() || held.thickness < 0.0 {
            return Err(format!(
                "{what} holds the thickness factor {}",
                held.thickness
            ));
        }
        held.attenuation_distance = volume
            .attenuation_distance
            .unwrap_or(shared::ATTENUATION_DISTANCE);
        if held.attenuation_distance.is_nan() || held.attenuation_distance <= 0.0 {
            return Err(format!(
                "{what} holds the attenuation distance {}",
                held.attenuation_distance
            ));
        }
        let color = volume
            .attenuation_color
            .unwrap_or(shared::ATTENUATION_COLOR.to_array());
        if !color.iter().all(|value| (0.0..=1.0).contains(value)) {
            return Err(format!("{what} holds the attenuation color {color:?}"));
        }
        held.attenuation_color = Vec3::new(color[0], color[1], color[2]);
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
        held.iridescence = unit(
            iridescence
                .iridescence_factor
                .unwrap_or(shared::IRIDESCENCE),
            what,
            "iridescence",
        )?;
        held.iridescence_ior = iridescence
            .iridescence_ior
            .unwrap_or(shared::IRIDESCENCE_IOR);
        if !held.iridescence_ior.is_finite() || held.iridescence_ior < 1.0 {
            return Err(format!(
                "{what} holds the iridescence index of refraction {}",
                held.iridescence_ior
            ));
        }
        held.iridescence_thickness_minimum = iridescence
            .iridescence_thickness_minimum
            .unwrap_or(shared::IRIDESCENCE_THICKNESS_MINIMUM);
        held.iridescence_thickness_maximum = iridescence
            .iridescence_thickness_maximum
            .unwrap_or(shared::IRIDESCENCE_THICKNESS_MAXIMUM);
        for (value, name) in [
            (
                held.iridescence_thickness_minimum,
                "iridescence thickness minimum",
            ),
            (
                held.iridescence_thickness_maximum,
                "iridescence thickness maximum",
            ),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("{what} holds the {name} {value}"));
            }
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
    {
        held.dispersion = dispersion.dispersion.unwrap_or(shared::DISPERSION);
        if !held.dispersion.is_finite() || held.dispersion < 0.0 {
            return Err(format!("{what} holds the dispersion {}", held.dispersion));
        }
    }
    held.unlit = extensions.contains(UNLIT);
    Ok(held)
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
        let held = Resolved::default();
        assert_eq!(held.strength, shared::EMISSIVE_STRENGTH);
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

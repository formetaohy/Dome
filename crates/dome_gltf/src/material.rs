use crate::document::{Document, Extensions, TextureInfo, TextureTransform as Spec};
use crate::texture::Texture;
use dome_math::{Vec2, Vec3};

const TEXTURE_TRANSFORM: &str = "KHR_texture_transform";
const EMISSIVE_STRENGTH: &str = "KHR_materials_emissive_strength";
const SPECULAR: &str = "KHR_materials_specular";
const IOR: &str = "KHR_materials_ior";
const UNLIT: &str = "KHR_materials_unlit";
const CLEARCOAT: &str = "KHR_materials_clearcoat";
const MATERIAL_EXTENSIONS: [&str; 5] = [EMISSIVE_STRENGTH, SPECULAR, IOR, UNLIT, CLEARCOAT];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct EmissiveStrength {
    emissive_strength: Option<f32>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Specular {
    specular_factor: Option<f32>,
    specular_texture: Option<serde_json::Value>,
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
    clearcoat_texture: Option<serde_json::Value>,
    clearcoat_roughness_texture: Option<serde_json::Value>,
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
        offset: Vec2::ZERO,
        rotation: 0.0,
        scale: Vec2::ONE,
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
    pub base_color_texture: Option<TextureSlot>,
    pub metallic: f32,
    pub roughness: f32,
    pub metallic_roughness_texture: Option<TextureSlot>,
    pub normal_texture: Option<TextureSlot>,
    pub normal_scale: f32,
    pub occlusion_texture: Option<TextureSlot>,
    pub occlusion_strength: f32,
    pub emissive: Vec3,
    pub emissive_texture: Option<TextureSlot>,
    pub emissive_strength: f32,
    pub dielectric: f32,
    pub unlit: bool,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
}

impl Material {
    pub fn slots(&self) -> [Option<TextureSlot>; 5] {
        [
            self.base_color_texture,
            self.metallic_roughness_texture,
            self.normal_texture,
            self.occlusion_texture,
            self.emissive_texture,
        ]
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
    textures: &[Texture],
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
            let base_color = pbr
                .and_then(|pbr| pbr.base_color_factor)
                .unwrap_or([1.0; 4]);
            if !base_color.iter().all(|value| (0.0..=1.0).contains(value)) {
                return Err(format!("{held} holds the base color {base_color:?}"));
            }
            let alpha_cutoff = material.alpha_cutoff.unwrap_or(0.5);
            if !alpha_cutoff.is_finite() || alpha_cutoff < 0.0 {
                return Err(format!("{held} holds the alpha cutoff {alpha_cutoff}"));
            }
            let base_color_texture = pbr
                .and_then(|pbr| pbr.base_color_texture.as_ref())
                .map(|info| slot(info, textures, &held))
                .transpose()?;
            let metallic_roughness_texture = pbr
                .and_then(|pbr| pbr.metallic_roughness_texture.as_ref())
                .map(|info| slot(info, textures, &held))
                .transpose()?;
            let metallic = pbr.and_then(|pbr| pbr.metallic_factor).unwrap_or(1.0);
            let roughness = pbr.and_then(|pbr| pbr.roughness_factor).unwrap_or(1.0);
            if !(0.0..=1.0).contains(&metallic) {
                return Err(format!("{held} holds metallic {metallic}"));
            }
            if !(0.0..=1.0).contains(&roughness) {
                return Err(format!("{held} holds roughness {roughness}"));
            }
            let normal_texture = material
                .normal_texture
                .as_ref()
                .map(|info| slot(&info.info, textures, &held))
                .transpose()?;
            let normal_scale = material
                .normal_texture
                .as_ref()
                .and_then(|info| info.scale)
                .unwrap_or(1.0);
            if !normal_scale.is_finite() {
                return Err(format!("{held} holds normal scale {normal_scale}"));
            }
            let occlusion_texture = material
                .occlusion_texture
                .as_ref()
                .map(|info| slot(&info.info, textures, &held))
                .transpose()?;
            let occlusion_strength = material
                .occlusion_texture
                .as_ref()
                .and_then(|info| info.strength)
                .unwrap_or(1.0);
            if !(0.0..=1.0).contains(&occlusion_strength) {
                return Err(format!(
                    "{held} holds occlusion strength {occlusion_strength}"
                ));
            }
            let emissive = material.emissive_factor.unwrap_or([0.0; 3]);
            if !emissive.iter().all(|value| (0.0..=1.0).contains(value)) {
                return Err(format!("{held} emits the light {emissive:?}"));
            }
            let emissive_texture = material
                .emissive_texture
                .as_ref()
                .map(|info| slot(info, textures, &held))
                .transpose()?;
            let (strength, dielectric, unlit, clearcoat, clearcoat_roughness) =
                extensions(material, &held)?;
            Ok(Material {
                base_color: Vec3::new(base_color[0], base_color[1], base_color[2]),
                alpha: base_color[3],
                alpha_mode,
                alpha_cutoff,
                double_sided: material.double_sided.unwrap_or(false),
                base_color_texture,
                metallic,
                roughness,
                metallic_roughness_texture,
                normal_texture,
                normal_scale,
                occlusion_texture,
                occlusion_strength,
                emissive: Vec3::new(emissive[0], emissive[1], emissive[2]),
                emissive_texture,
                emissive_strength: strength,
                dielectric,
                unlit,
                clearcoat,
                clearcoat_roughness,
            })
        })
        .collect()
}

fn extensions(
    material: &crate::document::Material,
    what: &str,
) -> Result<(f32, f32, bool, f32, f32), String> {
    let Some(extensions) = &material.extensions else {
        return Ok((1.0, 0.04, false, 0.0, 0.0));
    };
    if let Some(name) = extensions
        .names()
        .find(|name| !MATERIAL_EXTENSIONS.contains(&name.as_str()))
    {
        return Err(format!("{what} uses the extension {name}"));
    }
    let strength = extensions
        .parse::<EmissiveStrength>(EMISSIVE_STRENGTH)
        .map_err(|error| format!("{what} holds the emissive strength {error}"))?
        .and_then(|held| held.emissive_strength)
        .unwrap_or(1.0);
    if !strength.is_finite() || strength < 0.0 {
        return Err(format!("{what} holds the emissive strength {strength}"));
    }
    let specular = extensions
        .parse::<Specular>(SPECULAR)
        .map_err(|error| format!("{what} holds the specular extension {error}"))?;
    let factor = specular
        .as_ref()
        .and_then(|held| held.specular_factor)
        .unwrap_or(1.0);
    if !factor.is_finite() || !(0.0..=1.0).contains(&factor) {
        return Err(format!("{what} holds the specular factor {factor}"));
    }
    if specular.is_some_and(|held| held.specular_texture.is_some()) {
        return Err(format!("{what} holds a specular texture of {SPECULAR}"));
    }
    let ior = extensions
        .parse::<Ior>(IOR)
        .map_err(|error| format!("{what} holds the index of refraction {error}"))?
        .and_then(|held| held.ior)
        .unwrap_or(1.5);
    if !ior.is_finite() || ior < 1.0 {
        return Err(format!("{what} holds the index of refraction {ior}"));
    }
    let clearcoat = extensions
        .parse::<Clearcoat>(CLEARCOAT)
        .map_err(|error| format!("{what} holds the clearcoat extension {error}"))?;
    let coat = clearcoat
        .as_ref()
        .and_then(|held| held.clearcoat_factor)
        .unwrap_or(0.0);
    let coat_roughness = clearcoat
        .as_ref()
        .and_then(|held| held.clearcoat_roughness_factor)
        .unwrap_or(0.0);
    if !coat.is_finite() || !(0.0..=1.0).contains(&coat) {
        return Err(format!("{what} holds the clearcoat factor {coat}"));
    }
    if !coat_roughness.is_finite() || !(0.0..=1.0).contains(&coat_roughness) {
        return Err(format!(
            "{what} holds the clearcoat roughness factor {coat_roughness}"
        ));
    }
    if clearcoat.is_some_and(|held| {
        held.clearcoat_texture.is_some() || held.clearcoat_roughness_texture.is_some()
    }) {
        return Err(format!("{what} holds a clearcoat texture of {CLEARCOAT}"));
    }
    let ratio = (ior - 1.0) / (ior + 1.0);
    Ok((
        strength,
        ratio * ratio * factor,
        extensions.contains(UNLIT),
        coat,
        coat_roughness,
    ))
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
    let offset = Vec2::from_array(transform.offset.unwrap_or([0.0; 2]));
    let scale = Vec2::from_array(transform.scale.unwrap_or([1.0; 2]));
    let rotation = transform.rotation.unwrap_or(0.0);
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

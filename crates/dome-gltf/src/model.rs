use crate::accessor::Store;
use crate::cancel::Cancel;
use crate::container::Container;
use crate::document::Document;
use crate::image::ImageSource;
use crate::material::{self, Material};
use crate::node::{self, Node};
use crate::texture::Texture;
use crate::vertex::{SkinVertex, Vertex};
use dome_animation::{Interpolation, Property, SPOT_CONE_TOLERANCE};
use dome_math::{Mat4, Vec3};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const SUPPORTED_EXTENSIONS: [&str; 18] = [
    "KHR_texture_transform",
    "KHR_texture_basisu",
    "KHR_materials_emissive_strength",
    "KHR_materials_specular",
    "KHR_materials_ior",
    "KHR_materials_unlit",
    "KHR_materials_clearcoat",
    "KHR_materials_sheen",
    "KHR_materials_anisotropy",
    "KHR_materials_transmission",
    "KHR_materials_volume",
    "KHR_materials_iridescence",
    "KHR_materials_dispersion",
    "KHR_lights_punctual",
    "EXT_meshopt_compression",
    "EXT_texture_webp",
    "KHR_animation_pointer",
    "EXT_mesh_gpu_instancing",
];

pub(crate) const LIGHTS_PUNCTUAL: &str = "KHR_lights_punctual";
const ANIMATION_POINTER: &str = "KHR_animation_pointer";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Camera {
    Perspective {
        yfov: f32,
        aspect_ratio: Option<f32>,
        znear: f32,
        zfar: Option<f32>,
    },
    Orthographic {
        xmag: f32,
        ymag: f32,
        znear: f32,
        zfar: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Directional,
    Point,
    Spot { inner: f32, outer: f32 },
}

pub struct Light {
    pub kind: LightKind,
    pub color: Vec3,
    pub intensity: f32,
    pub range: Option<f32>,
}

#[derive(serde::Deserialize)]
struct LightsExtension {
    lights: Vec<LightDef>,
}

#[derive(serde::Deserialize)]
struct LightDef {
    #[serde(rename = "type")]
    kind: String,
    color: Option<[f32; 3]>,
    intensity: Option<f32>,
    range: Option<f32>,
    spot: Option<SpotDef>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpotDef {
    inner_cone_angle: Option<f32>,
    outer_cone_angle: Option<f32>,
}
const DECODE_BUDGET: u64 = 64 << 20;

#[derive(Clone, Default)]
pub struct ModelSources {
    pub buffers: Vec<PathBuf>,
    pub images: Vec<ImageSource>,
}

impl ModelSources {
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.buffers
            .iter()
            .map(PathBuf::as_path)
            .chain(self.images.iter().filter_map(|image| image.file()))
    }
}

pub struct Model {
    pub images: Vec<ImageSource>,
    pub textures: Vec<Texture>,
    pub materials: Vec<Material>,
    pub meshes: Vec<Mesh>,
    pub skins: Vec<Skin>,
    pub animations: Vec<Animation>,
    pub nodes: Vec<Node>,
    pub lights: Vec<Light>,
    pub cameras: Vec<Camera>,
    pub roots: Vec<usize>,
}

pub struct Skin {
    pub joints: Vec<usize>,
    pub skeleton: Option<usize>,
    pub inverse_binds: Vec<Mat4>,
}

pub struct Animation {
    pub name: Option<String>,
    pub channels: Vec<Channel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChannelTarget {
    Node(usize),
    Material(usize),
    Light(usize),
}

pub struct Channel {
    pub target: ChannelTarget,
    pub property: Property,
    pub interpolation: Interpolation,
    pub times: Vec<f32>,
    pub values: Vec<f32>,
}

pub struct Mesh {
    pub primitives: Vec<Primitive>,
    pub weights: [f32; 4],
}

pub struct MorphTarget {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
}

pub(crate) const MAX_MORPH_TARGETS: usize = 4;

pub struct Primitive {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub skin: Option<Vec<SkinVertex>>,
    pub morphs: Vec<MorphTarget>,
    pub material: Option<usize>,
}

impl Model {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let cancel = Cancel::default();
        Self::load_with(path, &cancel)
    }

    pub fn load_with(path: impl AsRef<Path>, cancel: &Cancel) -> Result<Self, String> {
        let path = path.as_ref();
        let what = format!("the model {}", path.display());
        cancel.check(&what)?;
        let bytes = fs::read(path)
            .map_err(|error| format!("the model {} reads no bytes: {error}", path.display()))?;
        Self::open_with(&bytes, path, &crate::blobs::Files, cancel)
    }

    pub fn sources(bytes: &[u8], path: &Path) -> Result<ModelSources, String> {
        let what = format!("the model {}", path.display());
        let container = Container::open(bytes).map_err(|error| format!("{what} {error}"))?;
        let document: Document = serde_json::from_slice(container.json)
            .map_err(|error| format!("{what} holds no glTF text: {error}"))?;
        let base = base_of(path);
        let mut buffers = Vec::new();
        for buffer in &document.buffers {
            if let Some(uri) = &buffer.uri
                && let Some(source) =
                    crate::uri::path(uri, base).map_err(|error| format!("{what} {error}"))?
            {
                buffers.push(source);
            }
        }
        buffers.sort();
        buffers.dedup();
        let images = crate::image::sources(&container, bytes, &document, base, &what)?;
        Ok(ModelSources { buffers, images })
    }

    pub fn open(
        bytes: &[u8],
        path: &Path,
        blobs: &impl crate::blobs::Blobs,
    ) -> Result<Self, String> {
        let cancel = Cancel::default();
        Self::open_with(bytes, path, blobs, &cancel)
    }

    pub fn open_with(
        bytes: &[u8],
        path: &Path,
        blobs: &impl crate::blobs::Blobs,
        cancel: &Cancel,
    ) -> Result<Self, String> {
        let what = format!("the model {}", path.display());
        cancel.check(&what)?;
        let container = Container::open(bytes).map_err(|error| format!("{what} {error}"))?;
        let document: Document = serde_json::from_slice(container.json)
            .map_err(|error| format!("{what} holds no glTF text: {error}"))?;
        cancel.check(&what)?;
        check_version(&document, &what)?;
        let base = base_of(path);
        let mut budget = DECODE_BUDGET;
        let store = Store::new(
            &document,
            base,
            container.binary,
            blobs,
            &what,
            &mut budget,
            cancel,
        )?;
        let images = crate::image::sources(&container, bytes, &document, base, &what)?;
        cancel.check(&what)?;
        let textures = crate::texture::build(&document, &what, cancel)?;
        let materials = material::build(&document, &textures, &what, cancel)?;
        let meshes = meshes(&document, &store, &materials, &what, &mut budget)?;
        let skins = skins(&document, &store, &what)?;
        let lights = lights(&document, &what, cancel)?;
        let animations = animations(&document, &store, &lights, &what)?;
        let nodes = node::build(&document, &store, lights.len(), &what)?;
        cancel.check(&what)?;
        validate_nodes(&nodes, &document, &skins, &what)?;
        validate_skins(&nodes, &meshes, &skins, &what)?;
        let roots = roots(&document, &nodes)?;
        let cameras = cameras(&document, &what)?;
        validate_camera_refs(&document, &what)?;
        cancel.check(&what)?;
        Ok(Self {
            images,
            textures,
            materials,
            meshes,
            skins,
            animations,
            nodes,
            lights,
            cameras,
            roots,
        })
    }
}

fn base_of(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn check_version(document: &Document, what: &str) -> Result<(), String> {
    let version = &document.asset.version;
    let major = version
        .split_once('.')
        .map(|(major, _)| major)
        .unwrap_or(version);
    if major != "2" {
        return Err(format!("{what} holds the glTF version {version}"));
    }
    if let Some(required) = &document.extensions_required
        && let Some(held) = required
            .iter()
            .find(|held| !SUPPORTED_EXTENSIONS.contains(&held.as_str()))
    {
        return Err(format!("{what} requires the extension {held}"));
    }
    Ok(())
}

fn meshes(
    document: &Document,
    store: &Store<'_>,
    materials: &[Material],
    what: &str,
    budget: &mut u64,
) -> Result<Vec<Mesh>, String> {
    document
        .meshes
        .iter()
        .enumerate()
        .map(|(index, mesh)| {
            let budget = &mut *budget;
            let held = format!("mesh {index} of {what}");
            store.check(&held)?;
            let primitives = mesh
                .primitives
                .iter()
                .enumerate()
                .map(|(primitive, definition)| {
                    let at = format!("primitive {primitive} of {held}");
                    store.check(&at)?;
                    let material = definition.material;
                    if let Some(material) = material
                        && material >= materials.len()
                    {
                        return Err(format!(
                            "{at} names the material {material}, which the model does not hold"
                        ));
                    }
                    let coordinates =
                        material.map_or([false; 2], |material| materials[material].coordinates());
                    let geometry = crate::mesh::build(definition, store, coordinates, &at, budget)?;
                    Ok(Primitive {
                        vertices: geometry.vertices,
                        indices: geometry.indices,
                        skin: geometry.skin,
                        morphs: geometry.morphs,
                        material,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let targets = primitives.first().map_or(0, |held| held.morphs.len());
            if primitives.iter().any(|held| held.morphs.len() != targets) {
                return Err(format!(
                    "{held} holds morph targets counted differently across its primitives"
                ));
            }
            let mut weights = [0.0f32; MAX_MORPH_TARGETS];
            if let Some(given) = &mesh.weights {
                if given.len() != targets {
                    return Err(format!(
                        "{held} holds {} morph weights for {targets} morph targets",
                        given.len()
                    ));
                }
                if !given.iter().all(|value| value.is_finite()) {
                    return Err(format!("{held} holds a morph weight of no finite number"));
                }
                weights[..targets].copy_from_slice(given);
            }
            Ok(Mesh {
                primitives,
                weights,
            })
        })
        .collect()
}

fn lights(document: &Document, what: &str, cancel: &Cancel) -> Result<Vec<Light>, String> {
    cancel.check(what)?;
    let parsed = document
        .extensions
        .as_ref()
        .map(|extensions| extensions.parse::<LightsExtension>(LIGHTS_PUNCTUAL))
        .transpose()
        .map_err(|error| format!("{what} holds its punctual lights {error}"))?;
    let Some(held) = parsed.flatten() else {
        return Ok(Vec::new());
    };
    let mut lights = Vec::with_capacity(held.lights.len());
    for (index, def) in held.lights.into_iter().enumerate() {
        cancel.check(what)?;
        let at = format!("light {index} of {what}");
        let kind = match def.kind.as_str() {
            "directional" => {
                if def.spot.is_some() {
                    return Err(format!("{at} is a directional light with a spot cone"));
                }
                LightKind::Directional
            }
            "point" => {
                if def.spot.is_some() {
                    return Err(format!("{at} is a point light with a spot cone"));
                }
                LightKind::Point
            }
            "spot" => {
                let held = def.spot.unwrap_or(SpotDef {
                    inner_cone_angle: None,
                    outer_cone_angle: None,
                });
                let inner = held.inner_cone_angle.unwrap_or(0.0);
                let outer = held.outer_cone_angle.unwrap_or(std::f32::consts::FRAC_PI_4);
                if !inner.is_finite()
                    || !outer.is_finite()
                    || inner < 0.0
                    || outer <= 0.0
                    || inner > outer
                    || outer > std::f32::consts::FRAC_PI_2
                {
                    return Err(format!("{at} holds the cone angles {inner} and {outer}"));
                }
                LightKind::Spot { inner, outer }
            }
            other => return Err(format!("{at} is the light type {other}")),
        };
        let color = Vec3::from_array(def.color.unwrap_or([1.0; 3]));
        if !color.x.is_finite()
            || !color.y.is_finite()
            || !color.z.is_finite()
            || color.x < 0.0
            || color.y < 0.0
            || color.z < 0.0
        {
            return Err(format!("{at} holds the color {color:?}"));
        }
        let intensity = def.intensity.unwrap_or(1.0);
        if !intensity.is_finite() || intensity <= 0.0 {
            return Err(format!("{at} holds the intensity {intensity}"));
        }
        let range = match def.range {
            Some(0.0) => None,
            Some(held) if held.is_finite() && held > 0.0 => Some(held),
            Some(held) => return Err(format!("{at} holds the range {held}")),
            None => None,
        };
        lights.push(Light {
            kind,
            color,
            intensity,
            range,
        });
    }
    Ok(lights)
}

fn skins(document: &Document, store: &Store<'_>, what: &str) -> Result<Vec<Skin>, String> {
    document
        .skins
        .iter()
        .enumerate()
        .map(|(index, skin)| {
            let held = format!("skin {index} of {what}");
            store.check(&held)?;
            if skin.joints.is_empty() {
                return Err(format!("{held} names no joint"));
            }
            for (at, joint) in skin.joints.iter().enumerate() {
                store.check(&held)?;
                if *joint >= document.nodes.len() {
                    return Err(format!(
                        "{held} names the node {joint}, which the model does not hold"
                    ));
                }
                if skin.joints[..at].contains(joint) {
                    return Err(format!("{held} names the node {joint} twice"));
                }
            }
            if let Some(skeleton) = skin.skeleton
                && skeleton >= document.nodes.len()
            {
                return Err(format!(
                    "{held} roots at the node {skeleton}, which the model does not hold"
                ));
            }
            let inverse_binds = match skin.inverse_bind_matrices {
                Some(accessor) => {
                    let accessor = store.accessor(accessor)?;
                    if accessor.count() != skin.joints.len() {
                        return Err(format!(
                            "{held} holds {} inverse bind matrices for {} joints",
                            accessor.count(),
                            skin.joints.len(),
                        ));
                    }
                    let mut matrices = Vec::with_capacity(accessor.count());
                    for at in 0..accessor.count() {
                        store.check(&held)?;
                        let matrix = accessor.matrix4(at)?;
                        if !finite_matrix(matrix) {
                            return Err(format!(
                                "{held} holds an inverse bind matrix of no finite number"
                            ));
                        }
                        matrices.push(matrix);
                    }
                    matrices
                }
                None => vec![Mat4::IDENTITY; skin.joints.len()],
            };
            Ok(Skin {
                joints: skin.joints.clone(),
                skeleton: skin.skeleton,
                inverse_binds,
            })
        })
        .collect()
}

#[derive(serde::Deserialize)]
struct AnimationPointer {
    pointer: String,
}

fn pointer_target(
    target: &crate::document::AnimationTarget,
    what: &str,
) -> Result<(ChannelTarget, String), String> {
    let pointed = target
        .extensions
        .as_ref()
        .map(|extensions| extensions.parse::<AnimationPointer>(ANIMATION_POINTER))
        .transpose()
        .map_err(|error| format!("{what} holds its animation pointer {error}"))?
        .flatten();
    let Some(pointed) = pointed else {
        let node = target
            .node
            .ok_or_else(|| format!("{what} animates no node"))?;
        let path = target
            .path
            .clone()
            .ok_or_else(|| format!("{what} animates no property"))?;
        return Ok((ChannelTarget::Node(node), path));
    };
    if target.node.is_some() || target.path.is_some() {
        return Err(format!("{what} holds both a pointer and a target"));
    }
    let parts: Vec<&str> = pointed.pointer.split('/').collect();
    let well_formed = parts.len() >= 4
        && parts[0].is_empty()
        && matches!(parts[1], "nodes" | "materials" | "lights")
        && !parts[2].is_empty()
        && parts[2].bytes().all(|byte| byte.is_ascii_digit())
        && ((parts.len() == 4
            && ((parts[1] == "nodes"
                && matches!(parts[3], "translation" | "rotation" | "scale" | "weights"))
                || (parts[1] == "materials" && parts[3] == "emissiveFactor")
                || (parts[1] == "lights"
                    && matches!(
                        parts[3],
                        "intensity" | "color" | "range" | "innerConeAngle" | "outerConeAngle"
                    ))))
            || (parts.len() == 5
                && parts[1] == "materials"
                && parts[3] == "pbrMetallicRoughness"
                && matches!(
                    parts[4],
                    "baseColorFactor" | "metallicFactor" | "roughnessFactor"
                ))
            || (parts.len() == 6
                && parts[1] == "materials"
                && parts[3] == "extensions"
                && ((parts[4] == "KHR_materials_emissive_strength"
                    && parts[5] == "emissiveStrength")
                    || (parts[4] == "KHR_materials_dispersion" && parts[5] == "dispersion")
                    || (parts[4] == "KHR_materials_sheen"
                        && matches!(parts[5], "sheenColorFactor" | "sheenRoughnessFactor"))
                    || (parts[4] == "KHR_materials_clearcoat"
                        && matches!(parts[5], "clearcoatFactor" | "clearcoatRoughnessFactor"))
                    || (parts[4] == "KHR_materials_iridescence"
                        && matches!(
                            parts[5],
                            "iridescenceFactor"
                                | "iridescenceIor"
                                | "iridescenceThicknessMinimum"
                                | "iridescenceThicknessMaximum"
                        ))
                    || (parts[4] == "KHR_materials_ior" && parts[5] == "ior")
                    || (parts[4] == "KHR_materials_specular"
                        && matches!(parts[5], "specularFactor" | "specularColorFactor"))
                    || (parts[4] == "KHR_materials_transmission"
                        && parts[5] == "transmissionFactor")
                    || (parts[4] == "KHR_materials_volume"
                        && matches!(
                            parts[5],
                            "attenuationColor" | "attenuationDistance" | "thicknessFactor"
                        )))));
    if !well_formed {
        return Err(format!("{what} animates the pointer {}", pointed.pointer));
    }
    let index: usize = parts[2]
        .parse()
        .map_err(|_| format!("{what} animates the pointer {}", pointed.pointer))?;
    let target = match parts[1] {
        "nodes" => ChannelTarget::Node(index),
        "materials" => ChannelTarget::Material(index),
        _ => ChannelTarget::Light(index),
    };
    Ok((
        target,
        String::from(*parts.last().expect("a pointer names a property")),
    ))
}

fn animations(
    document: &Document,
    store: &Store<'_>,
    lights: &[Light],
    what: &str,
) -> Result<Vec<Animation>, String> {
    document
        .animations
        .iter()
        .enumerate()
        .map(|(index, animation)| {
            let held = format!("animation {index} of {what}");
            store.check(&held)?;
            if animation.channels.is_empty() {
                return Err(format!("{held} holds no channel"));
            }
            let mut channels = Vec::with_capacity(animation.channels.len());
            let mut seen = BTreeSet::new();
            for (at, channel) in animation.channels.iter().enumerate() {
                store.check(&held)?;
                let channel_what = format!("channel {at} of {held}");
                let sampler = animation.samplers.get(channel.sampler).ok_or_else(|| {
                    format!(
                        "{channel_what} names the sampler {}, which the animation does not hold",
                        channel.sampler,
                    )
                })?;
                let (target, path) = pointer_target(&channel.target, &channel_what)?;
                let property = match path.as_str() {
                    "translation" => Property::Translation,
                    "rotation" => Property::Rotation,
                    "scale" => Property::Scale,
                    "weights" => Property::Weights,
                    "emissiveFactor" => Property::Emissive,
                    "emissiveStrength" => Property::EmissiveStrength,
                    "dispersion" => Property::Dispersion,
                    "sheenColorFactor" => Property::SheenColor,
                    "sheenRoughnessFactor" => Property::SheenRoughness,
                    "clearcoatFactor" => Property::Clearcoat,
                    "clearcoatRoughnessFactor" => Property::ClearcoatRoughness,
                    "iridescenceFactor" => Property::Iridescence,
                    "ior" => Property::Ior,
                    "iridescenceIor" => Property::IridescenceIor,
                    "iridescenceThicknessMinimum" => Property::IridescenceThicknessMinimum,
                    "iridescenceThicknessMaximum" => Property::IridescenceThicknessMaximum,
                    "transmissionFactor" => Property::Transmission,
                    "specularFactor" => Property::Specular,
                    "specularColorFactor" => Property::SpecularColor,
                    "attenuationColor" => Property::AttenuationColor,
                    "attenuationDistance" => Property::AttenuationDistance,
                    "thicknessFactor" => Property::Thickness,
                    "baseColorFactor" => Property::BaseColor,
                    "metallicFactor" => Property::Metallic,
                    "roughnessFactor" => Property::Roughness,
                    "intensity" => Property::Intensity,
                    "color" => Property::Color,
                    "range" => Property::Range,
                    "innerConeAngle" => Property::SpotInner,
                    "outerConeAngle" => Property::SpotOuter,
                    other => return Err(format!("{channel_what} animates the property {other}")),
                };
                let named = match target {
                    ChannelTarget::Node(node) => {
                        if node >= document.nodes.len() {
                            return Err(format!(
                                "{channel_what} animates the node {node}, which the model does not hold"
                            ));
                        }
                        if !matches!(
                            property,
                            Property::Translation
                                | Property::Rotation
                                | Property::Scale
                                | Property::Weights
                        ) {
                            return Err(format!(
                                "{channel_what} animates the {} of node {node}",
                                property.name(),
                            ));
                        }
                        format!("node {node}")
                    }
                    ChannelTarget::Material(index) => {
                        if index >= document.materials.len() {
                            return Err(format!(
                                "{channel_what} animates the material {index}, which the model does not hold"
                            ));
                        }
                        if !matches!(
                            property,
                            Property::Emissive
                                | Property::EmissiveStrength
                                | Property::BaseColor
                                | Property::Metallic
                                | Property::Roughness
                                | Property::Dispersion
                                | Property::SheenColor
                                | Property::SheenRoughness
                                | Property::Clearcoat
                                | Property::ClearcoatRoughness
                                | Property::Iridescence
                                | Property::Ior
                                | Property::IridescenceIor
                                | Property::IridescenceThicknessMinimum
                                | Property::IridescenceThicknessMaximum
                                | Property::Transmission
                                | Property::Specular
                                | Property::SpecularColor
                                | Property::AttenuationColor
                                | Property::AttenuationDistance
                                | Property::Thickness
                        ) {
                            return Err(format!(
                                "{channel_what} animates the {} of material {index}",
                                property.name(),
                            ));
                        }
                        format!("material {index}")
                    }
                    ChannelTarget::Light(index) => {
                        if index >= lights.len() {
                            return Err(format!(
                                "{channel_what} animates the light {index}, which the model does not hold"
                            ));
                        }
                        let kind = lights[index].kind;
                        let kind_ok = match property {
                            Property::Intensity | Property::Color => true,
                            Property::Range => !matches!(kind, LightKind::Directional),
                            Property::SpotInner | Property::SpotOuter => {
                                matches!(kind, LightKind::Spot { .. })
                            }
                            _ => false,
                        };
                        if !kind_ok {
                            return Err(format!(
                                "{channel_what} animates the {} of light {index}",
                                property.name(),
                            ));
                        }
                        format!("light {index}")
                    }
                };
                if !seen.insert((target, property)) {
                    return Err(format!(
                        "{channel_what} animates the {} of {named} twice",
                        property.name(),
                    ));
                }
                let interpolation = match sampler.interpolation.as_deref().unwrap_or("LINEAR") {
                    "STEP" => Interpolation::Step,
                    "LINEAR" => Interpolation::Linear,
                    "CUBICSPLINE" => Interpolation::CubicSpline,
                    other => return Err(format!("{channel_what} interpolates by {other}")),
                };
                let input = store.accessor(sampler.input)?;
                let mut times = Vec::with_capacity(input.count());
                for key in 0..input.count() {
                    store.check(&channel_what)?;
                    times.push(input.scalar_at(key)?);
                }
                if times.is_empty() {
                    return Err(format!("{channel_what} holds no key"));
                }
                if !times.iter().all(|time| time.is_finite()) {
                    return Err(format!("{channel_what} holds a time of no finite number"));
                }
                if !times.windows(2).all(|window| window[0] < window[1]) {
                    return Err(format!("{channel_what} holds times out of order"));
                }
                let output = store.accessor(sampler.output)?;
                let stride = match interpolation {
                    Interpolation::CubicSpline => 3,
                    Interpolation::Step | Interpolation::Linear => 1,
                };
                let groups = times.len() * stride;
                let targets = if property == Property::Weights {
                    let ChannelTarget::Node(node) = target else {
                        unreachable!("only a node animates morph weights")
                    };
                    let mesh = document.nodes[node].mesh.ok_or_else(|| {
                        format!("{channel_what} animates the morph weights of node {node} of no mesh")
                    })?;
                    let held = document
                        .meshes
                        .get(mesh)
                        .and_then(|mesh| mesh.primitives.first())
                        .and_then(|primitive| primitive.targets.as_ref())
                        .map_or(0, |targets| targets.len());
                    if held == 0 || held > MAX_MORPH_TARGETS {
                        return Err(format!(
                            "{channel_what} animates the morph weights of node {node} holding {held} morph targets"
                        ));
                    }
                    held
                } else {
                    1
                };
                if output.count() != groups * targets {
                    return Err(format!(
                        "{channel_what} holds {} values for {} keys",
                        output.count(),
                        times.len(),
                    ));
                }
                let components = property.components();
                let mut values = Vec::with_capacity(output.count() * components);
                if property == Property::Weights {
                    for group in 0..groups {
                        store.check(&channel_what)?;
                        let mut held = [0.0f32; 4];
                        for (target, slot) in held.iter_mut().enumerate().take(targets) {
                            *slot = output.scalar_at(group * targets + target)?;
                        }
                        values.extend(held);
                    }
                } else if components == 1 {
                    for key in 0..output.count() {
                        store.check(&channel_what)?;
                        values.push(output.scalar_at(key)?);
                    }
                } else {
                    for key in 0..output.count() {
                        store.check(&channel_what)?;
                        if components == 4 {
                            values.extend(output.vector4(key)?);
                        } else {
                            values.extend(output.vector3(key)?);
                        }
                    }
                }
                if !values.iter().all(|value| value.is_finite()) {
                    return Err(format!("{channel_what} holds a value of no finite number"));
                }
                let within = |value: f32| match property {
                    Property::Emissive
                    | Property::Intensity
                    | Property::EmissiveStrength
                    | Property::Dispersion
                    | Property::SpecularColor => value >= 0.0,
                    Property::Color
                    | Property::BaseColor
                    | Property::Metallic
                    | Property::Roughness
                    | Property::SheenColor
                    | Property::SheenRoughness
                    | Property::Clearcoat
                    | Property::ClearcoatRoughness
                    | Property::Iridescence
                    | Property::Transmission
                    | Property::Specular
                    | Property::AttenuationColor => (0.0..=1.0).contains(&value),
                    Property::Ior | Property::IridescenceIor => value >= 1.0,
                    Property::AttenuationDistance => value > 0.0,
                    Property::Thickness
                    | Property::IridescenceThicknessMinimum
                    | Property::IridescenceThicknessMaximum => value >= 0.0,
                    Property::Range => value > 0.0,
                    Property::SpotInner => {
                        (0.0..=std::f32::consts::FRAC_PI_2).contains(&value)
                    }
                    Property::SpotOuter => {
                        value > 0.0 && value <= std::f32::consts::FRAC_PI_2
                    }
                    _ => true,
                };
                for (at, value) in values.iter().enumerate() {
                    if interpolation == Interpolation::CubicSpline && (at / components) % 3 != 1 {
                        continue;
                    }
                    if !within(*value) {
                        return Err(format!(
                            "{channel_what} holds a {} of {value}",
                            property.name(),
                        ));
                    }
                }
                channels.push(Channel {
                    target,
                    property,
                    interpolation,
                    times,
                    values,
                });
            }
            validate_spot_pairs(&channels, lights, &held)?;
            Ok(Animation {
                name: animation.name.clone(),
                channels,
            })
        })
        .collect()
}

enum ConeTrack {
    Track(dome_animation::Track),
    Constant(f32),
}

impl ConeTrack {
    fn sample(&self, time: f32) -> f32 {
        match self {
            ConeTrack::Track(track) => match track.sample(time) {
                dome_animation::Sample::Scalar(value) => value,
                _ => unreachable!("a spot cone track samples a scalar"),
            },
            ConeTrack::Constant(value) => *value,
        }
    }
}

fn cone_track(
    channel: Option<&Channel>,
    property: Property,
    authored: f32,
    light: usize,
) -> Result<ConeTrack, String> {
    match channel {
        Some(channel) => {
            let track = dome_animation::Track::new(
                format!("light {light}"),
                property,
                channel.interpolation,
                channel.times.clone(),
                channel.values.clone(),
            )?;
            Ok(ConeTrack::Track(track))
        }
        None => Ok(ConeTrack::Constant(authored)),
    }
}

fn validate_spot_pairs(channels: &[Channel], lights: &[Light], what: &str) -> Result<(), String> {
    for (index, light) in lights.iter().enumerate() {
        let LightKind::Spot {
            inner: authored_inner,
            outer: authored_outer,
        } = light.kind
        else {
            continue;
        };
        let inner_channel = channels.iter().find(|channel| {
            channel.target == ChannelTarget::Light(index) && channel.property == Property::SpotInner
        });
        let outer_channel = channels.iter().find(|channel| {
            channel.target == ChannelTarget::Light(index) && channel.property == Property::SpotOuter
        });
        if inner_channel.is_none() && outer_channel.is_none() {
            continue;
        }
        let inner = cone_track(inner_channel, Property::SpotInner, authored_inner, index)?;
        let outer = cone_track(outer_channel, Property::SpotOuter, authored_outer, index)?;
        let mut times: Vec<f32> = Vec::new();
        if let Some(channel) = inner_channel {
            times.extend_from_slice(&channel.times);
        }
        if let Some(channel) = outer_channel {
            times.extend_from_slice(&channel.times);
        }
        times.sort_by(|first, second| first.total_cmp(second));
        times.dedup();
        let crossing = |time: f32| {
            let inner_value = inner.sample(time);
            let outer_value = outer.sample(time);
            (inner_value > outer_value + SPOT_CONE_TOLERANCE).then_some((
                time,
                inner_value,
                outer_value,
            ))
        };
        let mut violated: Option<(f32, f32, f32)> = None;
        if times.len() == 1 {
            violated = crossing(times[0]);
        }
        for window in times.windows(2) {
            let (start, end) = (window[0], window[1]);
            if let Some(hit) = crossing(start).or_else(|| crossing(end)) {
                violated = Some(hit);
                break;
            }
            // fit the difference cubic from four samples and probe its critical points
            let span = end - start;
            let at = |phase: f32| {
                inner.sample(start + span * phase) - outer.sample(start + span * phase)
            };
            let (s0, s1, s2, s3) = (at(0.0), at(1.0 / 3.0), at(2.0 / 3.0), at(1.0));
            let (f1, f2, f3) = (s1 - s0, s2 - s0, s3 - s0);
            let a = (9.0 * f3 - 27.0 * f2 + 27.0 * f1) * 0.5;
            let b = (9.0 * f3 - 27.0 * f1 - 8.0 * a) / 6.0;
            let c = f3 - a - b;
            let mut roots: Vec<f32> = Vec::new();
            if a.abs() > 1e-12 {
                let disc = 4.0 * b * b - 12.0 * a * c;
                if disc >= 0.0 {
                    let root = disc.sqrt();
                    roots.push((-2.0 * b + root) / (6.0 * a));
                    roots.push((-2.0 * b - root) / (6.0 * a));
                }
            } else if b.abs() > 1e-12 {
                roots.push(-c / (2.0 * b));
            }
            for phase in roots {
                if (0.0..=1.0).contains(&phase) {
                    let time = start + span * phase;
                    if let Some(hit) = crossing(time) {
                        violated = Some(hit);
                        break;
                    }
                }
            }
            if violated.is_some() {
                break;
            }
        }
        if let Some((time, inner_value, outer_value)) = violated {
            return Err(format!(
                "{what} animates light {index} with the inner cone angle {inner_value} past the outer {outer_value} at {time}"
            ));
        }
    }
    Ok(())
}

fn validate_skins(
    nodes: &[Node],
    meshes: &[Mesh],
    skins: &[Skin],
    what: &str,
) -> Result<(), String> {
    for (index, node) in nodes.iter().enumerate() {
        let Some(skin) = node.skin else {
            continue;
        };
        let Some(mesh) = node.mesh else {
            continue;
        };
        for (at, primitive) in meshes[mesh].primitives.iter().enumerate() {
            let Some(held) = primitive.skin.as_ref() else {
                return Err(format!(
                    "primitive {at} of the mesh {mesh} on node {index} of {what} holds no skin weights"
                ));
            };
            if held.len() != primitive.vertices.len() {
                return Err(format!(
                    "primitive {at} of the mesh {mesh} on node {index} of {what} holds {} skin weights for {} vertices",
                    held.len(),
                    primitive.vertices.len(),
                ));
            }
            for vertex in held {
                for joint in vertex.joints {
                    if (joint as usize) >= skins[skin].joints.len() {
                        return Err(format!(
                            "primitive {at} of the mesh {mesh} on node {index} of {what} names the joint {joint} beyond {}",
                            skins[skin].joints.len(),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn finite_matrix(matrix: Mat4) -> bool {
    matrix.cols.iter().all(|column| {
        column.x.is_finite() && column.y.is_finite() && column.z.is_finite() && column.w.is_finite()
    })
}

fn validate_nodes(
    nodes: &[Node],
    document: &Document,
    skins: &[Skin],
    what: &str,
) -> Result<(), String> {
    for (index, node) in nodes.iter().enumerate() {
        if let Some(skin) = node.skin
            && skin >= skins.len()
        {
            return Err(format!(
                "node {index} of {what} names the skin {skin}, which the model does not hold"
            ));
        }
        if let Some(mesh) = node.mesh
            && mesh >= document.meshes.len()
        {
            return Err(format!(
                "node {index} of {what} names the mesh {mesh}, which the model does not hold"
            ));
        }
        for child in &node.children {
            if *child >= nodes.len() {
                return Err(format!(
                    "node {index} of {what} holds the child {child}, which the model does not hold"
                ));
            }
        }
    }
    let mut state = vec![0u8; nodes.len()];
    for index in 0..nodes.len() {
        visit(nodes, index, &mut state, what)?;
    }
    Ok(())
}

fn visit(nodes: &[Node], index: usize, state: &mut [u8], what: &str) -> Result<(), String> {
    if state[index] != 0 {
        return Ok(());
    }
    state[index] = 1;
    let mut stack = vec![(index, 0usize)];
    while let Some((node, child)) = stack.last_mut() {
        let node = *node;
        if *child == nodes[node].children.len() {
            state[node] = 2;
            stack.pop();
            continue;
        }
        let next = nodes[node].children[*child];
        *child += 1;
        match state[next] {
            0 => {
                state[next] = 1;
                stack.push((next, 0));
            }
            1 => return Err(format!("{what} closes the node {next} into a cycle")),
            _ => {}
        }
    }
    Ok(())
}

fn cameras(document: &Document, what: &str) -> Result<Vec<Camera>, String> {
    document
        .cameras
        .iter()
        .enumerate()
        .map(|(index, def)| {
            let held = format!("camera {index} of {what}");
            match def.kind.as_str() {
                "perspective" => {
                    let perspective = def
                        .perspective
                        .as_ref()
                        .ok_or_else(|| format!("{held} holds no perspective"))?;
                    if !(perspective.yfov.is_finite()
                        && perspective.yfov > 0.0
                        && perspective.yfov < std::f32::consts::PI)
                    {
                        return Err(format!("{held} holds the yfov {}", perspective.yfov));
                    }
                    if !(perspective.znear.is_finite() && perspective.znear > 0.0) {
                        return Err(format!("{held} holds the near {}", perspective.znear));
                    }
                    if let Some(zfar) = perspective.zfar
                        && !(zfar.is_finite() && zfar > perspective.znear)
                    {
                        return Err(format!("{held} holds the far {zfar}"));
                    }
                    if let Some(aspect) = perspective.aspect_ratio
                        && !(aspect.is_finite() && aspect > 0.0)
                    {
                        return Err(format!("{held} holds the aspect ratio {aspect}"));
                    }
                    Ok(Camera::Perspective {
                        yfov: perspective.yfov,
                        aspect_ratio: perspective.aspect_ratio,
                        znear: perspective.znear,
                        zfar: perspective.zfar,
                    })
                }
                "orthographic" => {
                    let orthographic = def
                        .orthographic
                        .as_ref()
                        .ok_or_else(|| format!("{held} holds no orthographic"))?;
                    if !(orthographic.xmag.is_finite()
                        && orthographic.xmag != 0.0
                        && orthographic.ymag.is_finite()
                        && orthographic.ymag != 0.0)
                    {
                        return Err(format!("{held} holds no extent"));
                    }
                    if !(orthographic.znear.is_finite()
                        && orthographic.znear > 0.0
                        && orthographic.zfar.is_finite()
                        && orthographic.zfar > orthographic.znear)
                    {
                        return Err(format!(
                            "{held} holds the near {} and far {}",
                            orthographic.znear, orthographic.zfar
                        ));
                    }
                    Ok(Camera::Orthographic {
                        xmag: orthographic.xmag,
                        ymag: orthographic.ymag,
                        znear: orthographic.znear,
                        zfar: orthographic.zfar,
                    })
                }
                other => Err(format!("{held} is the camera type {other}")),
            }
        })
        .collect()
}

fn validate_camera_refs(document: &Document, what: &str) -> Result<(), String> {
    for (index, node) in document.nodes.iter().enumerate() {
        if let Some(camera) = node.camera
            && camera >= document.cameras.len()
        {
            return Err(format!(
                "{what} names the camera {camera} on node {index}, which the model does not hold"
            ));
        }
    }
    Ok(())
}

fn roots(document: &Document, nodes: &[Node]) -> Result<Vec<usize>, String> {
    if let Some(index) = document.scene
        && index >= document.scenes.len()
    {
        return Err(format!("the model holds no scene {index}"));
    }
    if !document.scenes.is_empty() {
        let mut roots = Vec::new();
        for (index, scene) in document.scenes.iter().enumerate() {
            for root in scene.nodes.iter().flatten() {
                if *root >= nodes.len() {
                    return Err(format!(
                        "scene {index} of the model names the node {root}, which the model does not hold"
                    ));
                }
                if !roots.contains(root) {
                    roots.push(*root);
                }
            }
        }
        return Ok(roots);
    }
    let mut held = vec![false; nodes.len()];
    for node in nodes {
        for child in &node.children {
            held[*child] = true;
        }
    }
    Ok((0..nodes.len()).filter(|index| !held[*index]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENC_V: &[u8] = &[
        161, 218, 90, 90, 0, 84, 3, 255, 255, 255, 255, 255, 0, 127, 126, 127, 126, 127, 126, 127,
        0, 254, 0, 16, 1, 255, 255, 0, 84, 3, 127, 126, 127, 1, 3, 0, 0, 1, 127, 0, 16, 2, 127, 2,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1,
    ];
    const ENC_I: &[u8] = &[
        225, 240, 16, 240, 16, 254, 255, 255, 255, 8, 98, 6, 38, 3, 99, 2, 0, 118, 135, 86, 103,
        120, 169, 134, 101, 137, 104, 152, 1, 105, 0, 0,
    ];
    const POSITIONS: [[f32; 3]; 10] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.5, 0.25, 0.75],
        [-1.0, 2.0, 3.0],
    ];
    const INDICES: [u32; 24] = [
        0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7, 8, 9, 0, 3, 4, 8, 1, 9, 5, 2, 6, 9,
    ];

    fn container(document: &serde_json::Value, bin: &[u8]) -> Vec<u8> {
        let mut json = serde_json::to_vec(document).unwrap();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let mut chunk = bin.to_vec();
        while !chunk.len().is_multiple_of(4) {
            chunk.push(0);
        }
        let total = 12 + 8 + json.len() + 8 + chunk.len();
        let mut held = Vec::with_capacity(total);
        held.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
        held.extend_from_slice(&2u32.to_le_bytes());
        held.extend_from_slice(&(total as u32).to_le_bytes());
        held.extend_from_slice(&(json.len() as u32).to_le_bytes());
        held.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        held.extend_from_slice(&json);
        held.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
        held.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        held.extend_from_slice(&chunk);
        held
    }

    fn compressed(position_bytes: usize) -> Vec<u8> {
        let mut bin = ENC_V.to_vec();
        bin.extend_from_slice(ENC_I);
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["EXT_meshopt_compression"],
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
            "buffers": [
                {"byteLength": bin.len()},
                {"byteLength": 1048576, "extensions": {"EXT_meshopt_compression": {"fallback": true}}}
            ],
            "bufferViews": [
                {"buffer": 1, "byteOffset": 0, "byteLength": position_bytes,
                 "extensions": {"EXT_meshopt_compression": {
                     "buffer": 0, "byteOffset": 0, "byteLength": ENC_V.len(),
                     "byteStride": 12, "count": 10, "mode": "ATTRIBUTES"}}},
                {"buffer": 1, "byteOffset": 120, "byteLength": 48,
                 "extensions": {"EXT_meshopt_compression": {
                     "buffer": 0, "byteOffset": ENC_V.len(), "byteLength": ENC_I.len(),
                     "byteStride": 2, "count": 24, "mode": "TRIANGLES"}}}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 10, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5123, "count": 24, "type": "SCALAR"}
            ]
        });
        container(&document, &bin)
    }

    #[test]
    fn compressed_model_loads() {
        let bytes = compressed(120);
        let model = Model::open(&bytes, Path::new("compressed.glb"), &crate::blobs::Files).unwrap();
        let primitive = &model.meshes[0].primitives[0];
        assert_eq!(primitive.indices.len(), INDICES.len());
        assert_eq!(primitive.vertices.len(), INDICES.len());
        for (slot, vertex) in primitive.vertices.iter().enumerate() {
            assert_eq!(vertex.position, POSITIONS[INDICES[slot] as usize]);
            assert_eq!(primitive.indices[slot], slot as u32);
        }
    }

    #[test]
    fn compressed_view_of_the_wrong_length_fails() {
        let bytes = compressed(119);
        assert!(Model::open(&bytes, Path::new("compressed.glb"), &crate::blobs::Files).is_err());
    }

    fn bare(document: serde_json::Value) -> Vec<u8> {
        container(&document, &[])
    }

    #[test]
    fn basisu_sources_gltf_textures() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_texture_basisu"],
            "images": [{"uri": "a.ktx2"}],
            "textures": [{"extensions": {"KHR_texture_basisu": {"source": 0}}}],
        }));
        let model = Model::open(&bytes, Path::new("basisu.glb"), &crate::blobs::Files).unwrap();
        assert_eq!(model.textures[0].image(), Some(0));
        let broken = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_texture_basisu"],
            "images": [{"uri": "a.ktx2"}],
            "textures": [{"extensions": {"KHR_texture_basisu": {"source": 1}}}],
        }));
        assert!(Model::open(&broken, Path::new("basisu.glb"), &crate::blobs::Files).is_err());
    }

    #[test]
    fn cancelled_model_stops_before_parsing() {
        let cancel = Cancel::new();
        cancel.cancel();
        let bytes = compressed(120);
        let error = Model::open_with(
            &bytes,
            Path::new("compressed.glb"),
            &crate::blobs::Files,
            &cancel,
        )
        .err()
        .unwrap();
        assert!(error.contains("stops"), "{error}");
    }

    #[test]
    fn optional_unknown_extension_loads() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["EXT_totally_unknown_optional"]
        }));
        let model = Model::open(&bytes, Path::new("bare.glb"), &crate::blobs::Files).unwrap();
        assert!(model.meshes.is_empty());
    }

    #[test]
    fn required_supported_with_unknown_optional_loads() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsRequired": ["EXT_meshopt_compression"],
            "extensionsUsed": ["EXT_totally_unknown_optional", "EXT_meshopt_compression"]
        }));
        assert!(Model::open(&bytes, Path::new("bare.glb"), &crate::blobs::Files).is_ok());
    }

    #[test]
    fn required_unknown_extension_fails() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsRequired": ["EXT_totally_unknown_optional"]
        }));
        let error = Model::open(&bytes, Path::new("bare.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("requires the extension EXT_totally_unknown_optional"));
    }

    #[test]
    fn truncated_container_fails() {
        let mut bytes = compressed(120);
        bytes.pop();
        assert!(Model::open(&bytes, Path::new("compressed.glb"), &crate::blobs::Files).is_err());
        assert!(
            Model::open(
                &[0x67, 0x6C, 0x54, 0x46],
                Path::new("short.glb"),
                &crate::blobs::Files
            )
            .is_err()
        );
    }

    #[test]
    fn extended_materials_parse() {
        let png = dome_image::encode(1, 1, &[255, 255, 255, 255]);
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": [
                "KHR_materials_specular",
                "KHR_materials_clearcoat",
                "KHR_materials_sheen",
                "KHR_materials_anisotropy",
                "KHR_materials_transmission",
                "KHR_materials_volume",
                "KHR_materials_iridescence",
                "KHR_materials_ior"
            ],
            "buffers": [{"byteLength": png.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": png.len()}],
            "images": [{"bufferView": 0}],
            "textures": [{"source": 0}],
            "materials": [{
                "extensions": {
                    "KHR_materials_specular": {
                        "specularFactor": 0.5,
                        "specularColorFactor": [1.2, 0.6, 0.3],
                        "specularColorTexture": {"index": 0},
                        "dielectricFactor": 0.5,
                        "specularTexture": {"index": 0}
                    },
                    "KHR_materials_clearcoat": {
                        "clearcoatFactor": 0.8,
                        "clearcoatRoughnessFactor": 0.3,
                        "clearcoatTexture": {"index": 0},
                        "clearcoatNormalTexture": {"index": 0, "scale": 2.0}
                    },
                    "KHR_materials_sheen": {
                        "sheenColorFactor": [0.9, 0.8, 0.7],
                        "sheenRoughnessFactor": 0.4,
                        "sheenColorTexture": {"index": 0}
                    },
                    "KHR_materials_anisotropy": {
                        "anisotropyStrength": 0.6,
                        "anisotropyRotation": 1.5,
                        "anisotropyTexture": {"index": 0}
                    },
                    "KHR_materials_ior": {"ior": 1.33},
                    "KHR_materials_transmission": {
                        "transmissionFactor": 0.9,
                        "transmissionTexture": {"index": 0}
                    },
                    "KHR_materials_volume": {
                        "thicknessFactor": 0.25,
                        "thicknessTexture": {"index": 0},
                        "attenuationDistance": 0.5,
                        "attenuationColor": [0.2, 0.5, 0.8]
                    },
                    "KHR_materials_iridescence": {
                        "iridescenceFactor": 0.9,
                        "iridescenceTexture": {"index": 0},
                        "iridescenceIor": 1.6,
                        "iridescenceThicknessMinimum": 200.0,
                        "iridescenceThicknessMaximum": 800.0,
                        "iridescenceThicknessTexture": {"index": 0}
                    }
                }
            }]
        });
        let bytes = container(&document, &png);
        let model = Model::open(&bytes, Path::new("extended.glb"), &crate::blobs::Files).unwrap();
        let material = &model.materials[0];
        assert!((material.dielectric - 0.01).abs() < 0.001);
        assert_eq!(material.specular, 0.5);
        assert_eq!(material.specular_color.x, 1.2);
        assert_eq!(material.specular_color.y, 0.6);
        assert_eq!(material.specular_color.z, 0.3);
        assert!(
            material
                .texture(dome_material::TextureSlot::SpecularColor)
                .is_some()
        );
        assert!(
            material
                .texture(dome_material::TextureSlot::Specular)
                .is_some()
        );
        assert_eq!(material.clearcoat, 0.8);
        assert_eq!(material.clearcoat_roughness, 0.3);
        assert!(
            material
                .texture(dome_material::TextureSlot::Clearcoat)
                .is_some()
        );
        assert!(
            material
                .texture(dome_material::TextureSlot::ClearcoatNormal)
                .is_some()
        );
        assert_eq!(material.clearcoat_normal_scale, 2.0);
        assert_eq!(material.sheen_color.y, 0.8);
        assert_eq!(material.sheen_roughness, 0.4);
        assert!(
            material
                .texture(dome_material::TextureSlot::SheenColor)
                .is_some()
        );
        assert_eq!(material.anisotropy, 0.6);
        assert_eq!(material.anisotropy_rotation, 1.5);
        assert!(
            material
                .texture(dome_material::TextureSlot::Anisotropy)
                .is_some()
        );
        assert_eq!(material.ior, 1.33);
        assert_eq!(material.transmission, 0.9);
        assert!(
            material
                .texture(dome_material::TextureSlot::Transmission)
                .is_some()
        );
        assert_eq!(material.thickness, 0.25);
        assert!(
            material
                .texture(dome_material::TextureSlot::Thickness)
                .is_some()
        );
        assert_eq!(material.attenuation_distance, 0.5);
        assert_eq!(material.attenuation_color.y, 0.5);
        assert_eq!(material.iridescence, 0.9);
        assert!(
            material
                .texture(dome_material::TextureSlot::Iridescence)
                .is_some()
        );
        assert_eq!(material.iridescence_ior, 1.6);
        assert_eq!(material.iridescence_thickness_minimum, 200.0);
        assert_eq!(material.iridescence_thickness_maximum, 800.0);
        assert!(
            material
                .texture(dome_material::TextureSlot::IridescenceThickness)
                .is_some()
        );
        assert_eq!(
            material
                .slots()
                .iter()
                .filter(|slot| slot.is_some())
                .count(),
            10
        );
    }

    #[test]
    fn vertex_color_and_tangent_parse() {
        let mut bin = Vec::new();
        for chunk in [
            vec![0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            vec![0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0],
            vec![
                1.0f32, 0.5, 0.25, 0.75, 0.0, 1.0, 0.5, 1.0, 0.25, 0.5, 0.75, 1.0,
            ],
            vec![
                1.0f32, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, -1.0,
            ],
        ] {
            for value in chunk {
                bin.extend_from_slice(&value.to_le_bytes());
            }
        }
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {
                "POSITION": 0, "NORMAL": 1, "COLOR_0": 2, "TANGENT": 3
            }}]}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": 36},
                {"buffer": 0, "byteOffset": 72, "byteLength": 48},
                {"buffer": 0, "byteOffset": 120, "byteLength": 48}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC4"},
                {"bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC4"}
            ]
        });
        let bytes = container(&document, &bin);
        let model = Model::open(&bytes, Path::new("colored.glb"), &crate::blobs::Files).unwrap();
        let primitive = &model.meshes[0].primitives[0];
        assert_eq!(primitive.vertices[0].color, [1.0, 0.5, 0.25, 0.75]);
        assert_eq!(primitive.vertices[1].color, [0.0, 1.0, 0.5, 1.0]);
        assert_eq!(primitive.vertices[0].tangent, [1.0, 0.0, 0.0, -1.0]);
        assert_eq!(primitive.vertices[1].tangent, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn texture_transform_parses() {
        use crate::TextureCoordinate;
        let png = dome_image::encode(1, 1, &[255, 255, 255, 255]);
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_texture_transform"],
            "buffers": [{"byteLength": png.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": png.len()}],
            "images": [{"bufferView": 0}],
            "textures": [{"source": 0}],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorTexture": {
                        "index": 0,
                        "extensions": {"KHR_texture_transform": {
                            "offset": [0.25, 0.5],
                            "scale": [2.0, 3.0],
                            "rotation": 0.5,
                            "texCoord": 1
                        }}
                    }
                }
            }]
        });
        let bytes = container(&document, &png);
        let model = Model::open(&bytes, Path::new("placed.glb"), &crate::blobs::Files).unwrap();
        let slot = model.materials[0]
            .texture(dome_material::TextureSlot::BaseColor)
            .unwrap();
        assert_eq!(slot.coordinate, TextureCoordinate::Second);
        assert_eq!(
            (slot.transform.offset.x, slot.transform.offset.y),
            (0.25, 0.5)
        );
        assert_eq!((slot.transform.scale.x, slot.transform.scale.y), (2.0, 3.0));
        assert_eq!(slot.transform.rotation, 0.5);
    }

    #[test]
    fn dispersion_extension_parses() {
        let document = |dispersion: f32| {
            serde_json::json!({
                "asset": {"version": "2.0"},
                "extensionsUsed": ["KHR_materials_dispersion", "KHR_materials_transmission"],
                "scene": 0,
                "scenes": [{"nodes": [0]}],
                "nodes": [{}],
                "materials": [{
                    "extensions": {
                        "KHR_materials_dispersion": {"dispersion": dispersion},
                        "KHR_materials_transmission": {"transmissionFactor": 1.0}
                    }
                }],
                "buffers": [{"byteLength": 4}]
            })
        };
        let bytes = container(&document(0.625), &[0u8; 4]);
        let model = Model::open(&bytes, Path::new("dispersed.glb"), &crate::blobs::Files).unwrap();
        assert_eq!(model.materials[0].dispersion, 0.625);
        assert_eq!(model.materials[0].transmission, 1.0);
        let bytes = container(&document(-0.5), &[0u8; 4]);
        let error = Model::open(&bytes, Path::new("dispersed.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("dispersion"), "{error}");
    }

    #[test]
    fn dispersion_pointer_loads() {
        let mut bin = Vec::new();
        for value in [0.0f32, 1.0, 0.0, 1.5] {
            bin.extend_from_slice(&value.to_le_bytes());
        }
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer", "KHR_materials_dispersion"],
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{}],
            "materials": [{
                "extensions": {"KHR_materials_dispersion": {"dispersion": 0.25}}
            }],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 8},
                {"buffer": 0, "byteOffset": 8, "byteLength": 8}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 1, "componentType": 5126, "count": 2, "type": "SCALAR"}
            ],
            "animations": [{
                "channels": [
                    {"sampler": 0, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/materials/0/extensions/KHR_materials_dispersion/dispersion"}
                    }}}
                ],
                "samplers": [{"input": 0, "output": 1}]
            }]
        });
        let bytes = container(&document, &bin);
        let model = Model::open(&bytes, Path::new("animated.glb"), &crate::blobs::Files).unwrap();
        let channels = &model.animations[0].channels;
        assert_eq!(channels[0].target, ChannelTarget::Material(0));
        assert_eq!(channels[0].property, dome_animation::Property::Dispersion);
        assert_eq!(channels[0].values, vec![0.0, 1.5]);
    }

    #[test]
    fn factor_extension_pointers_load() {
        let mut bin = Vec::new();
        let mut views = Vec::new();
        let mut accessors = Vec::new();
        let mut push = |values: &[f32], kind: &str| {
            let offset = bin.len() as u32;
            for value in values {
                bin.extend_from_slice(&value.to_le_bytes());
            }
            views.push(serde_json::json!({
                "buffer": 0, "byteOffset": offset, "byteLength": values.len() * 4
            }));
            accessors.push(serde_json::json!({
                "bufferView": views.len() - 1, "componentType": 5126,
                "count": if kind == "VEC3" { values.len() / 3 } else { values.len() },
                "type": kind
            }));
        };
        push(&[0.0, 1.0], "SCALAR");
        push(&[0.0, 0.0, 0.0, 1.0, 0.6, 0.3], "VEC3");
        push(&[0.0, 0.5], "SCALAR");
        push(&[0.0, 1.0], "SCALAR");
        push(&[0.2, 0.8], "SCALAR");
        push(&[0.0, 1.0], "SCALAR");
        let pointers = [
            "/materials/0/extensions/KHR_materials_sheen/sheenColorFactor",
            "/materials/0/extensions/KHR_materials_sheen/sheenRoughnessFactor",
            "/materials/0/extensions/KHR_materials_clearcoat/clearcoatFactor",
            "/materials/0/extensions/KHR_materials_clearcoat/clearcoatRoughnessFactor",
            "/materials/0/extensions/KHR_materials_iridescence/iridescenceFactor",
        ];
        let channels: Vec<_> = pointers
            .iter()
            .enumerate()
            .map(|(at, pointer)| {
                serde_json::json!({
                    "sampler": at, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": pointer}
                    }}
                })
            })
            .collect();
        let samplers: Vec<_> = (0..5)
            .map(|at| serde_json::json!({"input": 0, "output": at + 1}))
            .collect();
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer", "KHR_materials_sheen", "KHR_materials_clearcoat", "KHR_materials_iridescence"],
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{}],
            "materials": [{}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": views,
            "accessors": accessors,
            "animations": [{"channels": channels, "samplers": samplers}]
        });
        let bytes = container(&document, &bin);
        let model = Model::open(&bytes, Path::new("animated.glb"), &crate::blobs::Files).unwrap();
        let channels = &model.animations[0].channels;
        let expected = [
            dome_animation::Property::SheenColor,
            dome_animation::Property::SheenRoughness,
            dome_animation::Property::Clearcoat,
            dome_animation::Property::ClearcoatRoughness,
            dome_animation::Property::Iridescence,
        ];
        for (channel, property) in channels.iter().zip(expected) {
            assert_eq!(channel.target, ChannelTarget::Material(0));
            assert_eq!(channel.property, property);
        }
        assert_eq!(channels[0].values, vec![0.0, 0.0, 0.0, 1.0, 0.6, 0.3]);
    }

    #[test]
    fn remaining_factor_pointers_load() {
        fn document(ior_values: &[f32]) -> Vec<u8> {
            let mut bin = Vec::new();
            let mut views = Vec::new();
            let mut accessors = Vec::new();
            let mut push = |values: &[f32], kind: &str| {
                let offset = bin.len() as u32;
                for value in values {
                    bin.extend_from_slice(&value.to_le_bytes());
                }
                views.push(serde_json::json!({
                    "buffer": 0, "byteOffset": offset, "byteLength": values.len() * 4
                }));
                accessors.push(serde_json::json!({
                    "bufferView": views.len() - 1, "componentType": 5126,
                    "count": if kind == "VEC3" { values.len() / 3 } else { values.len() },
                    "type": kind
                }));
            };
            push(&[0.0, 1.0], "SCALAR");
            push(ior_values, "SCALAR");
            push(&[1.1, 1.9], "SCALAR");
            push(&[50.0, 120.0], "SCALAR");
            push(&[200.0, 500.0], "SCALAR");
            push(&[0.2, 0.9], "SCALAR");
            push(&[0.3, 1.0], "SCALAR");
            push(&[0.1, 0.2, 0.3, 0.9, 0.8, 0.7], "VEC3");
            push(&[0.5, 2.5], "SCALAR");
            push(&[0.0, 1.5], "SCALAR");
            push(&[1.0, 1.0, 1.0, 2.0, 0.2, 0.2], "VEC3");
            let pointers = [
                "/materials/0/extensions/KHR_materials_ior/ior",
                "/materials/0/extensions/KHR_materials_iridescence/iridescenceIor",
                "/materials/0/extensions/KHR_materials_iridescence/iridescenceThicknessMinimum",
                "/materials/0/extensions/KHR_materials_iridescence/iridescenceThicknessMaximum",
                "/materials/0/extensions/KHR_materials_transmission/transmissionFactor",
                "/materials/0/extensions/KHR_materials_specular/specularFactor",
                "/materials/0/extensions/KHR_materials_volume/attenuationColor",
                "/materials/0/extensions/KHR_materials_volume/attenuationDistance",
                "/materials/0/extensions/KHR_materials_volume/thicknessFactor",
                "/materials/0/extensions/KHR_materials_specular/specularColorFactor",
            ];
            let channels: Vec<_> = pointers
                .iter()
                .enumerate()
                .map(|(at, pointer)| {
                    serde_json::json!({
                        "sampler": at, "target": {"extensions": {
                            "KHR_animation_pointer": {"pointer": pointer}
                        }}
                    })
                })
                .collect();
            let samplers: Vec<_> = (0..10)
                .map(|at| serde_json::json!({"input": 0, "output": at + 1}))
                .collect();
            let document = serde_json::json!({
                "asset": {"version": "2.0"},
                "extensionsUsed": ["KHR_animation_pointer", "KHR_materials_ior", "KHR_materials_iridescence", "KHR_materials_transmission", "KHR_materials_specular", "KHR_materials_volume"],
                "scene": 0,
                "scenes": [{"nodes": [0]}],
                "nodes": [{}],
                "materials": [{}],
                "buffers": [{"byteLength": bin.len()}],
                "bufferViews": views,
                "accessors": accessors,
                "animations": [{"channels": channels, "samplers": samplers}]
            });
            container(&document, &bin)
        }
        let bytes = document(&[1.2, 1.8]);
        let model = Model::open(&bytes, Path::new("animated.glb"), &crate::blobs::Files).unwrap();
        let channels = &model.animations[0].channels;
        let expected = [
            dome_animation::Property::Ior,
            dome_animation::Property::IridescenceIor,
            dome_animation::Property::IridescenceThicknessMinimum,
            dome_animation::Property::IridescenceThicknessMaximum,
            dome_animation::Property::Transmission,
            dome_animation::Property::Specular,
            dome_animation::Property::AttenuationColor,
            dome_animation::Property::AttenuationDistance,
            dome_animation::Property::Thickness,
            dome_animation::Property::SpecularColor,
        ];
        for (channel, property) in channels.iter().zip(expected) {
            assert_eq!(channel.target, ChannelTarget::Material(0));
            assert_eq!(channel.property, property);
        }
        assert_eq!(channels[0].values, vec![1.2, 1.8]);
        assert_eq!(channels[6].values, vec![0.1, 0.2, 0.3, 0.9, 0.8, 0.7]);
        assert_eq!(channels[9].values, vec![1.0, 1.0, 1.0, 2.0, 0.2, 0.2]);
        let below = document(&[0.5, 1.8]);
        let error = Model::open(&below, Path::new("animated.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("ior"), "{error}");
    }

    #[test]
    fn punctual_lights_parse() {
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_lights_punctual"],
            "extensions": {"KHR_lights_punctual": {"lights": [
                {"type": "point", "color": [1.0, 0.5, 0.25], "intensity": 2.0}
            ]}},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"extensions": {"KHR_lights_punctual": {"light": 0}}}]
        });
        let bytes = bare(document);
        let model = Model::open(&bytes, Path::new("lit.glb"), &crate::blobs::Files).unwrap();
        assert_eq!(model.lights.len(), 1);
        assert_eq!(model.lights[0].kind, LightKind::Point);
        assert_eq!(model.lights[0].intensity, 2.0);
        assert_eq!(model.nodes[0].light, Some(0));
    }

    #[test]
    fn perspective_camera_loads() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"camera": 0}],
            "cameras": [{"type": "perspective", "perspective": {
                "yfov": 0.9, "znear": 0.1, "zfar": 100.0, "aspectRatio": 1.5
            }}]
        }));
        let model = Model::open(&bytes, Path::new("camera.glb"), &crate::blobs::Files).unwrap();
        assert_eq!(model.nodes[0].camera, Some(0));
        assert_eq!(
            model.cameras[0],
            Camera::Perspective {
                yfov: 0.9,
                aspect_ratio: Some(1.5),
                znear: 0.1,
                zfar: Some(100.0),
            }
        );
    }

    #[test]
    fn roots_union_all_scenes() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0, 1]}, {"nodes": [1, 2]}],
            "nodes": [{}, {}, {}]
        }));
        let model = Model::open(&bytes, Path::new("scenes.glb"), &crate::blobs::Files).unwrap();
        assert_eq!(model.roots, [0, 1, 2]);
    }

    #[test]
    fn bad_scene_references_fail() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 5,
            "scenes": [{"nodes": [0]}],
            "nodes": [{}]
        }));
        let error = Model::open(&bytes, Path::new("scenes.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("holds no scene 5"), "{error}");
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "scenes": [{"nodes": [0]}, {"nodes": [9]}],
            "nodes": [{}]
        }));
        let error = Model::open(&bytes, Path::new("scenes.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(
            error.contains("scene 1 of the model names the node 9"),
            "{error}"
        );
    }

    #[test]
    fn dangling_camera_reference_fails() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"camera": 3}],
            "cameras": []
        }));
        let error = Model::open(&bytes, Path::new("camera.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("names the camera 3"), "{error}");
    }

    fn animated(pointer: &str) -> Vec<u8> {
        let mut bin = Vec::new();
        for value in [0.0f32, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
            bin.extend_from_slice(&value.to_le_bytes());
        }
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer"],
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 8},
                {"buffer": 0, "byteOffset": 8, "byteLength": 24}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 1, "componentType": 5126, "count": 2, "type": "VEC3"}
            ],
            "animations": [{
                "channels": [{"sampler": 0, "target": {"extensions": {
                    "KHR_animation_pointer": {"pointer": pointer}
                }}}],
                "samplers": [{"input": 0, "output": 1}]
            }]
        });
        container(&document, &bin)
    }

    #[test]
    fn animation_pointer_loads() {
        let bytes = animated("/nodes/0/translation");
        let model = Model::open(&bytes, Path::new("animated.glb"), &crate::blobs::Files).unwrap();
        assert_eq!(
            model.animations[0].channels[0].target,
            ChannelTarget::Node(0)
        );
        assert_eq!(
            model.animations[0].channels[0].property,
            dome_animation::Property::Translation
        );
    }

    #[test]
    fn unsupported_pointer_fails() {
        let bytes = animated("/materials/0/alphaCutoff");
        let error = Model::open(&bytes, Path::new("animated.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("/materials/0/alphaCutoff"), "{error}");
    }

    #[test]
    fn material_and_light_pointers_load() {
        let mut bin = Vec::new();
        for value in [
            0.0f32, 1.0, 0.0, 0.0, 0.0, 1.0, 0.5, 0.25, 0.5, 2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ] {
            bin.extend_from_slice(&value.to_le_bytes());
        }
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer", "KHR_lights_punctual"],
            "extensions": {"KHR_lights_punctual": {"lights": [{"type": "point", "intensity": 1.0}]}},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"extensions": {"KHR_lights_punctual": {"light": 0}}}],
            "materials": [{}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 8},
                {"buffer": 0, "byteOffset": 8, "byteLength": 24},
                {"buffer": 0, "byteOffset": 32, "byteLength": 8},
                {"buffer": 0, "byteOffset": 40, "byteLength": 24}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 1, "componentType": 5126, "count": 2, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 3, "componentType": 5126, "count": 2, "type": "VEC3"}
            ],
            "animations": [{
                "channels": [
                    {"sampler": 0, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/materials/0/emissiveFactor"}
                    }}},
                    {"sampler": 1, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/lights/0/intensity"}
                    }}},
                    {"sampler": 2, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/lights/0/color"}
                    }}}
                ],
                "samplers": [
                    {"input": 0, "output": 1},
                    {"input": 0, "output": 2},
                    {"input": 0, "output": 3}
                ]
            }]
        });
        let bytes = container(&document, &bin);
        let model = Model::open(&bytes, Path::new("animated.glb"), &crate::blobs::Files).unwrap();
        let channels = &model.animations[0].channels;
        assert_eq!(channels[0].target, ChannelTarget::Material(0));
        assert_eq!(channels[0].property, dome_animation::Property::Emissive);
        assert_eq!(channels[0].values, vec![0.0, 0.0, 0.0, 1.0, 0.5, 0.25]);
        assert_eq!(channels[1].target, ChannelTarget::Light(0));
        assert_eq!(channels[1].property, dome_animation::Property::Intensity);
        assert_eq!(channels[1].values, vec![0.5, 2.0]);
        assert_eq!(channels[2].target, ChannelTarget::Light(0));
        assert_eq!(channels[2].property, dome_animation::Property::Color);
        assert_eq!(channels[2].values, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn light_range_and_cone_pointers_load() {
        fn decay_bytes(light: serde_json::Value, pointer: &str, values: [f32; 2]) -> Vec<u8> {
            let mut bin = Vec::new();
            for value in [0.0f32, 1.0, values[0], values[1]] {
                bin.extend_from_slice(&value.to_le_bytes());
            }
            let document = serde_json::json!({
                "asset": {"version": "2.0"},
                "extensionsUsed": ["KHR_animation_pointer", "KHR_lights_punctual"],
                "extensions": {"KHR_lights_punctual": {"lights": [light]}},
                "scene": 0,
                "scenes": [{"nodes": [0]}],
                "nodes": [{"extensions": {"KHR_lights_punctual": {"light": 0}}}],
                "buffers": [{"byteLength": bin.len()}],
                "bufferViews": [
                    {"buffer": 0, "byteOffset": 0, "byteLength": 8},
                    {"buffer": 0, "byteOffset": 8, "byteLength": 8}
                ],
                "accessors": [
                    {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
                    {"bufferView": 1, "componentType": 5126, "count": 2, "type": "SCALAR"}
                ],
                "animations": [{
                    "channels": [
                        {"sampler": 0, "target": {"extensions": {
                            "KHR_animation_pointer": {"pointer": pointer}
                        }}}
                    ],
                    "samplers": [{"input": 0, "output": 1}]
                }]
            });
            container(&document, &bin)
        }
        let spot = serde_json::json!({
            "type": "spot", "intensity": 1.0, "range": 5.0,
            "spot": {"innerConeAngle": 0.2, "outerConeAngle": 0.9}
        });
        let open = |light: serde_json::Value, pointer: &str, values: [f32; 2]| {
            Model::open(
                &decay_bytes(light, pointer, values),
                Path::new("animated.glb"),
                &crate::blobs::Files,
            )
        };
        let model = open(spot.clone(), "/lights/0/range", [12.0, 3.0]).unwrap();
        assert_eq!(
            model.animations[0].channels[0].target,
            ChannelTarget::Light(0)
        );
        assert_eq!(
            model.animations[0].channels[0].property,
            dome_animation::Property::Range
        );
        assert_eq!(model.animations[0].channels[0].values, vec![12.0, 3.0]);
        let model = open(spot.clone(), "/lights/0/innerConeAngle", [0.1, 0.85]).unwrap();
        assert_eq!(
            model.animations[0].channels[0].property,
            dome_animation::Property::SpotInner
        );
        let model = open(spot.clone(), "/lights/0/outerConeAngle", [0.5, 1.2]).unwrap();
        assert_eq!(
            model.animations[0].channels[0].property,
            dome_animation::Property::SpotOuter
        );
        let point = serde_json::json!({"type": "point", "intensity": 1.0});
        let error = open(point, "/lights/0/innerConeAngle", [0.1, 0.2])
            .err()
            .unwrap();
        assert!(error.contains("innerConeAngle"), "{error}");
        let directional = serde_json::json!({"type": "directional", "intensity": 1.0});
        let error = open(directional, "/lights/0/range", [3.0, 5.0])
            .err()
            .unwrap();
        assert!(error.contains("range"), "{error}");
        let error = open(spot, "/lights/0/range", [0.0, 5.0]).err().unwrap();
        assert!(error.contains("range"), "{error}");
    }

    #[test]
    fn spot_cone_pairs_validate() {
        fn cone_doc(
            inner_angle: f32,
            outer_angle: f32,
            tracks: &[(&str, &str, Vec<f32>)],
        ) -> Vec<u8> {
            let mut bin = Vec::new();
            for value in [0.0f32, 1.0] {
                bin.extend_from_slice(&value.to_le_bytes());
            }
            let mut views =
                vec![serde_json::json!({"buffer": 0, "byteOffset": 0, "byteLength": 8})];
            let mut accessors = vec![
                serde_json::json!({"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"}),
            ];
            let mut channels = Vec::new();
            let mut samplers = Vec::new();
            for (at, (pointer, interpolation, values)) in tracks.iter().enumerate() {
                let offset = bin.len() as u32;
                for value in values {
                    bin.extend_from_slice(&value.to_le_bytes());
                }
                views.push(serde_json::json!({
                    "buffer": 0, "byteOffset": offset, "byteLength": values.len() * 4
                }));
                accessors.push(serde_json::json!({
                    "bufferView": at + 1, "componentType": 5126, "count": values.len(), "type": "SCALAR"
                }));
                channels.push(serde_json::json!({
                    "sampler": at, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": pointer}
                    }}
                }));
                samplers.push(serde_json::json!({
                    "input": 0, "output": at + 1, "interpolation": interpolation
                }));
            }
            let document = serde_json::json!({
                "asset": {"version": "2.0"},
                "extensionsUsed": ["KHR_animation_pointer", "KHR_lights_punctual"],
                "extensions": {"KHR_lights_punctual": {"lights": [{
                    "type": "spot", "intensity": 1.0, "range": 5.0,
                    "spot": {"innerConeAngle": inner_angle, "outerConeAngle": outer_angle}
                }]}},
                "scene": 0,
                "scenes": [{"nodes": [0]}],
                "nodes": [{"extensions": {"KHR_lights_punctual": {"light": 0}}}],
                "buffers": [{"byteLength": bin.len()}],
                "bufferViews": views,
                "accessors": accessors,
                "animations": [{"channels": channels, "samplers": samplers}]
            });
            container(&document, &bin)
        }
        let open =
            |bytes: &[u8]| Model::open(bytes, Path::new("animated.glb"), &crate::blobs::Files);
        let valid = cone_doc(
            0.2,
            0.9,
            &[
                ("/lights/0/innerConeAngle", "LINEAR", vec![0.05, 0.8]),
                ("/lights/0/outerConeAngle", "LINEAR", vec![0.25, 1.1]),
            ],
        );
        assert!(open(&valid).is_ok());
        let crossing = cone_doc(
            0.2,
            0.9,
            &[
                ("/lights/0/innerConeAngle", "LINEAR", vec![0.1, 1.0]),
                ("/lights/0/outerConeAngle", "LINEAR", vec![0.9, 0.2]),
            ],
        );
        let error = open(&crossing).err().expect("crossing cones fail");
        assert!(error.contains("past the outer"), "{error}");
        let single_inner = cone_doc(
            0.2,
            0.9,
            &[("/lights/0/innerConeAngle", "LINEAR", vec![0.1, 1.2])],
        );
        assert!(
            open(&single_inner)
                .err()
                .expect("inner past authored outer fails")
                .contains("past the outer")
        );
        let single_outer = cone_doc(
            0.2,
            0.9,
            &[("/lights/0/outerConeAngle", "LINEAR", vec![0.5, 0.1])],
        );
        assert!(
            open(&single_outer)
                .err()
                .expect("outer below authored inner fails")
                .contains("past the outer")
        );
        let cubic = cone_doc(
            0.05,
            0.5,
            &[(
                "/lights/0/innerConeAngle",
                "CUBICSPLINE",
                vec![0.0, 0.1, 10.0, -10.0, 0.1, 0.0],
            )],
        );
        assert!(
            open(&cubic)
                .err()
                .expect("cubic overshoot past the outer fails")
                .contains("past the outer")
        );
        let hard_edge = cone_doc(
            0.5,
            0.5,
            &[
                ("/lights/0/innerConeAngle", "LINEAR", vec![0.5, 0.5]),
                ("/lights/0/outerConeAngle", "LINEAR", vec![0.5, 0.5]),
            ],
        );
        assert!(open(&hard_edge).is_ok());
        let within_tolerance = cone_doc(
            0.5,
            0.5,
            &[
                ("/lights/0/innerConeAngle", "LINEAR", vec![0.5, 0.500_005]),
                ("/lights/0/outerConeAngle", "LINEAR", vec![0.5, 0.5]),
            ],
        );
        assert!(open(&within_tolerance).is_ok());
        let beyond_tolerance = cone_doc(
            0.5,
            0.5,
            &[
                ("/lights/0/innerConeAngle", "LINEAR", vec![0.5, 0.500_1]),
                ("/lights/0/outerConeAngle", "LINEAR", vec![0.5, 0.5]),
            ],
        );
        assert!(
            open(&beyond_tolerance)
                .err()
                .expect("crossing past tolerance fails")
                .contains("past the outer")
        );
    }

    #[test]
    fn spot_cone_tolerance_covers_measured_noise() {
        struct Rng(u64);

        impl Rng {
            fn next(&mut self) -> f32 {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                (self.0 >> 40) as f32 / (1u64 << 24) as f32
            }

            fn range(&mut self, lo: f32, hi: f32) -> f32 {
                lo + (hi - lo) * self.next()
            }
        }

        fn slot(interpolation: Interpolation, key: usize, part: usize) -> usize {
            match interpolation {
                Interpolation::CubicSpline => key * 3 + part,
                _ => key,
            }
        }

        fn eval(times: &[f64], values: &[f64], interpolation: Interpolation, time: f64) -> f64 {
            let keys = times.len();
            if time <= times[0] {
                return values[slot(interpolation, 0, 1)];
            }
            if time >= times[keys - 1] {
                return values[slot(interpolation, keys - 1, 1)];
            }
            let next = times.partition_point(|held| *held <= time);
            let (first, second) = (next - 1, next);
            let span = times[second] - times[first];
            let phase = (time - times[first]) / span;
            let v0 = values[slot(interpolation, first, 1)];
            match interpolation {
                Interpolation::Step => v0,
                Interpolation::Linear => v0 + (values[slot(interpolation, second, 1)] - v0) * phase,
                Interpolation::CubicSpline => {
                    let m0 = values[slot(interpolation, first, 2)];
                    let v1 = values[slot(interpolation, second, 1)];
                    let m1 = values[slot(interpolation, second, 0)];
                    let t = phase;
                    let t2 = t * t;
                    let t3 = t2 * t;
                    (2.0 * t3 - 3.0 * t2 + 1.0) * v0
                        + (t3 - 2.0 * t2 + t) * span * m0
                        + (-2.0 * t3 + 3.0 * t2) * v1
                        + (t3 - t2) * span * m1
                }
            }
        }

        fn derivative(
            times: &[f64],
            values: &[f64],
            interpolation: Interpolation,
            time: f64,
        ) -> f64 {
            let keys = times.len();
            if time <= times[0] || time >= times[keys - 1] {
                return 0.0;
            }
            let next = times.partition_point(|held| *held <= time);
            let (first, second) = (next - 1, next);
            let span = times[second] - times[first];
            let phase = (time - times[first]) / span;
            let v0 = values[slot(interpolation, first, 1)];
            match interpolation {
                Interpolation::Step => 0.0,
                Interpolation::Linear => (values[slot(interpolation, second, 1)] - v0) / span,
                Interpolation::CubicSpline => {
                    let m0 = values[slot(interpolation, first, 2)];
                    let v1 = values[slot(interpolation, second, 1)];
                    let m1 = values[slot(interpolation, second, 0)];
                    let t = phase;
                    ((6.0 * t * t - 6.0 * t) * v0
                        + (3.0 * t * t - 4.0 * t + 1.0) * span * m0
                        + (-6.0 * t * t + 6.0 * t) * v1
                        + (3.0 * t * t - 2.0 * t) * span * m1)
                        / span
                }
            }
        }

        fn track_values(rng: &mut Rng, interpolation: Interpolation, values: &[f32]) -> Vec<f32> {
            match interpolation {
                Interpolation::CubicSpline => {
                    let mut out = Vec::new();
                    for value in values {
                        out.push(rng.range(-2.0, 2.0));
                        out.push(*value);
                        out.push(rng.range(-2.0, 2.0));
                    }
                    out
                }
                _ => values.to_vec(),
            }
        }

        fn margin(rng: &mut Rng, cap: f32) -> f32 {
            let roll = rng.next();
            let gap = if roll < 0.3 {
                rng.range(0.0, 0.002)
            } else {
                rng.range(0.002, 0.5)
            };
            gap.min(cap.max(0.0))
        }

        fn first_value(interpolation: Interpolation, values: &[f32]) -> f32 {
            match interpolation {
                Interpolation::CubicSpline => values[1],
                _ => values[0],
            }
        }

        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let kinds = [
            Interpolation::Linear,
            Interpolation::CubicSpline,
            Interpolation::Step,
        ];
        let mut worst_engine_gap = f32::MAX;
        let mut worst_shortfall = 0.0f32;
        let mut kept = 0u32;
        let mut skipped = 0u32;
        let mut false_rejects = 0u32;
        let mut combos = [[0u32; 3]; 3];
        let mut kept_constant_inner = 0u32;
        let mut kept_constant_outer = 0u32;
        for seed in 0..1800u32 {
            let constant_side = seed % 3 == 2;
            let inner_constant = constant_side && (seed / 3) % 2 == 0;
            let outer_constant = constant_side && (seed / 3) % 2 == 1;
            let inner_interp = kinds[(seed % 3) as usize];
            let outer_interp = kinds[((seed / 3) % 3) as usize];
            let inner_keys = 2 + (seed % 3) as usize;
            let outer_keys = 2 + ((seed / 9) % 3) as usize;
            let mut inner_times = vec![0.0f32];
            for _ in 1..inner_keys {
                inner_times.push(inner_times.last().unwrap() + rng.range(0.3, 2.0));
            }
            let mut outer_times = vec![rng.range(0.0, 0.4)];
            for _ in 1..outer_keys {
                outer_times.push(outer_times.last().unwrap() + rng.range(0.3, 2.0));
            }
            let (channels, lights, true_min, engine) = if inner_constant {
                let authored_inner = rng.range(0.05, 1.0);
                let outer_key_values: Vec<f32> = (0..outer_keys)
                    .map(|_| authored_inner + margin(&mut rng, 1.5 - authored_inner))
                    .collect();
                let outer_vals = track_values(&mut rng, outer_interp, &outer_key_values);
                let outer_times64: Vec<f64> = outer_times.iter().map(|v| f64::from(*v)).collect();
                let outer_vals64: Vec<f64> = outer_vals.iter().map(|v| f64::from(*v)).collect();
                let end = *outer_times64.last().unwrap();
                let mut smallest = f64::MAX;
                for step in 0..=800u32 {
                    let time = end * step as f64 / 800.0;
                    let gap = eval(&outer_times64, &outer_vals64, outer_interp, time)
                        - f64::from(authored_inner);
                    if gap < smallest {
                        smallest = gap;
                    }
                }
                let channels = vec![Channel {
                    target: ChannelTarget::Light(0),
                    property: Property::SpotOuter,
                    interpolation: outer_interp,
                    times: outer_times.clone(),
                    values: outer_vals,
                }];
                let lights = vec![Light {
                    kind: LightKind::Spot {
                        inner: authored_inner,
                        outer: first_value(outer_interp, &channels[0].values),
                    },
                    color: Vec3::ZERO,
                    intensity: 1.0,
                    range: None,
                }];
                (channels, lights, smallest, true)
            } else if outer_constant {
                let authored_outer = rng.range(0.3, 1.45);
                let inner_key_values: Vec<f32> = (0..inner_keys)
                    .map(|_| authored_outer - margin(&mut rng, authored_outer - 0.01))
                    .collect();
                let inner_vals = track_values(&mut rng, inner_interp, &inner_key_values);
                let inner_times64: Vec<f64> = inner_times.iter().map(|v| f64::from(*v)).collect();
                let inner_vals64: Vec<f64> = inner_vals.iter().map(|v| f64::from(*v)).collect();
                let end = *inner_times64.last().unwrap();
                let mut smallest = f64::MAX;
                for step in 0..=800u32 {
                    let time = end * step as f64 / 800.0;
                    let gap = f64::from(authored_outer)
                        - eval(&inner_times64, &inner_vals64, inner_interp, time);
                    if gap < smallest {
                        smallest = gap;
                    }
                }
                let channels = vec![Channel {
                    target: ChannelTarget::Light(0),
                    property: Property::SpotInner,
                    interpolation: inner_interp,
                    times: inner_times.clone(),
                    values: inner_vals,
                }];
                let lights = vec![Light {
                    kind: LightKind::Spot {
                        inner: first_value(inner_interp, &channels[0].values),
                        outer: authored_outer,
                    },
                    color: Vec3::ZERO,
                    intensity: 1.0,
                    range: None,
                }];
                (channels, lights, smallest, true)
            } else {
                let mut inner_key_values = vec![rng.range(0.05, 0.9)];
                for _ in 1..inner_keys {
                    let next =
                        (inner_key_values.last().unwrap() + rng.range(-0.4, 0.4)).clamp(0.01, 1.1);
                    inner_key_values.push(next);
                }
                let inner_vals = track_values(&mut rng, inner_interp, &inner_key_values);
                let inner_times64: Vec<f64> = inner_times.iter().map(|v| f64::from(*v)).collect();
                let inner_vals64: Vec<f64> = inner_vals.iter().map(|v| f64::from(*v)).collect();
                let mut outer_vals: Vec<f32> = Vec::new();
                for outer_time in &outer_times {
                    let time = f64::from(*outer_time);
                    let base = eval(&inner_times64, &inner_vals64, inner_interp, time);
                    let roll = rng.next();
                    let gap = if roll < 0.3 {
                        rng.range(0.0, 0.002)
                    } else {
                        rng.range(0.002, 0.5)
                    };
                    let outer_value = (base + f64::from(gap)).clamp(base.min(1.5), 1.5) as f32;
                    match outer_interp {
                        Interpolation::CubicSpline => {
                            let slope =
                                derivative(&inner_times64, &inner_vals64, inner_interp, time)
                                    as f32;
                            outer_vals.push(slope + rng.range(-0.3, 0.3));
                            outer_vals.push(outer_value);
                            outer_vals.push(slope + rng.range(-0.3, 0.3));
                        }
                        _ => outer_vals.push(outer_value),
                    }
                }
                let outer_times64: Vec<f64> = outer_times.iter().map(|v| f64::from(*v)).collect();
                let outer_vals64: Vec<f64> = outer_vals.iter().map(|v| f64::from(*v)).collect();
                let end = inner_times64
                    .last()
                    .copied()
                    .unwrap()
                    .max(*outer_times64.last().unwrap());
                let mut smallest = f64::MAX;
                for step in 0..=800u32 {
                    let time = end * step as f64 / 800.0;
                    let gap = eval(&outer_times64, &outer_vals64, outer_interp, time)
                        - eval(&inner_times64, &inner_vals64, inner_interp, time);
                    if gap < smallest {
                        smallest = gap;
                    }
                }
                let channels = vec![
                    Channel {
                        target: ChannelTarget::Light(0),
                        property: Property::SpotInner,
                        interpolation: inner_interp,
                        times: inner_times.clone(),
                        values: inner_vals,
                    },
                    Channel {
                        target: ChannelTarget::Light(0),
                        property: Property::SpotOuter,
                        interpolation: outer_interp,
                        times: outer_times.clone(),
                        values: outer_vals,
                    },
                ];
                let lights = vec![Light {
                    kind: LightKind::Spot {
                        inner: first_value(inner_interp, &channels[0].values),
                        outer: first_value(outer_interp, &channels[1].values),
                    },
                    color: Vec3::ZERO,
                    intensity: 1.0,
                    range: None,
                }];
                (channels, lights, smallest, true)
            };
            let _ = engine;
            if true_min < 0.0 {
                skipped += 1;
                continue;
            }
            kept += 1;
            if inner_constant {
                kept_constant_inner += 1;
            } else if outer_constant {
                kept_constant_outer += 1;
            } else {
                combos[(seed % 3) as usize][((seed / 3) % 3) as usize] += 1;
            }
            if validate_spot_pairs(&channels, &lights, "probe").is_err() {
                false_rejects += 1;
            }
            let inner_channel = channels
                .iter()
                .find(|channel| channel.property == Property::SpotInner);
            let outer_channel = channels
                .iter()
                .find(|channel| channel.property == Property::SpotOuter);
            let inner = cone_track(
                inner_channel,
                Property::SpotInner,
                match lights[0].kind {
                    LightKind::Spot { inner, .. } => inner,
                    _ => unreachable!("a spot light"),
                },
                0,
            )
            .unwrap();
            let outer = cone_track(
                outer_channel,
                Property::SpotOuter,
                match lights[0].kind {
                    LightKind::Spot { outer, .. } => outer,
                    _ => unreachable!("a spot light"),
                },
                0,
            )
            .unwrap();
            let end32 = channels
                .iter()
                .flat_map(|channel| channel.times.last().copied())
                .fold(0.0f32, f32::max);
            let mut engine_min = f32::MAX;
            for step in 0..=800u32 {
                let time = end32 * step as f32 / 800.0;
                let gap = outer.sample(time) - inner.sample(time);
                if gap < engine_min {
                    engine_min = gap;
                }
            }
            if engine_min < worst_engine_gap {
                worst_engine_gap = engine_min;
            }
            let shortfall = (true_min as f32 - engine_min).max(0.0);
            if shortfall > worst_shortfall {
                worst_shortfall = shortfall;
            }
        }
        assert_eq!(kept + skipped, 1800, "every pair is judged or filtered");
        assert!(
            kept >= 900,
            "the distribution samples {kept} legitimate pairs"
        );
        assert_eq!(false_rejects, 0, "no legitimate pair is rejected");
        assert!(
            kept_constant_inner >= 150 && kept_constant_outer >= 150,
            "constant-side pairs {kept_constant_inner}/{kept_constant_outer} are sampled",
        );
        for row in combos.iter().take(2) {
            for kept_combo in row {
                assert!(*kept_combo >= 40, "mixed-type pairs {combos:?} are sampled");
            }
        }
        assert!(
            worst_engine_gap >= -0.000_002,
            "the engine gap never dips past {worst_engine_gap:e}",
        );
        assert!(
            worst_shortfall < 0.000_001,
            "the engine gap tracks the exact gap within {worst_shortfall:e}",
        );
    }

    #[test]
    fn material_extension_pointers_load() {
        let mut bin = Vec::new();
        for value in [
            0.0f32, 1.0, 0.5, 2.5, 1.0, 1.0, 1.0, 1.0, 1.0, 0.2, 0.1, 1.0, 1.0, 0.1, 0.1, 0.85,
        ] {
            bin.extend_from_slice(&value.to_le_bytes());
        }
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["KHR_animation_pointer"],
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{}],
            "materials": [{}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 8},
                {"buffer": 0, "byteOffset": 8, "byteLength": 8},
                {"buffer": 0, "byteOffset": 16, "byteLength": 32},
                {"buffer": 0, "byteOffset": 48, "byteLength": 8},
                {"buffer": 0, "byteOffset": 56, "byteLength": 8}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 1, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 2, "componentType": 5126, "count": 2, "type": "VEC4"},
                {"bufferView": 3, "componentType": 5126, "count": 2, "type": "SCALAR"},
                {"bufferView": 4, "componentType": 5126, "count": 2, "type": "SCALAR"}
            ],
            "animations": [{
                "channels": [
                    {"sampler": 0, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/materials/0/extensions/KHR_materials_emissive_strength/emissiveStrength"}
                    }}},
                    {"sampler": 1, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/baseColorFactor"}
                    }}},
                    {"sampler": 2, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/metallicFactor"}
                    }}},
                    {"sampler": 3, "target": {"extensions": {
                        "KHR_animation_pointer": {"pointer": "/materials/0/pbrMetallicRoughness/roughnessFactor"}
                    }}}
                ],
                "samplers": [
                    {"input": 0, "output": 1},
                    {"input": 0, "output": 2},
                    {"input": 0, "output": 3},
                    {"input": 0, "output": 4}
                ]
            }]
        });
        let bytes = container(&document, &bin);
        let model = Model::open(&bytes, Path::new("animated.glb"), &crate::blobs::Files).unwrap();
        let channels = &model.animations[0].channels;
        assert_eq!(channels[0].target, ChannelTarget::Material(0));
        assert_eq!(
            channels[0].property,
            dome_animation::Property::EmissiveStrength
        );
        assert_eq!(channels[0].values, vec![0.5, 2.5]);
        assert_eq!(channels[1].target, ChannelTarget::Material(0));
        assert_eq!(channels[1].property, dome_animation::Property::BaseColor);
        assert_eq!(
            channels[1].values,
            vec![1.0, 1.0, 1.0, 1.0, 1.0, 0.2, 0.1, 1.0]
        );
        assert_eq!(channels[2].target, ChannelTarget::Material(0));
        assert_eq!(channels[2].property, dome_animation::Property::Metallic);
        assert_eq!(channels[2].values, vec![1.0, 0.1]);
        assert_eq!(channels[3].target, ChannelTarget::Material(0));
        assert_eq!(channels[3].property, dome_animation::Property::Roughness);
        assert_eq!(channels[3].values, vec![0.1, 0.85]);
    }

    #[test]
    fn morph_tangent_deltas_parse() {
        let mut bin = Vec::new();
        for chunk in [
            vec![0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            vec![0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0],
            vec![0.5f32, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.5],
            vec![
                0.25f32, 0.0, 0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 0.0, 0.25, 0.0,
            ],
        ] {
            for value in chunk {
                bin.extend_from_slice(&value.to_le_bytes());
            }
        }
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{
                "attributes": {"POSITION": 0, "NORMAL": 1},
                "targets": [{"POSITION": 2, "TANGENT": 3}]
            }]}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": 36},
                {"buffer": 0, "byteOffset": 72, "byteLength": 36},
                {"buffer": 0, "byteOffset": 108, "byteLength": 48}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC4"}
            ]
        });
        let bytes = container(&document, &bin);
        let model = Model::open(&bytes, Path::new("morphed.glb"), &crate::blobs::Files).unwrap();
        let morph = &model.meshes[0].primitives[0].morphs[0];
        assert_eq!(morph.tangents[0], [0.25, 0.0, 0.0, 0.0]);
        assert_eq!(morph.tangents[2], [0.0, 0.0, 0.25, 0.0]);
        assert!(morph.normals.iter().all(|normal| *normal == [0.0; 3]));
    }

    fn instanced(translations: usize, colors: usize, mesh: bool) -> Vec<u8> {
        let mut bin = Vec::new();
        for value in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&value.to_le_bytes());
        }
        for at in 0..translations {
            for value in [at as f32 * 2.0, 0.0, 0.0] {
                bin.extend_from_slice(&value.to_le_bytes());
            }
        }
        for at in 0..colors {
            for value in [at as f32 * 0.5, 0.25, 1.0, 1.0] {
                bin.extend_from_slice(&value.to_le_bytes());
            }
        }
        let node = if mesh {
            serde_json::json!({"mesh": 0, "extensions": {"EXT_mesh_gpu_instancing": {
                "attributes": {"TRANSLATION": 1, "_COLOR": 2}
            }}})
        } else {
            serde_json::json!({"extensions": {"EXT_mesh_gpu_instancing": {
                "attributes": {"TRANSLATION": 1}
            }}})
        };
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "extensionsUsed": ["EXT_mesh_gpu_instancing"],
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [node],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": translations * 12},
                {"buffer": 0, "byteOffset": 36 + translations * 12, "byteLength": colors * 16}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": translations, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": colors, "type": "VEC4"}
            ]
        });
        container(&document, &bin)
    }

    #[test]
    fn gpu_instances_parse() {
        let bytes = instanced(2, 2, true);
        let model = Model::open(&bytes, Path::new("instanced.glb"), &crate::blobs::Files).unwrap();
        let instances = &model.nodes[0].instances;
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[1].translation, [2.0, 0.0, 0.0]);
        assert_eq!(instances[1].color, [0.5, 0.25, 1.0, 1.0]);
        assert_eq!(instances[0].rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(instances[0].scale, [1.0; 3]);
    }

    #[test]
    fn mismatched_instance_counts_fail() {
        let bytes = instanced(2, 3, true);
        let error = Model::open(&bytes, Path::new("instanced.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("counted 3 where 2 stand"), "{error}");
        let bytes = instanced(1, 1, false);
        let error = Model::open(&bytes, Path::new("instanced.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("node of no mesh"), "{error}");
    }

    #[test]
    fn accessor_past_its_view_fails() {
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "buffers": [{"byteLength": 48}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": 48}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 100, "type": "VEC3"}
            ]
        });
        let bytes = container(&document, &[0u8; 48]);
        let error = Model::open(&bytes, Path::new("wide.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("beyond its buffer view"), "{error}");
    }

    #[test]
    fn sparse_index_past_the_accessor_fails() {
        let mut bin = vec![0u8; 48];
        bin.extend_from_slice(&99u16.to_le_bytes());
        bin.extend_from_slice(&[0u8; 12]);
        let document = serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 48},
                {"buffer": 0, "byteOffset": 48, "byteLength": 2},
                {"buffer": 0, "byteOffset": 50, "byteLength": 12}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3",
                 "sparse": {"count": 1,
                            "indices": {"bufferView": 1, "componentType": 5123},
                            "values": {"bufferView": 2}}}
            ]
        });
        let bytes = container(&document, &bin);
        let error = Model::open(&bytes, Path::new("sparse.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("replacing the element 99"), "{error}");
    }

    #[test]
    fn unreadable_document_fails() {
        assert!(
            Model::open(
                b"not a gltf document",
                Path::new("junk.gltf"),
                &crate::blobs::Files
            )
            .is_err()
        );
    }

    #[test]
    fn wrong_version_fails_despite_optional_extension() {
        let bytes = bare(serde_json::json!({
            "asset": {"version": "1.0"},
            "extensionsUsed": ["EXT_totally_unknown_optional"]
        }));
        let error = Model::open(&bytes, Path::new("bare.glb"), &crate::blobs::Files)
            .err()
            .unwrap();
        assert!(error.contains("holds the glTF version 1.0"));
    }
}

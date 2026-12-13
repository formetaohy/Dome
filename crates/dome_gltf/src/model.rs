use crate::accessor::Store;
use crate::container::Container;
use crate::document::Document;
use crate::image::ImageSource;
use crate::material::{self, Material};
use crate::node::{self, Node};
use crate::texture::Texture;
use crate::vertex::{SkinVertex, Vertex};
use dome_animation::{Interpolation, Property};
use dome_math::{Mat4, Vec3};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const SUPPORTED_EXTENSIONS: [&str; 7] = [
    "KHR_texture_transform",
    "KHR_materials_emissive_strength",
    "KHR_materials_specular",
    "KHR_materials_ior",
    "KHR_materials_unlit",
    "KHR_materials_clearcoat",
    "KHR_lights_punctual",
];

pub(crate) const LIGHTS_PUNCTUAL: &str = "KHR_lights_punctual";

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

pub struct Channel {
    pub node: usize,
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
        let path = path.as_ref();
        let bytes = fs::read(path)
            .map_err(|error| format!("the model {} reads no bytes: {error}", path.display()))?;
        Self::open(&bytes, path, &crate::blobs::Files)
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
        let what = format!("the model {}", path.display());
        let container = Container::open(bytes).map_err(|error| format!("{what} {error}"))?;
        let document: Document = serde_json::from_slice(container.json)
            .map_err(|error| format!("{what} holds no glTF text: {error}"))?;
        check_version(&document, &what)?;
        let base = base_of(path);
        let store = Store::new(&document, base, container.binary, blobs, &what)?;
        let images = crate::image::sources(&container, bytes, &document, base, &what)?;
        let textures = crate::texture::build(&document, &what)?;
        let materials = material::build(&document, &textures, &what)?;
        let mut budget = DECODE_BUDGET;
        let meshes = meshes(&document, &store, &materials, &what, &mut budget)?;
        let skins = skins(&document, &store, &what)?;
        let animations = animations(&document, &store, &what)?;
        let lights = lights(&document, &what)?;
        let nodes = node::build(&document, lights.len(), &what)?;
        validate_nodes(&nodes, &document, &skins, &what)?;
        validate_skins(&nodes, &meshes, &skins, &what)?;
        let roots = roots(&document, &nodes)?;
        check_cameras(&document, &nodes, &roots, &what)?;
        Ok(Self {
            images,
            textures,
            materials,
            meshes,
            skins,
            animations,
            nodes,
            lights,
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
    if let Some(held) = document
        .extensions_used
        .iter()
        .find(|held| !SUPPORTED_EXTENSIONS.contains(&held.as_str()))
    {
        return Err(format!("{what} uses the extension {held}"));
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
            let primitives = mesh
                .primitives
                .iter()
                .enumerate()
                .map(|(primitive, definition)| {
                    let at = format!("primitive {primitive} of {held}");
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

fn lights(document: &Document, what: &str) -> Result<Vec<Light>, String> {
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
            if skin.joints.is_empty() {
                return Err(format!("{held} names no joint"));
            }
            for (at, joint) in skin.joints.iter().enumerate() {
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

fn animations(
    document: &Document,
    store: &Store<'_>,
    what: &str,
) -> Result<Vec<Animation>, String> {
    document
        .animations
        .iter()
        .enumerate()
        .map(|(index, animation)| {
            let held = format!("animation {index} of {what}");
            if animation.channels.is_empty() {
                return Err(format!("{held} holds no channel"));
            }
            let mut channels = Vec::with_capacity(animation.channels.len());
            let mut seen = BTreeSet::new();
            for (at, channel) in animation.channels.iter().enumerate() {
                let channel_what = format!("channel {at} of {held}");
                let sampler = animation.samplers.get(channel.sampler).ok_or_else(|| {
                    format!(
                        "{channel_what} names the sampler {}, which the animation does not hold",
                        channel.sampler,
                    )
                })?;
                let node = channel
                    .target
                    .node
                    .ok_or_else(|| format!("{channel_what} animates no node"))?;
                if node >= document.nodes.len() {
                    return Err(format!(
                        "{channel_what} animates the node {node}, which the model does not hold"
                    ));
                }
                let property = match channel.target.path.as_str() {
                    "translation" => Property::Translation,
                    "rotation" => Property::Rotation,
                    "scale" => Property::Scale,
                    "weights" => Property::Weights,
                    other => return Err(format!("{channel_what} animates the property {other}")),
                };
                if !seen.insert((node, property)) {
                    return Err(format!(
                        "{channel_what} animates the {} of node {node} twice",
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
                        let mut held = [0.0f32; 4];
                        for (target, slot) in held.iter_mut().enumerate().take(targets) {
                            *slot = output.scalar_at(group * targets + target)?;
                        }
                        values.extend(held);
                    }
                } else {
                    for key in 0..output.count() {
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
                channels.push(Channel {
                    node,
                    property,
                    interpolation,
                    times,
                    values,
                });
            }
            Ok(Animation {
                name: animation.name.clone(),
                channels,
            })
        })
        .collect()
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

fn check_cameras(
    document: &Document,
    nodes: &[Node],
    roots: &[usize],
    what: &str,
) -> Result<(), String> {
    let mut seen = vec![false; nodes.len()];
    let mut stack: Vec<usize> = roots.to_vec();
    while let Some(at) = stack.pop() {
        if seen[at] {
            continue;
        }
        seen[at] = true;
        if let Some(camera) = document.nodes[at].camera {
            if camera >= document.cameras.len() {
                return Err(format!(
                    "{what} names the camera {camera} on node {at} of its scene, which the model does not hold"
                ));
            }
            return Err(format!(
                "{what} holds the camera {camera} on node {at} of its scene"
            ));
        }
        stack.extend(&nodes[at].children);
    }
    Ok(())
}

fn roots(document: &Document, nodes: &[Node]) -> Result<Vec<usize>, String> {
    if !document.scenes.is_empty() {
        let index = document.scene.unwrap_or(0);
        let scene = document
            .scenes
            .get(index)
            .ok_or_else(|| format!("the model holds no scene {index}"))?;
        let roots = scene.nodes.clone().unwrap_or_default();
        for root in &roots {
            if *root >= nodes.len() {
                return Err(format!(
                    "scene {index} of the model names the node {root}, which the model does not hold"
                ));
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

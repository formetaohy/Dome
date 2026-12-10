use crate::accessor::Store;
use crate::container::Container;
use crate::document::Document;
use crate::image::Image;
use crate::material::{self, Material};
use crate::node::{self, Node};
use crate::texture::Texture;
use crate::uri;
use crate::vertex::{SkinVertex, Vertex};
use dome_animation::{Interpolation, Property};
use dome_math::Mat4;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SUPPORTED_EXTENSIONS: [&str; 1] = ["KHR_texture_transform"];

#[derive(Clone, Default)]
pub struct ModelSources {
    pub buffers: Vec<PathBuf>,
    pub images: Vec<PathBuf>,
}

pub struct Model {
    pub images: Vec<Image>,
    pub textures: Vec<Texture>,
    pub materials: Vec<Material>,
    pub meshes: Vec<Mesh>,
    pub skins: Vec<Skin>,
    pub animations: Vec<Animation>,
    pub nodes: Vec<Node>,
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
}

pub struct Primitive {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub skin: Option<Vec<SkinVertex>>,
    pub material: Option<usize>,
}

impl Model {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let what = format!("the model {}", path.display());
        let bytes = fs::read(path).map_err(|error| format!("{what} reads no bytes: {error}"))?;
        Self::parse(&bytes, path, &crate::blobs::Files)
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
                    uri::path(uri, base).map_err(|error| format!("{what} {error}"))?
            {
                buffers.push(source);
            }
        }
        let mut images = Vec::new();
        for image in &document.images {
            if let Some(uri) = &image.uri
                && let Some(source) =
                    uri::path(uri, base).map_err(|error| format!("{what} {error}"))?
            {
                images.push(source);
            }
        }
        buffers.sort();
        buffers.dedup();
        images.sort();
        images.dedup();
        Ok(ModelSources { buffers, images })
    }

    pub fn parse(
        bytes: &[u8],
        path: &Path,
        blobs: &impl crate::blobs::Blobs,
    ) -> Result<Self, String> {
        Self::build(bytes, path, blobs, true)
    }

    pub fn geometry(
        bytes: &[u8],
        path: &Path,
        blobs: &impl crate::blobs::Blobs,
    ) -> Result<Self, String> {
        Self::build(bytes, path, blobs, false)
    }

    fn build(
        bytes: &[u8],
        path: &Path,
        blobs: &impl crate::blobs::Blobs,
        keep_images: bool,
    ) -> Result<Self, String> {
        let what = format!("the model {}", path.display());
        let container = Container::open(bytes).map_err(|error| format!("{what} {error}"))?;
        let document: Document = serde_json::from_slice(container.json)
            .map_err(|error| format!("{what} holds no glTF text: {error}"))?;
        check_version(&document, &what)?;
        let base = base_of(path);
        let store = Store::new(&document, base, container.binary, blobs, &what)?;
        let images = match keep_images {
            true => images(&document, &store, base, blobs, &what)?,
            false => Vec::new(),
        };
        let textures = crate::texture::build(&document, &what)?;
        let materials = material::build(&document, &textures, &what)?;
        let meshes = meshes(&document, &store, &materials, &what)?;
        let skins = skins(&document, &store, &what)?;
        let animations = animations(&document, &store, &what)?;
        let nodes = node::build(&document, &what)?;
        validate_nodes(&nodes, &document, &skins, &what)?;
        validate_skins(&nodes, &meshes, &skins, &what)?;
        let roots = roots(&document, &nodes)?;
        Ok(Self {
            images,
            textures,
            materials,
            meshes,
            skins,
            animations,
            nodes,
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

fn images(
    document: &Document,
    store: &Store<'_>,
    base: &Path,
    blobs: &impl crate::blobs::Blobs,
    what: &str,
) -> Result<Vec<Image>, String> {
    let mut held: HashMap<Source, (u64, Arc<[u8]>)> = HashMap::new();
    let mut images = Vec::with_capacity(document.images.len());
    for (index, image) in document.images.iter().enumerate() {
        let held_what = format!("image {index} of {what}");
        let source = source_of(image, base, &held_what)?;
        let (identity, bytes) = match held.get(&source) {
            Some((identity, bytes)) => (*identity, Arc::clone(bytes)),
            None => {
                let bytes = image_bytes(image, &source, store, base, blobs, &held_what)?;
                let identity = held.len() as u64;
                held.insert(source, (identity, Arc::clone(&bytes)));
                (identity, bytes)
            }
        };
        images.push(Image::new(identity, bytes));
    }
    Ok(images)
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Source {
    File(PathBuf),
    Data(String),
    View(usize),
}

fn source_of(image: &crate::document::Image, base: &Path, what: &str) -> Result<Source, String> {
    match (&image.uri, image.buffer_view) {
        (Some(uri), None) => {
            match uri::path(uri, base).map_err(|error| format!("{what} {error}"))? {
                Some(path) => Ok(Source::File(path)),
                None => Ok(Source::Data(uri.clone())),
            }
        }
        (None, Some(view)) => Ok(Source::View(view)),
        _ => Err(format!("{what} holds no single source")),
    }
}

fn image_bytes(
    image: &crate::document::Image,
    source: &Source,
    store: &Store<'_>,
    base: &Path,
    blobs: &impl crate::blobs::Blobs,
    what: &str,
) -> Result<Arc<[u8]>, String> {
    Ok(match source {
        Source::View(view) => Arc::from(store.view_bytes(*view)?),
        Source::File(_) | Source::Data(_) => {
            let uri = image
                .uri
                .as_deref()
                .expect("a sourced image holds the uri it reads");
            Arc::from(&uri::read(uri, base, blobs, what)?[..])
        }
    })
}

fn meshes(
    document: &Document,
    store: &Store<'_>,
    materials: &[Material],
    what: &str,
) -> Result<Vec<Mesh>, String> {
    document
        .meshes
        .iter()
        .enumerate()
        .map(|(index, mesh)| {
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
                    let geometry = crate::mesh::build(definition, store, coordinates, &at)?;
                    Ok(Primitive {
                        vertices: geometry.vertices,
                        indices: geometry.indices,
                        skin: geometry.skin,
                        material,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(Mesh { primitives })
        })
        .collect()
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
                    "weights" => return Err(format!("{channel_what} animates morph weights")),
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
                if output.count() != times.len() * stride {
                    return Err(format!(
                        "{channel_what} holds {} values for {} keys",
                        output.count(),
                        times.len(),
                    ));
                }
                let components = property.components();
                let mut values = Vec::with_capacity(output.count() * components);
                for key in 0..output.count() {
                    if components == 4 {
                        values.extend(output.vector4(key)?);
                    } else {
                        values.extend(output.vector3(key)?);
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

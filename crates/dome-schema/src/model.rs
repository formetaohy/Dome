use crate::NodeComponents;
use crate::node::{MeshRef, SkinRef};
use dome_gltf::{AlphaMode, Filter, LightKind, Model, Sampler, TextureSlot, Wrap};
use dome_math::{Quat, Transform, Vec3};
use dome_render::{
    AddressMode, DirectionalLight, FilterMode, MipFilter, PointLight, SamplerDesc,
    SkinVertexRecord, SpotLight, TextureCoordinate, TextureTransform,
};
use dome_scene::{
    AnimationAsset, AnimationEntry, ImageEntry, MaterialAsset, MaterialEntry, MaterialTexture,
    MeshAsset, MeshEntry, ModelEntry, ModelExpansion, ModelId, Node, NodeId, SkinAsset, SkinEntry,
};
use std::collections::{HashMap, HashSet};

pub fn expand(instance: &Node, model: &ModelEntry, held: &Model) -> Result<ModelExpansion, String> {
    if held.roots.is_empty() {
        return Err(format!(
            "the model {} holds no root node",
            model.path.display()
        ));
    }
    let Reach { order, parents } = reach(held)?;
    let mut used = HashSet::new();
    let mut node_ids = HashMap::new();
    for index in &order {
        let base = name_of(held, *index, &instance.id);
        node_ids.insert(*index, unique(&base, &mut used));
    }
    let mut used_primitives = Vec::new();
    for index in &order {
        let Some(mesh) = held.nodes[*index].mesh else {
            continue;
        };
        for primitive in 0..primitives_of(held, mesh, &model.path)? {
            if !used_primitives.contains(&(mesh, primitive)) {
                used_primitives.push((mesh, primitive));
            }
        }
    }
    let model_id = ModelId::new(model.id.as_str());
    let mut needed_skins = Vec::new();
    for index in &order {
        if let Some(skin) = held.nodes[*index].skin
            && !needed_skins.contains(&skin)
        {
            needed_skins.push(skin);
        }
    }
    let image_id = |texture: usize| {
        let held = &held.textures[texture];
        format!(
            "{}_image_{}_{}",
            model.id,
            held.image()
                .expect("a sampled texture holds the image it sources"),
            sampler_name(held.sampler()),
        )
    };
    let material_id = |material: usize| format!("{}_material_{material}", model.id);
    let texture = |held: TextureSlot| {
        MaterialTexture::new(image_id(held.texture).into())
            .coordinate(coordinate(held.coordinate))
            .transform(TextureTransform {
                offset: held.transform.offset,
                rotation: held.transform.rotation,
                scale: held.transform.scale,
            })
    };
    let mesh_id = |mesh: usize, primitive: usize| format!("{}_mesh_{mesh}_{primitive}", model.id);
    let mut needs_default = false;
    let mut used_materials = Vec::new();
    for index in &order {
        let Some(mesh) = held.nodes[*index].mesh else {
            continue;
        };
        for primitive in &held.meshes[mesh].primitives {
            match primitive.material {
                Some(material) => {
                    if !used_materials.contains(&material) {
                        used_materials.push(material);
                    }
                }
                None => needs_default = true,
            }
        }
    }
    used_materials.sort_unstable();
    let mut used_textures = Vec::new();
    for material in &used_materials {
        for slot in held.materials[*material].slots().into_iter().flatten() {
            if !used_textures.contains(&slot.texture) {
                used_textures.push(slot.texture);
            }
        }
    }
    let default_material = needs_default.then(|| format!("{}_material", model.id));
    let mut images = Vec::new();
    let mut image_ids = HashSet::new();
    for texture in &used_textures {
        let id = image_id(*texture);
        if !image_ids.insert(id.clone()) {
            continue;
        }
        let held = &held.textures[*texture];
        images.push(
            ImageEntry::embedded(
                id,
                model_id.clone(),
                u32::try_from(
                    held.image()
                        .expect("a sampled texture holds the image it sources"),
                )
                .expect("a model holds fewer than four billion images"),
            )
            .with_sampler(sampler(held.sampler())),
        );
    }
    let mut materials = used_materials
        .iter()
        .map(|index| {
            MaterialEntry::new(
                material_id(*index),
                material_asset(&held.materials[*index], &texture),
            )
        })
        .collect::<Vec<_>>();
    if let Some(default_material) = &default_material {
        materials.push(MaterialEntry::new(
            default_material.as_str(),
            MaterialAsset::grey(),
        ));
    }
    let meshes = used_primitives
        .into_iter()
        .map(|(mesh, primitive)| {
            MeshEntry::new(
                mesh_id(mesh, primitive),
                MeshAsset::model(
                    model_id.clone(),
                    u32::try_from(mesh).expect("a model holds fewer than four billion meshes"),
                    u32::try_from(primitive)
                        .expect("a mesh holds fewer than four billion primitives"),
                ),
            )
        })
        .collect::<Vec<_>>();
    let skins = needed_skins
        .iter()
        .map(|index| {
            let held = &held.skins[*index];
            let asset = SkinAsset::project(
                model_id.clone(),
                index_u32(*index, "skins"),
                index_u32(held.joints.len(), "joints"),
                |at| {
                    let joint = held.joints[at as usize];
                    node_ids
                        .get(&joint)
                        .cloned()
                        .map(NodeId::new)
                        .ok_or_else(|| {
                            format!(
                                "the model {} holds a skin joint {joint} outside its scene",
                                model.path.display(),
                            )
                        })
                },
            )?;
            Ok(SkinEntry::new(
                format!("{}_skin_{index}", instance.id),
                asset,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let light_holders = (0..held.lights.len())
        .map(|light| held.nodes.iter().position(|node| node.light == Some(light)))
        .collect::<Vec<_>>();
    let animations = held
        .animations
        .iter()
        .enumerate()
        .map(|(index, held)| {
            let targets = held
                .channels
                .iter()
                .map(|channel| match channel.target {
                    dome_gltf::ChannelTarget::Node(node) => node_ids
                        .get(&node)
                        .cloned()
                        .map(NodeId::new)
                        .ok_or_else(|| {
                            format!(
                                "the model {} holds an animation on node {node} outside its scene",
                                model.path.display(),
                            )
                        }),
                    dome_gltf::ChannelTarget::Material(material) => {
                        if used_materials.contains(&material) {
                            Ok(NodeId::new(material_id(material)))
                        } else {
                            Err(format!(
                                "the model {} animates the material {material}, which no primitive uses",
                                model.path.display(),
                            ))
                        }
                    }
                    dome_gltf::ChannelTarget::Light(light) => {
                        let node = light_holders[light].ok_or_else(|| {
                                format!(
                                    "the model {} animates the light {light}, which no node holds",
                                    model.path.display(),
                                )
                            })?;
                        node_ids.get(&node).cloned().map(NodeId::new).ok_or_else(|| {
                            format!(
                                "the model {} holds an animation on the light {light} outside its scene",
                                model.path.display(),
                            )
                        })
                    }
                })
                .collect::<Result<Vec<_>, String>>()?;
            if targets.is_empty() {
                return Err(format!(
                    "the model {} holds the animation {index} of no channel",
                    model.path.display(),
                ));
            }
            Ok(AnimationEntry::new(
                format!("{}_animation_{index}", instance.id),
                AnimationAsset::model(model_id.clone(), index_u32(index, "animations"), targets),
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut nodes = Vec::new();
    for index in &order {
        let source = &held.nodes[*index];
        let mut node = Node::new(node_ids[index].clone());
        node.set_transform(source.transform);
        node.parent = Some(match parents.get(index).copied().flatten() {
            Some(parent) => node_ids[&parent].clone(),
            None => instance.id.clone(),
        });
        node.set_owner(instance.id.as_str());
        let instanced = !source.instances.is_empty();
        if let Some(mesh) = source.mesh {
            let primitives = primitives_of(held, mesh, &model.path)?;
            if primitives == 0 {
                return Err(format!(
                    "the model {} holds the mesh {mesh} of no primitive",
                    model.path.display(),
                ));
            }
            if primitives == 1 && !instanced {
                node.insert(mesh_ref(
                    held,
                    mesh,
                    0,
                    model,
                    &default_material,
                    source.weights,
                    Vec3::ONE,
                ));
            }
        }
        if let Some(skin) = source.skin
            && source.mesh.is_some()
            && !instanced
        {
            node.insert(SkinRef::new(
                format!("{}_skin_{skin}", instance.id).as_str(),
            ));
        }
        if let Some(light) = source.light {
            let held_light = &held.lights[light];
            match held_light.kind {
                LightKind::Directional => {
                    node.insert(DirectionalLight::new(
                        held_light.color,
                        held_light.intensity,
                        100.0,
                    ));
                }
                LightKind::Point => {
                    node.insert(PointLight::new(
                        held_light.color,
                        held_light.intensity,
                        held_light.range.unwrap_or(1000.0),
                    ));
                }
                LightKind::Spot { inner, outer } => {
                    node.insert(SpotLight::new(
                        held_light.color,
                        held_light.intensity,
                        held_light.range.unwrap_or(1000.0),
                        inner,
                        outer,
                    ));
                }
            }
        }
        if let Some(camera) = source.camera {
            match &held.cameras[camera] {
                dome_gltf::Camera::Perspective {
                    yfov, znear, zfar, ..
                } => {
                    let zfar = zfar.ok_or_else(|| {
                        format!(
                            "the model {} holds the camera {camera} of no far plane",
                            model.path.display()
                        )
                    })?;
                    node.insert(dome_render::Camera::new(*yfov, *znear, zfar));
                }
                dome_gltf::Camera::Orthographic { .. } => {
                    return Err(format!(
                        "the model {} holds the orthographic camera {camera}",
                        model.path.display()
                    ));
                }
            }
        }
        let parent = node.id.clone();
        nodes.push(node);
        if let Some(mesh) = source.mesh {
            let primitives = primitives_of(held, mesh, &model.path)?;
            if instanced {
                for (at, held_instance) in source.instances.iter().enumerate() {
                    let mut child = Node::new(unique(&format!("{parent}_i{at}"), &mut used));
                    child.parent = Some(parent.clone());
                    child.set_owner(instance.id.as_str());
                    child.set_transform(Transform::from_scale_rotation_translation(
                        Vec3::from_array(held_instance.scale),
                        Quat::new(
                            held_instance.rotation[0],
                            held_instance.rotation[1],
                            held_instance.rotation[2],
                            held_instance.rotation[3],
                        ),
                        Vec3::from_array(held_instance.translation),
                    ));
                    let tint = Vec3::new(
                        held_instance.color[0],
                        held_instance.color[1],
                        held_instance.color[2],
                    );
                    if primitives == 1 {
                        child.insert(mesh_ref(
                            held,
                            mesh,
                            0,
                            model,
                            &default_material,
                            source.weights,
                            tint,
                        ));
                    }
                    if let Some(skin) = source.skin {
                        child.insert(SkinRef::new(
                            format!("{}_skin_{skin}", instance.id).as_str(),
                        ));
                    }
                    let parented = child.id.clone();
                    nodes.push(child);
                    if primitives > 1 {
                        for primitive in 0..primitives {
                            let mut grandchild =
                                Node::new(unique(&format!("{parented}_p{primitive}"), &mut used));
                            grandchild.parent = Some(parented.clone());
                            grandchild.set_owner(instance.id.as_str());
                            grandchild.insert(mesh_ref(
                                held,
                                mesh,
                                primitive,
                                model,
                                &default_material,
                                source.weights,
                                tint,
                            ));
                            if let Some(skin) = source.skin {
                                grandchild.insert(SkinRef::new(
                                    format!("{}_skin_{skin}", instance.id).as_str(),
                                ));
                            }
                            nodes.push(grandchild);
                        }
                    }
                }
            } else if primitives > 1 {
                for primitive in 0..primitives {
                    let mut child = Node::new(unique(&format!("{parent}_p{primitive}"), &mut used));
                    child.parent = Some(parent.clone());
                    child.set_owner(instance.id.as_str());
                    child.insert(mesh_ref(
                        held,
                        mesh,
                        primitive,
                        model,
                        &default_material,
                        source.weights,
                        Vec3::ONE,
                    ));
                    if let Some(skin) = source.skin {
                        child.insert(SkinRef::new(
                            format!("{}_skin_{skin}", instance.id).as_str(),
                        ));
                    }
                    nodes.push(child);
                }
            }
        }
    }
    Ok(ModelExpansion {
        images,
        materials,
        meshes,
        skins,
        animations,
        nodes,
    })
}

fn material_asset(
    material: &dome_gltf::Material,
    texture: &impl Fn(TextureSlot) -> MaterialTexture,
) -> MaterialAsset {
    MaterialAsset {
        base_color: material.base_color,
        alpha: material.alpha,
        alpha_mode: alpha_mode(material.alpha_mode),
        alpha_cutoff: material.alpha_cutoff,
        double_sided: material.double_sided,
        base_color_image: material.base_color_texture.map(texture),
        metallic: material.metallic,
        roughness: material.roughness,
        metallic_roughness_image: material.metallic_roughness_texture.map(texture),
        normal_image: material.normal_texture.map(texture),
        normal_scale: material.normal_scale,
        occlusion_image: material.occlusion_texture.map(texture),
        occlusion_strength: material.occlusion_strength,
        emissive: material.emissive,
        emissive_image: material.emissive_texture.map(texture),
        emissive_strength: material.emissive_strength,
        dielectric: material.dielectric,
        specular: material.specular,
        specular_color: material.specular_color,
        specular_color_image: material.specular_color_texture.map(texture),
        specular_image: material.specular_texture.map(texture),
        unlit: material.unlit,
        clearcoat: material.clearcoat,
        clearcoat_roughness: material.clearcoat_roughness,
        clearcoat_image: material.clearcoat_texture.map(texture),
        clearcoat_roughness_image: material.clearcoat_roughness_texture.map(texture),
        clearcoat_normal_image: material.clearcoat_normal_texture.map(texture),
        clearcoat_normal_scale: material.clearcoat_normal_scale,
        sheen_color: material.sheen_color,
        sheen_roughness: material.sheen_roughness,
        sheen_color_image: material.sheen_color_texture.map(texture),
        sheen_roughness_image: material.sheen_roughness_texture.map(texture),
        anisotropy: material.anisotropy,
        anisotropy_rotation: material.anisotropy_rotation,
        anisotropy_image: material.anisotropy_texture.map(texture),
        ior: material.ior,
        transmission: material.transmission,
        transmission_image: material.transmission_texture.map(texture),
        thickness: material.thickness,
        thickness_image: material.thickness_texture.map(texture),
        attenuation_color: material.attenuation_color,
        attenuation_distance: material.attenuation_distance,
        iridescence: material.iridescence,
        iridescence_ior: material.iridescence_ior,
        iridescence_thickness_minimum: material.iridescence_thickness_minimum,
        iridescence_thickness_maximum: material.iridescence_thickness_maximum,
        iridescence_image: material.iridescence_texture.map(texture),
        iridescence_thickness_image: material.iridescence_thickness_texture.map(texture),
        dispersion: material.dispersion,
    }
}

fn index_u32(index: usize, what: &str) -> u32 {
    u32::try_from(index).unwrap_or_else(|_| panic!("a model holds fewer than four billion {what}"))
}

fn mesh_ref(
    model: &Model,
    mesh: usize,
    primitive: usize,
    entry: &ModelEntry,
    default: &Option<String>,
    weights: Option<[f32; 4]>,
    tint: Vec3,
) -> MeshRef {
    let held = &model.meshes[mesh].primitives[primitive];
    let mesh_id = format!("{}_mesh_{mesh}_{primitive}", entry.id);
    let material = match held.material {
        Some(index) => format!("{}_material_{index}", entry.id),
        None => default
            .clone()
            .expect("a default material stands for a primitive of no material"),
    };
    let reference = MeshRef::new(mesh_id.as_str(), material.as_str(), tint);
    match weights {
        Some(values) => reference.with_morph_weights(values),
        None => reference,
    }
}

fn primitives_of(model: &Model, mesh: usize, path: &std::path::Path) -> Result<usize, String> {
    let held = model
        .meshes
        .get(mesh)
        .ok_or_else(|| format!("the model {} holds no mesh {mesh}", path.display()))?;
    Ok(held.primitives.len())
}

fn name_of(model: &Model, index: usize, instance: &str) -> String {
    let name = model.nodes[index]
        .name
        .as_deref()
        .map(sanitized)
        .unwrap_or_else(|| format!("node{index}"));
    format!("{instance}_{name}")
}

fn sanitized(name: &str) -> String {
    let mut text = name
        .chars()
        .map(|piece| {
            if piece.is_ascii_alphanumeric() || piece == '_' || piece == '-' {
                piece
            } else {
                '_'
            }
        })
        .collect::<String>();
    if text.is_empty() {
        text.push_str("node");
    }
    text
}

fn unique(base: &str, used: &mut HashSet<String>) -> String {
    let mut id = String::from(base);
    let mut count = 0;
    while used.contains(&id) {
        count += 1;
        id = format!("{base}_{count}");
    }
    used.insert(id.clone());
    id
}

pub fn vertex(vertex: dome_gltf::Vertex) -> dome_render::Vertex {
    dome_render::Vertex {
        position: vertex.position,
        normal: vertex.normal,
        uv: vertex.uv,
        uv1: vertex.uv1,
        color: vertex.color,
        tangent: vertex.tangent,
    }
}

pub fn skin_vertex(vertex: dome_gltf::SkinVertex) -> SkinVertexRecord {
    SkinVertexRecord::new(vertex.joints, vertex.weights)
}

fn sampler(sampler: Sampler) -> SamplerDesc {
    SamplerDesc {
        min_filter: filter(sampler.min_filter),
        mag_filter: filter(sampler.mag_filter),
        mip_filter: mip_filter(sampler.mip_filter),
        address_mode_u: wrap(sampler.wrap_u),
        address_mode_v: wrap(sampler.wrap_v),
        compare: None,
    }
}

fn sampler_name(sampler: Sampler) -> String {
    format!(
        "{}_{}_{}_{}_{}",
        filter_name(sampler.min_filter),
        filter_name(sampler.mag_filter),
        sampler.mip_filter.map_or("none", filter_name),
        wrap_name(sampler.wrap_u),
        wrap_name(sampler.wrap_v),
    )
}

fn filter_name(filter: Filter) -> &'static str {
    match filter {
        Filter::Nearest => "nearest",
        Filter::Linear => "linear",
    }
}

fn wrap_name(wrap: Wrap) -> &'static str {
    match wrap {
        Wrap::Repeat => "repeat",
        Wrap::MirroredRepeat => "mirror",
        Wrap::ClampToEdge => "clamp",
    }
}

fn mip_filter(filter: Option<Filter>) -> MipFilter {
    match filter {
        None => MipFilter::None,
        Some(Filter::Nearest) => MipFilter::Nearest,
        Some(Filter::Linear) => MipFilter::Linear,
    }
}

fn coordinate(held: dome_gltf::TextureCoordinate) -> TextureCoordinate {
    match held {
        dome_gltf::TextureCoordinate::First => TextureCoordinate::First,
        dome_gltf::TextureCoordinate::Second => TextureCoordinate::Second,
    }
}

fn alpha_mode(mode: AlphaMode) -> dome_render::AlphaMode {
    match mode {
        AlphaMode::Opaque => dome_render::AlphaMode::Opaque,
        AlphaMode::Mask => dome_render::AlphaMode::Mask,
        AlphaMode::Blend => dome_render::AlphaMode::Blend,
    }
}

fn filter(filter: Filter) -> FilterMode {
    match filter {
        Filter::Nearest => FilterMode::Nearest,
        Filter::Linear => FilterMode::Linear,
    }
}

fn wrap(wrap: Wrap) -> AddressMode {
    match wrap {
        Wrap::Repeat => AddressMode::Repeat,
        Wrap::MirroredRepeat => AddressMode::MirrorRepeat,
        Wrap::ClampToEdge => AddressMode::ClampToEdge,
    }
}

struct Reach {
    order: Vec<usize>,
    parents: HashMap<usize, Option<usize>>,
}

struct Walk<'a> {
    model: &'a Model,
    order: Vec<usize>,
    parents: HashMap<usize, Option<usize>>,
    state: Vec<u8>,
    stack: Vec<(usize, usize)>,
}

fn reach(model: &Model) -> Result<Reach, String> {
    let mut walk = Walk {
        model,
        order: Vec::new(),
        parents: HashMap::new(),
        state: vec![0u8; model.nodes.len()],
        stack: Vec::new(),
    };
    for root in &model.roots {
        if walk.state[*root] == 2 {
            continue;
        }
        walk.enter(*root, None)?;
        walk.descend()?;
    }
    Ok(Reach {
        order: walk.order,
        parents: walk.parents,
    })
}

impl Walk<'_> {
    fn enter(&mut self, index: usize, parent: Option<usize>) -> Result<(), String> {
        match self.state[index] {
            1 => return Err(format!("the model closes the node {index} into a cycle")),
            2 => return Err(format!("the model shares the node {index} between parents")),
            _ => {}
        }
        self.state[index] = 1;
        self.parents.insert(index, parent);
        self.order.push(index);
        self.stack.push((index, 0));
        Ok(())
    }

    fn descend(&mut self) -> Result<(), String> {
        while let Some((node, child)) = self.stack.last().copied() {
            match self.model.nodes[node].children.get(child).copied() {
                Some(next) => {
                    self.stack
                        .last_mut()
                        .expect("a walked node holds its frame")
                        .1 = child + 1;
                    self.enter(next, Some(node))?;
                }
                None => {
                    self.state[node] = 2;
                    self.stack.pop();
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_gltf::Camera as GltfCamera;
    use dome_math::Transform;

    fn model_with(camera: GltfCamera) -> Model {
        Model {
            images: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            meshes: Vec::new(),
            skins: Vec::new(),
            animations: Vec::new(),
            nodes: vec![dome_gltf::Node {
                name: None,
                transform: Transform::IDENTITY,
                mesh: None,
                skin: None,
                camera: Some(0),
                weights: None,
                light: None,
                instances: Vec::new(),
                children: Vec::new(),
            }],
            lights: Vec::new(),
            cameras: vec![camera],
            roots: vec![0],
        }
    }

    #[test]
    fn perspective_camera_expands_to_a_component() {
        let held = model_with(GltfCamera::Perspective {
            yfov: 0.9,
            aspect_ratio: None,
            znear: 0.1,
            zfar: Some(100.0),
        });
        let instance = Node::new("inst");
        let entry = ModelEntry::new("m", "m.glb");
        let expansion = expand(&instance, &entry, &held).unwrap();
        let camera = expansion.nodes[0]
            .component::<dome_render::Camera>()
            .unwrap();
        assert!((camera.vertical_fov - 0.9).abs() < 0.0001);
        assert_eq!((camera.near, camera.far), (0.1, 100.0));
    }

    #[test]
    fn second_scene_nodes_and_animations_expand() {
        use dome_animation::{Interpolation, Property};
        use dome_gltf::{Mesh, Primitive, Vertex};
        let vertex = |position: [f32; 3]| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
            color: [1.0, 1.0, 1.0, 1.0],
            tangent: [0.0; 4],
        };
        let node = |mesh: Option<usize>| dome_gltf::Node {
            name: None,
            transform: Transform::IDENTITY,
            mesh,
            skin: None,
            camera: None,
            weights: None,
            light: None,
            instances: Vec::new(),
            children: Vec::new(),
        };
        let held = Model {
            images: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            meshes: vec![Mesh {
                primitives: vec![Primitive {
                    vertices: vec![
                        vertex([0.0, 0.0, 0.0]),
                        vertex([1.0, 0.0, 0.0]),
                        vertex([0.0, 1.0, 0.0]),
                    ],
                    indices: vec![0, 1, 2],
                    skin: None,
                    morphs: Vec::new(),
                    material: None,
                }],
                weights: [0.0; 4],
            }],
            skins: Vec::new(),
            animations: vec![dome_gltf::Animation {
                name: None,
                channels: vec![dome_gltf::Channel {
                    target: dome_gltf::ChannelTarget::Node(1),
                    property: Property::Translation,
                    interpolation: Interpolation::Linear,
                    times: vec![0.0, 1.0],
                    values: vec![0.0; 6],
                }],
            }],
            nodes: vec![node(None), node(Some(0))],
            lights: Vec::new(),
            cameras: Vec::new(),
            roots: vec![0, 1],
        };
        let instance = Node::new("inst");
        let entry = ModelEntry::new("m", "m.glb");
        let expansion = expand(&instance, &entry, &held).unwrap();
        assert_eq!(expansion.nodes.len(), 2);
        assert_eq!(expansion.animations.len(), 1);
    }

    #[test]
    fn instances_expand_to_child_nodes() {
        use dome_gltf::{Instance, Mesh, Primitive, Vertex};
        let vertex = |position: [f32; 3]| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
            color: [1.0; 4],
            tangent: [0.0; 4],
        };
        let mut held = model_with(GltfCamera::Perspective {
            yfov: 0.9,
            aspect_ratio: None,
            znear: 0.1,
            zfar: Some(100.0),
        });
        held.cameras.clear();
        held.nodes[0].camera = None;
        held.nodes[0].mesh = Some(0);
        held.nodes[0].instances = vec![
            Instance {
                translation: [2.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0; 3],
                color: [1.0, 0.5, 0.25, 1.0],
            },
            Instance {
                translation: [0.0, 3.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [2.0; 3],
                color: [1.0; 4],
            },
        ];
        held.meshes = vec![Mesh {
            primitives: vec![Primitive {
                vertices: vec![
                    vertex([0.0, 0.0, 0.0]),
                    vertex([1.0, 0.0, 0.0]),
                    vertex([0.0, 1.0, 0.0]),
                ],
                indices: vec![0, 1, 2],
                skin: None,
                morphs: Vec::new(),
                material: None,
            }],
            weights: [0.0; 4],
        }];
        let instance = Node::new("inst");
        let entry = ModelEntry::new("m", "m.glb");
        let expansion = expand(&instance, &entry, &held).unwrap();
        assert_eq!(expansion.nodes.len(), 3);
        assert!(expansion.nodes[0].component::<MeshRef>().is_none());
        let first = expansion.nodes[1].component::<MeshRef>().unwrap();
        assert_eq!(first.tint, Vec3::new(1.0, 0.5, 0.25));
        assert_eq!(expansion.nodes[1].transform().translation.x, 2.0);
        assert_eq!(expansion.nodes[2].transform().scale.x, 2.0);
    }

    #[test]
    fn gltf_slots_align_with_asset_textures() {
        use dome_gltf::{TextureCoordinate, TextureSlot, TextureTransform};
        let slot = |texture: usize| {
            Some(TextureSlot {
                texture,
                coordinate: TextureCoordinate::First,
                transform: TextureTransform::IDENTITY,
            })
        };
        let material = dome_gltf::Material {
            base_color: Vec3::ONE,
            alpha: 1.0,
            alpha_mode: dome_gltf::AlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            base_color_texture: slot(0),
            metallic: 0.0,
            roughness: 0.5,
            metallic_roughness_texture: slot(1),
            normal_texture: slot(2),
            normal_scale: 1.0,
            occlusion_texture: slot(3),
            occlusion_strength: 1.0,
            emissive: Vec3::ZERO,
            emissive_texture: slot(4),
            emissive_strength: 1.0,
            dielectric: 0.04,
            specular: 1.0,
            specular_color: Vec3::ONE,
            specular_color_texture: slot(16),
            specular_texture: slot(5),
            unlit: false,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            clearcoat_texture: slot(6),
            clearcoat_roughness_texture: slot(7),
            clearcoat_normal_texture: slot(8),
            clearcoat_normal_scale: 1.0,
            sheen_color: Vec3::ZERO,
            sheen_roughness: 0.0,
            sheen_color_texture: slot(9),
            sheen_roughness_texture: slot(10),
            anisotropy: 0.0,
            anisotropy_rotation: 0.0,
            anisotropy_texture: slot(11),
            ior: 1.5,
            transmission: 0.0,
            transmission_texture: slot(12),
            thickness: 0.0,
            thickness_texture: slot(13),
            attenuation_color: Vec3::ONE,
            attenuation_distance: f32::INFINITY,
            iridescence: 0.0,
            iridescence_texture: slot(14),
            iridescence_ior: 1.3,
            iridescence_thickness_minimum: 100.0,
            iridescence_thickness_maximum: 400.0,
            iridescence_thickness_texture: slot(15),
            dispersion: 0.0,
        };
        for (at, held) in material.slots().iter().enumerate() {
            assert_eq!(
                held.expect("every slot is filled").texture,
                at,
                "glTF slot {at}",
            );
        }
        let texture = |held: TextureSlot| {
            MaterialTexture::new(dome_scene::ImageId::new(format!("t{}", held.texture)))
        };
        let asset = material_asset(&material, &texture);
        for (at, held) in asset.textures().iter().enumerate() {
            assert_eq!(
                held.as_ref().expect("every slot is filled").image.as_str(),
                format!("t{at}"),
                "asset slot {at}",
            );
        }
    }

    #[test]
    fn orthographic_and_open_ended_cameras_fail_expansion() {
        let instance = Node::new("inst");
        let entry = ModelEntry::new("m", "m.glb");
        let ortho = model_with(GltfCamera::Orthographic {
            xmag: 1.0,
            ymag: 1.0,
            znear: 0.1,
            zfar: 100.0,
        });
        let error = expand(&instance, &entry, &ortho).err().unwrap();
        assert!(error.contains("orthographic"), "{error}");
        let open = model_with(GltfCamera::Perspective {
            yfov: 0.9,
            aspect_ratio: None,
            znear: 0.1,
            zfar: None,
        });
        let error = expand(&instance, &entry, &open).err().unwrap();
        assert!(error.contains("no far plane"), "{error}");
    }
}

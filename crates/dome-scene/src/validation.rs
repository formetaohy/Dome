use crate::animation::AnimationEntry;
use crate::environment::{EnvironmentEntry, EnvironmentSource};
use crate::folder::Folder;
use crate::image::{ImageEntry, ImageSource};
use crate::material::MaterialEntry;
use crate::mesh::MeshEntry;
use crate::node::Node;
use crate::reference::valid_id;
use crate::scene::Scene;
use crate::skin::SkinEntry;
use crate::sound::SoundEntry;
use crate::table::Identified;
use std::collections::{HashMap, HashSet};

const UNVISITED: u8 = 0;
const VISITING: u8 = 1;
const SETTLED: u8 = 2;

impl Scene {
    pub(crate) fn validate(&self, what: &str) -> Result<(), String> {
        unique(self.skins.iter(), what, "skin")?;
        for graph in self.graphs.iter() {
            graph
                .asset
                .validate(self)
                .map_err(|error| format!("{what}: {error}"))?;
        }
        unique(self.nodes.iter(), what, "node")?;
        self.check_structure(what)?;
        for node in self.nodes.iter() {
            node_rule(self, node, what)?;
        }

        for image in self.images.iter() {
            image_rule(self, image, what)?;
        }
        for sound in self.sounds.iter() {
            sound_rule(self, sound, what)?;
        }
        for environment in self.environments.iter() {
            environment_rule(self, environment, what)?;
        }
        for skin in self.skins.iter() {
            skin_rule(self, skin, what)?;
        }
        for animation in self.animations.iter() {
            animation_rule(self, animation, what)?;
        }
        for mesh in self.meshes.iter() {
            mesh_rule(self, mesh, what)?;
        }
        for material in self.materials.iter() {
            material_rule(self, material, what)?;
        }
        for node in self.nodes.iter() {
            component_rule(self, node, what)?;
        }
        self.check_audio_buses()
            .map_err(|error| format!("{what}: {error}"))?;
        Ok(())
    }

    fn check_structure(&self, what: &str) -> Result<(), String> {
        for node in self.nodes.iter() {
            crate::transform::validate(&node.transform())
                .map_err(|error| format!("{what}: {error}"))?;
        }
        let mut state = vec![UNVISITED; self.nodes.len()];
        for start in 0..self.nodes.len() {
            let mut path = Vec::new();
            let mut current = Some(start);
            while let Some(at) = current {
                match state[at] {
                    SETTLED => break,
                    VISITING => {
                        return Err(format!(
                            "{what} closes the parent chain of {} into a cycle",
                            self.nodes[start].id,
                        ));
                    }
                    _ => {}
                }
                state[at] = VISITING;
                path.push(at);
                current = self.parent_index(at);
            }
            for at in path {
                state[at] = SETTLED;
            }
        }
        Ok(())
    }
}

fn node_rule(scene: &Scene, node: &Node, what: &str) -> Result<(), String> {
    if node.prefab.is_some() && node.model().is_some() {
        return Err(format!(
            "{what} instances the node {} through a prefab and a model at once",
            node.id,
        ));
    }
    if let Some(path) = node.prefab.as_deref() {
        if node.components().next().is_some() {
            return Err(format!(
                "{what} holds the prefab instance {} holds its transform alone",
                node.id,
            ));
        }
        if !Folder::Prefab.holds(path) {
            return Err(format!(
                "{what} holds the prefab instance {} holds the path {} outside the prefabs folder",
                node.id,
                path.display(),
            ));
        }
    }
    let mut references = Vec::new();
    if let Some(parent) = node.parent.as_deref() {
        references.push(("parent", dome_toml::Toml::string(parent)));
    }
    if let Some(model) = node.model() {
        references.push(("model", dome_toml::Toml::string(model.as_str())));
    }
    crate::schema::check_object_references(
        scene,
        "scene.node",
        &dome_toml::Toml::object(references),
        what,
    )?;
    if let Some(owner) = &node.owner
        && !scene.node_index(owner).is_some_and(|index| {
            scene.nodes[index].prefab.is_some() || scene.nodes[index].model.is_some()
        })
    {
        return Err(format!(
            "{what} holds the node {} of the instance {owner}, which it does not hold",
            node.id,
        ));
    }
    let instance = node.prefab.is_none() && node.model.is_none();
    if !node.overrides().is_empty() && instance {
        return Err(format!(
            "{what} holds the node {} of overrides and no instance",
            node.id,
        ));
    }
    for entry in node.overrides() {
        crate::schema::check_object(
            "scene.override",
            &dome_toml::Toml::object([
                ("node", dome_toml::Toml::string(entry.node.as_str())),
                ("path", dome_toml::Toml::string(entry.path.as_str())),
            ]),
            what,
        )?;
        if entry.node.is_empty() || entry.path.is_empty() || entry.path == "parent" {
            return Err(format!(
                "{what} holds the override {}\\.{} of {}",
                entry.node, entry.path, node.id,
            ));
        }
    }
    if !node.additions().is_empty() && instance {
        return Err(format!(
            "{what} holds the node {} of additions and no instance",
            node.id,
        ));
    }
    if !node.removals().is_empty() && instance {
        return Err(format!(
            "{what} holds the node {} of removals and no instance",
            node.id,
        ));
    }
    let mut additions = HashSet::new();
    for addition in node.additions() {
        if addition.id.is_empty() || !valid_id(&addition.id) {
            return Err(format!(
                "{what} holds the addition {} of {}",
                addition.id, node.id,
            ));
        }
        if !additions.insert(addition.id.as_str()) {
            return Err(format!(
                "{what} holds the addition {} of {} twice",
                addition.id, node.id,
            ));
        }
        if addition.owner.is_some()
            || !addition.additions.is_empty()
            || !addition.removals.is_empty()
        {
            return Err(format!(
                "{what} holds the addition {} of {} with its own structure",
                addition.id, node.id,
            ));
        }
        if let Some(parent) = &addition.parent
            && (parent.is_empty() || !valid_id(parent) || parent == &addition.id)
        {
            return Err(format!(
                "{what} parents the addition {} of {} to {parent}",
                addition.id, node.id,
            ));
        }
        for component in scene.schema.specs() {
            if component.required && !addition.has_component(component.name) {
                return Err(format!(
                    "{what} holds no {} for the addition {} of {}",
                    component.name, addition.id, node.id,
                ));
            }
        }
        for (name, _) in addition.components() {
            if scene.schema.spec(name).is_none() {
                return Err(format!(
                    "{what} holds the component {name} on the addition {} of {}, which its schema does not hold",
                    addition.id, node.id,
                ));
            }
        }
        let id = format!("{}_{}", node.id, addition.id);
        let Some(index) = scene.node_index(&id) else {
            return Err(format!(
                "{what} holds the addition {} of {}, which it does not materialize",
                addition.id, node.id,
            ));
        };
        if scene.nodes[index].owner.as_deref() != Some(node.id.as_str()) {
            return Err(format!("{what} holds the addition {id} of another node"));
        }
        let parent = addition
            .parent
            .as_ref()
            .map(|parent| format!("{}_{parent}", node.id))
            .unwrap_or_else(|| node.id.clone());
        if scene.node_index(&parent).is_none() {
            return Err(format!(
                "{what} parents the addition {id} to {parent}, which it does not hold",
            ));
        }
        if scene.nodes[index].parent.as_deref() != Some(parent.as_str()) {
            return Err(format!(
                "{what} materializes the addition {id} under another parent",
            ));
        }
    }
    let mut removals = HashSet::new();
    for removal in node.removals() {
        if removal.is_empty() || !valid_id(removal) {
            return Err(format!("{what} holds the removal {removal} of {}", node.id));
        }
        if !removals.insert(removal.as_str()) {
            return Err(format!(
                "{what} holds the removal {removal} of {} twice",
                node.id,
            ));
        }
        if additions.contains(removal.as_str()) {
            return Err(format!(
                "{what} removes the addition {removal} of {}",
                node.id
            ));
        }
    }
    Ok(())
}

fn component_rule(scene: &Scene, node: &Node, what: &str) -> Result<(), String> {
    for component in scene.schema.specs() {
        if component.required && !node.has_component(component.name) {
            return Err(format!(
                "{what} holds no {} for node {}",
                component.name, node.id,
            ));
        }
    }
    for (name, component) in node.components() {
        let Some(spec) = scene.schema.spec(name) else {
            return Err(format!(
                "{what} holds the component {name} on node {}, which its schema does not hold",
                node.id,
            ));
        };
        spec.check(
            scene,
            &component.observed(),
            &format!("the {name} of node {}", node.id),
        )
        .map_err(|error| format!("{what}: {error}"))?;
        component
            .validate(scene, &node.id)
            .map_err(|error| format!("{what}: {error}"))?;
    }
    Ok(())
}

fn image_rule(scene: &Scene, image: &ImageEntry, what: &str) -> Result<(), String> {
    match &image.source {
        ImageSource::Path(path) => {
            if !Folder::Asset.holds(path) {
                return Err(format!(
                    "{what} holds the image {} of path {} outside the assets folder",
                    image.id,
                    path.display(),
                ));
            }
        }
        ImageSource::Model { model, .. } => {
            let fields =
                dome_toml::Toml::object([("model", dome_toml::Toml::string(model.as_str()))]);
            crate::asset_schema::check_references(scene, "images", &fields, what)?;
        }
    }
    Ok(())
}

fn sound_rule(_scene: &Scene, sound: &SoundEntry, what: &str) -> Result<(), String> {
    if !Folder::Asset.holds(&sound.path) {
        return Err(format!(
            "{what} holds the sound {} of path {} outside the assets folder",
            sound.id,
            sound.path.display(),
        ));
    }
    Ok(())
}

fn environment_rule(
    _scene: &Scene,
    environment: &EnvironmentEntry,
    what: &str,
) -> Result<(), String> {
    if let EnvironmentSource::Panorama(path) = &environment.source
        && !Folder::Asset.holds(path)
    {
        return Err(format!(
            "{what} holds the environment {} of path {} outside the assets folder",
            environment.id,
            path.display(),
        ));
    }
    Ok(())
}

fn skin_rule(scene: &Scene, skin: &SkinEntry, what: &str) -> Result<(), String> {
    if scene.model_index(skin.asset.model_of().as_str()).is_none() {
        return Err(format!(
            "{what} holds the skin {} from the model {}, which it does not hold",
            skin.id,
            skin.asset.model_of(),
        ));
    }
    let mut joints = HashSet::new();
    for joint in skin.asset.joints() {
        if scene.node_index(joint.as_str()).is_none() {
            return Err(format!(
                "{what} holds the skin {} of joint {joint}, which it does not hold",
                skin.id,
            ));
        }
        if !joints.insert(joint.as_str()) {
            return Err(format!(
                "{what} holds the skin {} of joint {joint} twice",
                skin.id,
            ));
        }
    }
    Ok(())
}

fn animation_rule(scene: &Scene, animation: &AnimationEntry, what: &str) -> Result<(), String> {
    let fields = dome_toml::Toml::object([
        (
            "model",
            dome_toml::Toml::string(animation.asset.model_of().as_str()),
        ),
        (
            "targets",
            dome_toml::Toml::array(
                animation
                    .asset
                    .targets()
                    .iter()
                    .map(|target| dome_toml::Toml::string(target.as_str()))
                    .collect(),
            ),
        ),
    ]);
    crate::asset_schema::check_references(
        scene,
        "animations",
        &fields,
        &format!("the animation {} of {what}", animation.id),
    )
}

fn mesh_rule(scene: &Scene, mesh: &MeshEntry, what: &str) -> Result<(), String> {
    if mesh.asset.is_empty() {
        return Err(format!("{what} holds the mesh {} of no vertex", mesh.id));
    }
    if let Some((model, ..)) = mesh.asset.model_of() {
        let fields = dome_toml::Toml::object([("model", dome_toml::Toml::string(model.as_str()))]);
        crate::asset_schema::check_references(
            scene,
            "meshes",
            &fields,
            &format!("the mesh {} of {what}", mesh.id),
        )?;
    }
    Ok(())
}

fn material_rule(scene: &Scene, material: &MaterialEntry, what: &str) -> Result<(), String> {
    let fields = material_fields(material);
    let what = format!("the material {} of {what}", material.id);
    crate::asset_schema::check_entry_complete("materials", &fields, &what)?;
    for slot in dome_material::TextureSlot::ALL {
        if let Some(texture) = material.asset.texture(slot) {
            let held = material_transform(texture.transform);
            crate::asset_schema::check_entry_complete(
                "material.texture_transform",
                &held,
                &format!("the {} transform of {what}", slot.name()),
            )?;
        }
    }
    crate::asset_schema::check_references(scene, "materials", &fields, &what)
}

fn material_transform(transform: dome_render::TextureTransform) -> dome_toml::Toml {
    dome_toml::Toml::object([
        (
            "offset",
            crate::field::array_toml(transform.offset.to_array()),
        ),
        ("rotation", dome_toml::Toml::from(transform.rotation)),
        (
            "scale",
            crate::field::array_toml(transform.scale.to_array()),
        ),
    ])
}

fn material_fields(material: &MaterialEntry) -> dome_toml::Toml {
    let asset = &material.asset;
    let vector = |value: dome_math::Vec3| crate::field::vector_toml(value.to_array());
    let distance = if asset.attenuation_distance.is_finite() {
        dome_toml::Toml::from(asset.attenuation_distance)
    } else {
        dome_toml::Toml::infinite()
    };
    let mut fields: Vec<(String, dome_toml::Toml)> = vec![
        ("id", dome_toml::Toml::string(material.id.as_str())),
        ("base_color", vector(asset.base_color)),
        ("alpha", dome_toml::Toml::from(asset.alpha)),
        (
            "alpha_mode",
            dome_toml::Toml::string(asset.alpha_mode.name()),
        ),
        ("alpha_cutoff", dome_toml::Toml::from(asset.alpha_cutoff)),
        ("double_sided", dome_toml::Toml::boolean(asset.double_sided)),
        ("metallic", dome_toml::Toml::from(asset.metallic)),
        ("roughness", dome_toml::Toml::from(asset.roughness)),
        ("normal_scale", dome_toml::Toml::from(asset.normal_scale)),
        (
            "occlusion_strength",
            dome_toml::Toml::from(asset.occlusion_strength),
        ),
        ("emissive", vector(asset.emissive)),
        (
            "emissive_strength",
            dome_toml::Toml::from(asset.emissive_strength),
        ),
        ("dielectric", dome_toml::Toml::from(asset.dielectric)),
        ("unlit", dome_toml::Toml::boolean(asset.unlit)),
        ("clearcoat", dome_toml::Toml::from(asset.clearcoat)),
        (
            "clearcoat_roughness",
            dome_toml::Toml::from(asset.clearcoat_roughness),
        ),
        (
            "clearcoat_normal_scale",
            dome_toml::Toml::from(asset.clearcoat_normal_scale),
        ),
        ("specular", dome_toml::Toml::from(asset.specular)),
        ("specular_color", vector(asset.specular_color)),
        ("sheen_color", vector(asset.sheen_color)),
        (
            "sheen_roughness",
            dome_toml::Toml::from(asset.sheen_roughness),
        ),
        ("anisotropy", dome_toml::Toml::from(asset.anisotropy)),
        (
            "anisotropy_rotation",
            dome_toml::Toml::from(asset.anisotropy_rotation),
        ),
        ("ior", dome_toml::Toml::from(asset.ior)),
        ("transmission", dome_toml::Toml::from(asset.transmission)),
        ("thickness", dome_toml::Toml::from(asset.thickness)),
        ("attenuation_color", vector(asset.attenuation_color)),
        ("attenuation_distance", distance),
        ("iridescence", dome_toml::Toml::from(asset.iridescence)),
        (
            "iridescence_ior",
            dome_toml::Toml::from(asset.iridescence_ior),
        ),
        (
            "iridescence_thickness_minimum",
            dome_toml::Toml::from(asset.iridescence_thickness_minimum),
        ),
        (
            "iridescence_thickness_maximum",
            dome_toml::Toml::from(asset.iridescence_thickness_maximum),
        ),
        ("dispersion", dome_toml::Toml::from(asset.dispersion)),
    ]
    .into_iter()
    .map(|(name, value)| (String::from(name), value))
    .collect();
    for slot in dome_material::TextureSlot::ALL {
        let name = slot.name();
        if let Some(texture) = asset.texture(slot) {
            fields.push((
                format!("{name}_image"),
                dome_toml::Toml::string(texture.image.as_str()),
            ));
            fields.push((
                format!("{name}_coordinate"),
                dome_toml::Toml::string(texture.coordinate.name()),
            ));
            fields.push((
                format!("{name}_transform"),
                material_transform(texture.transform),
            ));
        }
    }
    dome_toml::Toml::object(fields)
}

fn unique<'a, T: Identified + 'a>(
    entries: impl Iterator<Item = &'a T>,
    what: &str,
    kind: &str,
) -> Result<(), String> {
    let mut ids = HashMap::new();
    for (at, entry) in entries.enumerate() {
        if !valid_id(entry.id()) {
            return Err(format!(
                "{what} holds the {kind} id {}, which holds no letter, digit, _ or -",
                entry.id(),
            ));
        }
        if ids.insert(entry.id(), at).is_some() {
            return Err(format!(
                "{what} holds two {kind} entries named {}",
                entry.id(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImageId, MaterialTexture};
    use dome_math::Vec2;
    use dome_render::{TextureCoordinate, TextureTransform};

    fn full_material() -> MaterialEntry {
        let mut asset = crate::material::MaterialAsset::default();
        for slot in dome_material::TextureSlot::ALL {
            asset.textures[slot.index()] = Some(
                MaterialTexture::new(ImageId::new("img"))
                    .coordinate(TextureCoordinate::Second)
                    .transform(TextureTransform {
                        offset: Vec2::new(0.25, 0.5),
                        rotation: 0.5,
                        scale: Vec2::new(2.0, 3.0),
                    }),
            );
        }
        MaterialEntry::new("m", asset)
    }

    #[test]
    fn material_rule_checks_every_declared_material_field() {
        let entry = full_material();
        let fields = material_fields(&entry);
        let names = fields
            .clone()
            .object_fields("the material fields")
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        let schema = crate::asset_schema::asset_schema();
        let material = schema
            .array_items("assets")
            .unwrap()
            .into_iter()
            .find(|entry| {
                entry
                    .clone()
                    .object_fields("an asset entry")
                    .unwrap()
                    .iter()
                    .any(|(key, value)| {
                        key == "name"
                            && value.clone().string_value("name").unwrap_or_default() == "materials"
                    })
            })
            .unwrap();
        let material = material.object_fields("materials").unwrap();
        let schema_fields = material
            .iter()
            .find(|(key, _)| key == "fields")
            .unwrap()
            .1
            .clone()
            .array_items("fields")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("field").unwrap())
            .collect::<Vec<_>>();
        for name in schema_fields {
            assert!(names.contains(&name), "material fields omit {name}");
        }
        crate::asset_schema::check_entry_complete("materials", &fields, "the material")
            .expect("the material fields satisfy the schema");
    }

    #[test]
    fn material_rule_validates_every_texture_transform() {
        let entry = full_material();
        let fields = material_fields(&entry);
        let held = fields.object_fields("the material fields").unwrap();
        for slot in dome_material::TextureSlot::ALL {
            let name = format!("{}_transform", slot.name());
            let transform = held
                .iter()
                .find(|(key, _)| key == &name)
                .unwrap_or_else(|| panic!("the material holds {name}"));
            crate::asset_schema::check_entry_complete(
                "material.texture_transform",
                &transform.1,
                "the texture transform",
            )
            .expect("every material texture transform validates");
        }
    }
}

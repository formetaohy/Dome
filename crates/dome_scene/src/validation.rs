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
                .validate(|clip| self.animation_index(clip).is_some())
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
            if let Some(parent) = node.parent.as_deref()
                && self.node_index(parent).is_none()
            {
                return Err(format!(
                    "{what} parents {} to {parent}, which it does not hold",
                    node.id,
                ));
            }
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
    if let Some(model) = node.model()
        && scene.model_index(model.as_str()).is_none()
    {
        return Err(format!(
            "{what} instances the node {} through the model {model}, which it does not hold",
            node.id,
        ));
    }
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
        if entry.node.is_empty() || !valid_id(&entry.node) {
            return Err(format!(
                "{what} holds the override node {} of {}",
                entry.node, node.id,
            ));
        }
        if entry.path.is_empty() || entry.path == "parent" {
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
        if scene.schema.spec(name).is_none() {
            return Err(format!(
                "{what} holds the component {name} on node {}, which its schema does not hold",
                node.id,
            ));
        }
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
            if scene.model_index(model.as_str()).is_none() {
                return Err(format!(
                    "{what} holds the image {} from the model {model}, which it does not hold",
                    image.id,
                ));
            }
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
    if scene
        .model_index(animation.asset.model_of().as_str())
        .is_none()
    {
        return Err(format!(
            "{what} holds the animation {} from the model {}, which it does not hold",
            animation.id,
            animation.asset.model_of(),
        ));
    }
    for target in animation.asset.targets() {
        if scene.node_index(target.as_str()).is_none()
            && scene.material_index(target.as_str()).is_none()
        {
            return Err(format!(
                "{what} holds the animation {} of target {target}, which it does not hold",
                animation.id,
            ));
        }
    }
    Ok(())
}

fn mesh_rule(scene: &Scene, mesh: &MeshEntry, what: &str) -> Result<(), String> {
    if mesh.asset.is_empty() {
        return Err(format!("{what} holds the mesh {} of no vertex", mesh.id));
    }
    if let Some((model, ..)) = mesh.asset.model_of()
        && scene.model_index(model.as_str()).is_none()
    {
        return Err(format!(
            "{what} holds the mesh {} from the model {model}, which it does not hold",
            mesh.id,
        ));
    }
    Ok(())
}

fn material_rule(scene: &Scene, material: &MaterialEntry, what: &str) -> Result<(), String> {
    if !(0.0..=1.0).contains(&material.asset.alpha) {
        return Err(format!(
            "{what} holds the material {} of alpha {}",
            material.id, material.asset.alpha,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.alpha_cutoff) {
        return Err(format!(
            "{what} holds the material {} of alpha cutoff {}",
            material.id, material.asset.alpha_cutoff,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.metallic) {
        return Err(format!(
            "{what} holds the material {} of metallic {}",
            material.id, material.asset.metallic,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.roughness) {
        return Err(format!(
            "{what} holds the material {} of roughness {}",
            material.id, material.asset.roughness,
        ));
    }
    if !material.asset.normal_scale.is_finite() {
        return Err(format!(
            "{what} holds the material {} of normal scale {}",
            material.id, material.asset.normal_scale,
        ));
    }
    if !material.asset.emissive_strength.is_finite() || material.asset.emissive_strength < 0.0 {
        return Err(format!(
            "{what} holds the material {} of emissive strength {}",
            material.id, material.asset.emissive_strength,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.clearcoat)
        || !(0.0..=1.0).contains(&material.asset.clearcoat_roughness)
    {
        return Err(format!(
            "{what} holds the material {} of clearcoat {} and clearcoat roughness {}",
            material.id, material.asset.clearcoat, material.asset.clearcoat_roughness,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.dielectric) {
        return Err(format!(
            "{what} holds the material {} of dielectric reflectance {}",
            material.id, material.asset.dielectric,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.specular)
        || !(0.0..=1.0).contains(&material.asset.sheen_roughness)
        || !(0.0..=1.0).contains(&material.asset.anisotropy)
    {
        return Err(format!(
            "{what} holds the material {} of specular {} sheen roughness {} anisotropy {}",
            material.id,
            material.asset.specular,
            material.asset.sheen_roughness,
            material.asset.anisotropy,
        ));
    }
    if !(material.asset.specular_color.x >= 0.0
        && material.asset.specular_color.y >= 0.0
        && material.asset.specular_color.z >= 0.0
        && material.asset.specular_color.x.is_finite()
        && material.asset.specular_color.y.is_finite()
        && material.asset.specular_color.z.is_finite())
    {
        return Err(format!(
            "{what} holds the material {} of specular color {:?}",
            material.id, material.asset.specular_color,
        ));
    }
    if !material.asset.clearcoat_normal_scale.is_finite() {
        return Err(format!(
            "{what} holds the material {} of clearcoat normal scale {}",
            material.id, material.asset.clearcoat_normal_scale,
        ));
    }
    if !material.asset.anisotropy_rotation.is_finite() {
        return Err(format!(
            "{what} holds the material {} of anisotropy rotation {}",
            material.id, material.asset.anisotropy_rotation,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.transmission)
        || !material.asset.ior.is_finite()
        || material.asset.ior < 1.0
        || !material.asset.thickness.is_finite()
        || material.asset.thickness < 0.0
        || material.asset.attenuation_distance.is_nan()
        || material.asset.attenuation_distance <= 0.0
    {
        return Err(format!(
            "{what} holds the material {} of transmission {} at index of refraction {} and thickness {} over attenuation distance {}",
            material.id,
            material.asset.transmission,
            material.asset.ior,
            material.asset.thickness,
            material.asset.attenuation_distance,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.iridescence)
        || !material.asset.iridescence_ior.is_finite()
        || material.asset.iridescence_ior < 1.0
        || !material.asset.iridescence_thickness_minimum.is_finite()
        || material.asset.iridescence_thickness_minimum < 0.0
        || !material.asset.iridescence_thickness_maximum.is_finite()
        || material.asset.iridescence_thickness_maximum < 0.0
    {
        return Err(format!(
            "{what} holds the material {} of iridescence {} at index of refraction {} over thickness {}..{}",
            material.id,
            material.asset.iridescence,
            material.asset.iridescence_ior,
            material.asset.iridescence_thickness_minimum,
            material.asset.iridescence_thickness_maximum,
        ));
    }
    if !material.asset.dispersion.is_finite() || material.asset.dispersion < 0.0 {
        return Err(format!(
            "{what} holds the material {} of dispersion {}",
            material.id, material.asset.dispersion,
        ));
    }
    if !(0.0..=1.0).contains(&material.asset.occlusion_strength) {
        return Err(format!(
            "{what} holds the material {} of occlusion strength {}",
            material.id, material.asset.occlusion_strength,
        ));
    }
    for (name, color) in [
        ("base color", material.asset.base_color),
        ("emissive", material.asset.emissive),
        ("sheen color", material.asset.sheen_color),
        ("attenuation color", material.asset.attenuation_color),
    ] {
        if !(0.0..=1.0).contains(&color.x)
            || !(0.0..=1.0).contains(&color.y)
            || !(0.0..=1.0).contains(&color.z)
        {
            return Err(format!(
                "{what} holds the material {} of {name} {color:?} outside the unit cube",
                material.id,
            ));
        }
    }
    for held in material.asset.textures().into_iter().flatten() {
        if scene.image_index(held.image.as_str()).is_none() {
            return Err(format!(
                "{what} samples the image {}, which it does not hold",
                held.image,
            ));
        }
    }
    Ok(())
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

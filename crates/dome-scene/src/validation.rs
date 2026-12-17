use crate::animation::AnimationEntry;
use crate::component::ReferenceKind;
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
            if self.is_catalog_asset(ReferenceKind::Graph, &graph.id) {
                continue;
            }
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
            if self.is_catalog_asset(ReferenceKind::Image, &image.id) {
                continue;
            }
            image_rule(self, image, what)?;
        }
        for sound in self.sounds.iter() {
            if self.is_catalog_asset(ReferenceKind::Sound, &sound.id) {
                continue;
            }
            sound_rule(self, sound, what)?;
        }
        for environment in self.environments.iter() {
            if self.is_catalog_asset(ReferenceKind::Environment, &environment.id) {
                continue;
            }
            environment_rule(self, environment, what)?;
        }
        for skin in self.skins.iter() {
            if self.is_catalog_asset(ReferenceKind::Skin, &skin.id) {
                continue;
            }
            skin_rule(self, skin, what)?;
        }
        for animation in self.animations.iter() {
            if self.is_catalog_asset(ReferenceKind::Animation, &animation.id) {
                continue;
            }
            animation_rule(self, animation, what)?;
        }
        for mesh in self.meshes.iter() {
            if self.is_catalog_asset(ReferenceKind::Mesh, &mesh.id) {
                continue;
            }
            mesh_rule(self, mesh, what)?;
        }
        for material in self.materials.iter() {
            if self.is_catalog_asset(ReferenceKind::Material, &material.id) {
                continue;
            }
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
    let node_what = format!("the node {}", node.id);
    crate::check_structured(
        scene,
        &crate::schema::access("scene.node"),
        node,
        &node_what,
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
    let override_access = crate::schema::access("scene.override");
    for entry in node.overrides() {
        let override_what = format!(
            "the override {}\\.{} of node {}",
            entry.node, entry.path, node.id
        );
        if entry.node.is_empty() || entry.path.is_empty() || entry.path == "parent" {
            return Err(format!(
                "{what} holds the override {}\\.{} of {}",
                entry.node, entry.path, node.id,
            ));
        }
        crate::check_field_typed(
            override_access.field("node"),
            &crate::FieldValue::Text(entry.node.clone()),
            &[],
            &override_what,
        )?;
        crate::check_field_typed(
            override_access.field("path"),
            &crate::FieldValue::Text(entry.path.clone()),
            &[],
            &override_what,
        )?;
        crate::check_field_typed(
            override_access.field("value"),
            &crate::FieldValue::Value(entry.value.clone()),
            &[],
            &override_what,
        )?;
        let target = format!("{}_{}", node.id, entry.node);
        if scene.node_index(&target).is_none() {
            return Err(format!(
                "{what} holds the override {}\\.{} of node {}, which names the node {}, which the scene does not hold",
                entry.node, entry.path, node.id, target,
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

fn check_entry(
    scene: &Scene,
    entry: &str,
    value: &impl crate::StructuredEntry,
    what: &str,
) -> Result<(), String> {
    crate::check_structured(scene, &crate::asset_schema::access(entry), value, what)
}

fn image_rule(scene: &Scene, image: &ImageEntry, what: &str) -> Result<(), String> {
    let entry_what = format!("the image {} of {what}", image.id);
    check_entry(scene, "images", image, &entry_what)?;
    if let ImageSource::Path(path) = &image.source
        && !Folder::Asset.holds(path)
    {
        return Err(format!(
            "{what} holds the image {} of path {} outside the assets folder",
            image.id,
            path.display(),
        ));
    }
    Ok(())
}

fn sound_rule(scene: &Scene, sound: &SoundEntry, what: &str) -> Result<(), String> {
    let entry_what = format!("the sound {} of {what}", sound.id);
    check_entry(scene, "sounds", sound, &entry_what)?;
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
    scene: &Scene,
    environment: &EnvironmentEntry,
    what: &str,
) -> Result<(), String> {
    let entry_what = format!("the environment {} of {what}", environment.id);
    check_entry(scene, "environments", environment, &entry_what)?;
    if let Some(atmosphere) = environment.atmosphere() {
        crate::check_structured(
            scene,
            &crate::asset_schema::access("environment.atmosphere"),
            atmosphere,
            &format!("the atmosphere of {entry_what}"),
        )?;
    }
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
    let entry_what = format!("the animation {} of {what}", animation.id);
    check_entry(scene, "animations", animation, &entry_what)
}

fn mesh_rule(scene: &Scene, mesh: &MeshEntry, what: &str) -> Result<(), String> {
    if mesh.asset.is_empty() {
        return Err(format!("{what} holds the mesh {} of no vertex", mesh.id));
    }
    let entry_what = format!("the mesh {} of {what}", mesh.id);
    check_entry(scene, "meshes", mesh, &entry_what)
}

fn material_rule(scene: &Scene, material: &MaterialEntry, what: &str) -> Result<(), String> {
    let what = format!("the material {} of {what}", material.id);
    check_entry(scene, "materials", material, &what)?;
    let transform_access = crate::asset_schema::access("material.texture_transform");
    for slot in dome_material::TextureSlot::ALL {
        if let Some(texture) = material.asset.texture(slot) {
            crate::check_structured(
                scene,
                &transform_access,
                &texture.transform,
                &format!("the {} transform of {what}", slot.name()),
            )?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AnimationAsset, FieldValue, ImageId, InstanceOverride, MaterialTexture, MeshAsset, ModelId,
        NodeId, Shape, StructuredEntry, Value,
    };
    use dome_material::{TextureCoordinate, TextureTransform};
    use dome_math::Vec2;
    use std::sync::Arc;

    struct EmptySchema;

    impl crate::Schema for EmptySchema {
        fn specs(&self) -> &[&'static crate::ComponentSpec] {
            &[]
        }

        fn spec(&self, _name: &str) -> Option<&'static crate::ComponentSpec> {
            None
        }

        fn parse(
            &self,
            _name: &str,
            _value: dome_toml::Toml,
            _what: &str,
        ) -> Result<Box<dyn crate::component::Component>, String> {
            Err(String::from("the empty schema holds no components"))
        }

        fn create(
            &self,
            _scene: &Scene,
            _name: &str,
        ) -> Result<Box<dyn crate::component::Component>, String> {
            Err(String::from("the empty schema holds no components"))
        }
    }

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

    fn visited(entry: &impl StructuredEntry) -> Vec<&'static str> {
        let mut fields = Vec::new();
        entry.visit_fields(&mut fields);
        let mut names = fields.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        names
    }

    fn declared(entry: &str) -> Vec<&'static str> {
        let mut names = crate::asset_schema::declared_fields(entry);
        names.sort_unstable();
        names
    }

    fn declared_scene(entry: &str) -> Vec<&'static str> {
        let mut names = crate::schema::declared_fields(entry);
        names.sort_unstable();
        names
    }

    #[test]
    fn structured_entries_cover_their_schema_fields() {
        let mut image_names = visited(&ImageEntry::new("i", "assets/a.png"));
        image_names.extend(visited(&ImageEntry::embedded("i", ModelId::new("m"), 0)));
        image_names.sort_unstable();
        image_names.dedup();
        assert_eq!(image_names, declared("images"));
        assert_eq!(
            visited(&AnimationEntry::new(
                "a",
                AnimationAsset::model(ModelId::new("m"), 0, vec![NodeId::new("n")]),
            )),
            declared("animations")
        );
        let mut mesh_names = visited(&MeshEntry::new("s", MeshAsset::shape(Shape::Cube)));
        mesh_names.extend(visited(&MeshEntry::new(
            "v",
            MeshAsset::vertices(Vec::new()),
        )));
        mesh_names.extend(visited(&MeshEntry::new(
            "m",
            MeshAsset::model(ModelId::new("file"), 0, 0),
        )));
        mesh_names.sort_unstable();
        mesh_names.dedup();
        assert_eq!(mesh_names, declared("meshes"));
        let mut node = Node::new("n");
        node.parent = Some(String::from("p"));
        node.prefab = Some(std::path::PathBuf::from("prefabs/a.toml"));
        node.model = Some(ModelId::new("m"));
        node.overrides = vec![InstanceOverride {
            node: String::from("c"),
            path: String::from("transform.translation"),
            value: Value::Number(0.0),
        }];
        node.additions = vec![Node::new("child")];
        node.removals = vec![String::from("child")];
        assert_eq!(visited(&node), declared_scene("scene.node"));
        assert_eq!(
            visited(&InstanceOverride {
                node: String::from("n"),
                path: String::from("transform.translation"),
                value: Value::Number(0.0),
            }),
            declared_scene("scene.override")
        );
        assert_eq!(visited(&full_material()), declared("materials"));
        assert_eq!(
            visited(&SoundEntry::new("s", "assets/a.wav")),
            declared("sounds")
        );
        let mut environment_names = visited(&EnvironmentEntry::new("e", "assets/a.hdr"));
        environment_names.extend(visited(&EnvironmentEntry::with_atmosphere(
            "e",
            crate::Atmosphere::default(),
        )));
        environment_names.extend(visited(&EnvironmentEntry::captured("e")));
        environment_names.sort_unstable();
        environment_names.dedup();
        assert_eq!(environment_names, declared("environments"));
        assert_eq!(
            visited(&crate::Atmosphere::default()),
            declared("environment.atmosphere")
        );
        let transform = TextureTransform {
            offset: Vec2::new(0.25, 0.5),
            rotation: 0.5,
            scale: Vec2::new(2.0, 3.0),
        };
        assert_eq!(visited(&transform), declared("material.texture_transform"));
        let vertex = dome_render::Vertex {
            position: [0.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
            color: [1.0; 4],
            tangent: [0.0; 4],
        };
        assert_eq!(visited(&vertex), declared("mesh.vertex"));
    }

    #[test]
    fn atmosphere_fields_and_defaults_match_the_runtime_type() {
        use crate::StructuredEntry;
        use dome_render::environment::Atmosphere;
        let atmosphere = Atmosphere::default();
        atmosphere.validate().unwrap();
        let access = crate::asset_schema::access("environment.atmosphere");
        for (name, value) in {
            let mut fields = Vec::new();
            atmosphere.visit_fields(&mut fields);
            fields
        } {
            access
                .check(name, &value, &format!("the default {name}"))
                .expect("every default atmosphere field fits the schema");
        }
        let expected = [
            ("sun_elevation", atmosphere.sun_elevation),
            ("sun_azimuth", atmosphere.sun_azimuth),
            ("sun_intensity", atmosphere.sun_intensity),
            ("rayleigh", atmosphere.rayleigh),
            ("mie", atmosphere.mie),
            ("mie_anisotropy", atmosphere.mie_anisotropy),
            ("ozone", atmosphere.ozone),
            ("altitude", atmosphere.altitude),
        ];
        for (name, value) in expected {
            let default = crate::asset_schema::default_value("environment.atmosphere", name)
                .unwrap_or_else(|| panic!("the schema defaults {name}"));
            assert_eq!(
                default.f32_value(name).unwrap(),
                value,
                "the default {name} matches the runtime default"
            );
        }
        let default = crate::asset_schema::default_value("environment.atmosphere", "ground_albedo")
            .expect("the schema defaults ground_albedo");
        let albedo = default
            .array_items("ground albedo")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("ground albedo").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(albedo, atmosphere.ground_albedo.to_array());
        let parsed = crate::parse::atmosphere_asset(
            dome_toml::Toml::object(std::iter::empty::<(&str, dome_toml::Toml)>()),
            "the atmosphere",
        )
        .expect("an empty atmosphere takes its defaults");
        assert_eq!(parsed, atmosphere);
    }

    #[test]
    fn structured_fields_validate_against_schema_metadata() {
        let images = crate::asset_schema::access("images");
        let error = images
            .check(
                "model",
                &FieldValue::Text(String::from("bad id")),
                "the model of the image",
            )
            .expect_err("a reference id holds no space");
        assert!(error.contains("model"), "{error}");
        let materials = crate::asset_schema::access("materials");
        materials
            .check(
                "base_color",
                &FieldValue::Vector(vec![0.2, 0.4, 0.6]),
                "the base color",
            )
            .expect("a three dimensional color fits");
        let error = materials
            .check(
                "base_color",
                &FieldValue::Vector(vec![0.2, 0.4]),
                "the base color",
            )
            .expect_err("a two dimensional color fits no vector of three");
        assert!(error.contains("base color"), "{error}");
        let error = materials
            .check("alpha", &FieldValue::Number(2.0), "the alpha")
            .expect_err("an alpha above one lies outside its range");
        assert!(error.contains("alpha"), "{error}");
        let node = crate::schema::access("scene.node");
        let error = node
            .check(
                "parent",
                &FieldValue::Text(String::from("bad id")),
                "the parent",
            )
            .expect_err("a parent reference holds no space");
        assert!(error.contains("parent"), "{error}");
        let atmosphere = crate::asset_schema::access("environment.atmosphere");
        let error = atmosphere
            .check(
                "sun_intensity",
                &FieldValue::Number(0.0),
                "the sun intensity",
            )
            .expect_err("an atmosphere sun intensity below zero lies outside its range");
        assert!(error.contains("sun intensity"), "{error}");
        let environment = crate::asset_schema::access("environments");
        let error = environment
            .check(
                "capture",
                &FieldValue::Text(String::from("yes")),
                "the capture",
            )
            .expect_err("a capture flag holds no text");
        assert!(error.contains("capture"), "{error}");
    }

    #[test]
    fn material_rule_validates_every_texture_transform() {
        let entry = full_material();
        let fields = {
            let mut fields = Vec::new();
            entry.visit_fields(&mut fields);
            fields
        };
        let mut transforms = 0;
        for slot in dome_material::TextureSlot::ALL {
            let name = format!("{}_transform", slot.name());
            let transform = fields
                .iter()
                .find(|(held, _)| *held == name)
                .expect("the material visits every texture transform");
            assert_eq!(transform.1, FieldValue::Object);
            transforms += 1;
        }
        assert_eq!(transforms, dome_material::TextureSlot::COUNT);
        let mut scene = Scene::new(".", Arc::new(EmptySchema));
        Arc::get_mut(&mut scene.images)
            .expect("the fresh scene owns its image table")
            .push(ImageEntry::new("img", "assets/a.png"));
        let what = "the material";
        material_rule(&scene, &entry, what).expect("every material texture transform validates");
        for (field, invalid) in [
            (
                "offset",
                TextureTransform {
                    offset: Vec2::new(f32::NAN, 0.0),
                    ..TextureTransform::IDENTITY
                },
            ),
            (
                "rotation",
                TextureTransform {
                    rotation: f32::INFINITY,
                    ..TextureTransform::IDENTITY
                },
            ),
            (
                "scale",
                TextureTransform {
                    scale: Vec2::new(f32::NEG_INFINITY, 1.0),
                    ..TextureTransform::IDENTITY
                },
            ),
        ] {
            let mut asset = entry.asset.clone();
            asset.textures[dome_material::TextureSlot::BaseColor.index()] =
                Some(MaterialTexture::new(ImageId::new("img")).transform(invalid));
            let error = material_rule(&scene, &MaterialEntry::new("m", asset), what)
                .expect_err("an invalid transform field is rejected");
            assert!(error.contains(field), "{error}");
        }
    }
}

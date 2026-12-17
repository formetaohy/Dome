use crate::component::NodeComponents;
mod animation;
mod audio_bus;
mod audio_compressor;
mod audio_filter;
mod audio_listener;
mod audio_reverb;
mod audio_source;
mod body;
mod camera;
mod character;
mod collider;
mod directional_light;
mod environment;
mod hidden;
mod joint;
mod mesh;
mod point_light;
mod skin;
mod spot_light;

use crate::assets::Assets;
use crate::body::BodyRef;
use crate::character::CharacterRef;
use crate::collider::ColliderRef;
use crate::component::{Erased, Runtime, SceneComponent, runtime};
use crate::joint::JointRef;
use crate::node::{AnimationRef, MeshRef, SkinRef};
pub use audio_bus::AudioBusRef;
pub use audio_compressor::AudioCompressorRef;
pub use audio_filter::AudioFilterRef;
pub use audio_listener::AudioListenerRef;
pub use audio_reverb::AudioReverbRef;
pub use audio_source::AudioSourceRef;
pub use camera::CAMERA;
use dome_ecs::{Access, Entity, Hidden, World};
use dome_render::{Camera, DirectionalLight, PointLight, SpotLight};
use dome_scene::Node;
use dome_scene::Scene;
use dome_scene::Value;
use dome_scene::field::Axis;
use dome_scene::valid_id;
use dome_scene::{Component, ComponentSpec, RuntimeAccess, Schema};
use dome_toml::Toml;

type WorldWriter = fn(&mut World, Entity, &str, Option<Axis>, &Value) -> Result<(), String>;
type ComponentParser = fn(Toml, &str) -> Result<Box<dyn Component>, String>;

pub(crate) struct ComponentRegistration {
    pub(crate) spec: &'static ComponentSpec,
    create: fn(&Scene) -> Result<Box<dyn Component>, String>,
    parse: ComponentParser,
    observe: fn(&World, Entity) -> Option<Box<dyn Component>>,
    remove: fn(&mut World, Entity),
    write_world: WorldWriter,
    pub(crate) runtime: for<'a> fn(&'a dyn Component) -> &'a dyn Runtime,
    pub(crate) access: Access,
}

pub struct Registry {
    registrations: Vec<ComponentRegistration>,
    specs: Vec<&'static ComponentSpec>,
}

impl Registry {
    pub fn new() -> Self {
        Self {
            registrations: Vec::new(),
            specs: Vec::new(),
        }
    }

    pub fn register<T: SceneComponent>(&mut self) -> &mut Self {
        let spec = T::SPEC;
        assert!(
            valid_id(spec.name),
            "the component {} holds no letter, digit, _ or -",
            spec.name,
        );
        assert!(
            self.registration(spec.name).is_none(),
            "the registry holds the component {} twice",
            spec.name,
        );
        for field in spec.fields {
            if let Some(domain) = field.domain {
                assert!(
                    spec.domains.iter().any(|held| held.name == domain),
                    "the {} component declares no domain {domain} for its field {}",
                    spec.name,
                    field.name,
                );
            }
            if let Some(default) = field.default {
                dome_scene::check_field_value(
                    &field.metadata(),
                    &default.toml(),
                    spec.domains,
                    &format!("the default {} of the {} component", field.name, spec.name),
                )
                .unwrap_or_else(|error| panic!("{error}"));
            }
        }
        for field in spec.runtime_fields {
            if let Some(domain) = field.domain {
                assert!(
                    spec.domains.iter().any(|held| held.name == domain),
                    "the {} component declares no domain {domain} for its runtime field {}",
                    spec.name,
                    field.pattern,
                );
            }
        }
        let mut names = Vec::new();
        for access in T::ACCESS {
            assert!(
                spec.observed_field(access.name).is_some(),
                "the {} component access table names the unknown field {}",
                spec.name,
                access.name,
            );
            assert!(
                !names.contains(&access.name),
                "the {} component access table names the field {} twice",
                spec.name,
                access.name,
            );
            names.push(access.name);
        }
        let mut expected = spec
            .fields
            .iter()
            .map(|field| field.name)
            .chain(
                spec.runtime_fields
                    .iter()
                    .filter(|field| !field.pattern.ends_with(".*"))
                    .map(|field| field.pattern),
            )
            .chain(spec.observed_derived.iter().map(|field| field.name))
            .collect::<Vec<_>>();
        expected.sort_unstable();
        expected.dedup();
        names.sort_unstable();
        assert_eq!(
            names, expected,
            "the {} component access table misses or adds a field",
            spec.name,
        );
        self.specs.push(spec);
        self.registrations.push(ComponentRegistration {
            spec,
            create: create::<T>,
            parse: parse::<T>,
            observe: observe::<T>,
            remove: T::remove,
            write_world: T::write_world,
            runtime: runtime::<T>,
            access: T::world_access(Access::new()),
        });
        self
    }

    pub(crate) fn access(&self) -> Access {
        self.registrations
            .iter()
            .fold(Access::new(), |access, registration| {
                access.merge(&registration.access)
            })
    }

    pub fn components(&self) -> &[&'static ComponentSpec] {
        &self.specs
    }

    pub fn runtime_paths(&self, access: RuntimeAccess) -> Vec<String> {
        self.registrations
            .iter()
            .flat_map(|registration| {
                registration
                    .spec
                    .runtime_fields
                    .iter()
                    .filter(move |field| field.access == access)
                    .map(move |field| format!("{}.{}", registration.spec.name, field.pattern))
            })
            .collect()
    }

    pub(crate) fn check(&self, scene: &Scene) {
        assert_eq!(
            self.registrations.len(),
            scene.schema().specs().len(),
            "a synced scene holds the components its registry lists",
        );
        for registration in &self.registrations {
            let spec = scene.schema().spec(registration.spec.name);
            assert!(
                spec.is_some_and(|spec| std::ptr::eq(spec, registration.spec)),
                "the scene and its sync disagree about the {} component",
                registration.spec.name,
            );
        }
    }
    pub(crate) fn registration(&self, name: &str) -> Option<&ComponentRegistration> {
        self.registrations
            .iter()
            .find(|registration| registration.spec.name == name)
    }

    pub(crate) fn registrations(&self) -> &[ComponentRegistration] {
        &self.registrations
    }

    pub fn validate_node(
        &self,
        scene: &Scene,
        node: &Node,
        template_id: &str,
    ) -> Result<(), String> {
        for (name, component) in node.components() {
            if matches!(name, "joint" | "skin" | "animation") {
                return Err(format!(
                    "the runtime node {} holds the {name} component, which needs the scene it belongs to",
                    node.id,
                ));
            }
            if self.registration(name).is_none() {
                return Err(format!(
                    "the node {} holds the component {name}, which the registry does not hold",
                    node.id,
                ));
            }
            component.validate(scene, template_id)?;
        }
        Ok(())
    }

    pub fn install_node(
        &self,
        scene: &Scene,
        node: &Node,
        template_id: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        for (_, component) in node.components() {
            let registration = self
                .registration(component.name())
                .expect("a validated component stays in the registry");
            (registration.runtime)(component).replace(scene, template_id, world, entity, assets);
        }
    }

    pub(crate) fn observe(
        &self,
        name: &str,
        world: &World,
        entity: Entity,
    ) -> Option<Box<dyn Component>> {
        let registration = self.registration(name)?;
        (registration.observe)(world, entity)
    }

    pub(crate) fn remove(&self, name: &str, world: &mut World, entity: Entity) {
        if let Some(registration) = self.registration(name) {
            (registration.remove)(world, entity);
        }
    }

    pub(crate) fn write_world(
        &self,
        name: &str,
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let registration = self
            .registration(name)
            .ok_or_else(|| format!("the scene holds no component {name}"))?;
        let runtime = registration
            .spec
            .runtime_field(field)
            .ok_or_else(|| format!("the runtime {name} holds no property {field}"))?;
        if runtime.access != RuntimeAccess::Writable {
            return Err(format!("the runtime property {name}.{field} is read-only"));
        }
        let property = match axis {
            None => format!("{name}.{field}"),
            Some(Axis::X) => format!("{name}.{field}.x"),
            Some(Axis::Y) => format!("{name}.{field}.y"),
            Some(Axis::Z) => format!("{name}.{field}.z"),
        };
        crate::validate::check_field(
            &runtime.metadata(),
            registration.spec.domains,
            value,
            axis,
            &format!("the runtime property {property}"),
        )?;
        if !runtime.references.is_empty() {
            let id = value.text()?;
            if !id.is_empty() {
                let nodes = world.resource::<crate::install::NodeMap>().ok_or_else(|| {
                    format!("the runtime holds no scene to resolve the {name}.{field} {id}")
                })?;
                if !runtime
                    .references
                    .iter()
                    .any(|kind| nodes.scene().holds_reference(*kind, id))
                {
                    let names = runtime
                        .references
                        .iter()
                        .map(|kind| kind.name())
                        .collect::<Vec<_>>()
                        .join(" or ");
                    return Err(format!(
                        "the runtime property {name}.{field} names the {names} {id}, which the scene does not hold"
                    ));
                }
            }
        }
        (registration.write_world)(world, entity, field, axis, value)
    }
}

impl Schema for Registry {
    fn specs(&self) -> &[&'static ComponentSpec] {
        &self.specs
    }

    fn spec(&self, name: &str) -> Option<&'static ComponentSpec> {
        self.registration(name)
            .map(|registration| registration.spec)
    }

    fn parse(&self, name: &str, value: Toml, what: &str) -> Result<Box<dyn Component>, String> {
        let registration = self
            .registration(name)
            .ok_or_else(|| format!("{what} holds the unknown component {name}"))?;
        crate::validate::check_component_toml(registration.spec, &value, what)?;
        (registration.parse)(value, what)
    }

    fn create(&self, scene: &Scene, name: &str) -> Result<Box<dyn Component>, String> {
        let registration = self
            .registration(name)
            .ok_or_else(|| format!("the scene holds no component {name}"))?;
        (registration.create)(scene)
    }

    fn expand_model(
        &self,
        instance: &dome_scene::Node,
        model: &dome_scene::ModelEntry,
        held: &dome_gltf::Model,
    ) -> Result<dome_scene::ModelExpansion, String> {
        crate::model::expand(instance, model, held)
    }

    fn expand_nodes(&self, nodes: Vec<dome_scene::Node>) -> Result<Vec<dome_scene::Node>, String> {
        let mut used: std::collections::HashSet<String> =
            nodes.iter().map(|node| node.id.clone()).collect();
        let mut out = Vec::with_capacity(nodes.len());
        for mut node in nodes {
            let held = node
                .component::<MeshRef>()
                .cloned()
                .filter(|held| !held.instances.is_empty());
            let Some(held) = held else {
                out.push(node);
                continue;
            };
            node.remove_component("mesh");
            let skin = node.component_by_name("skin").map(|held| held.clone_box());
            node.remove_component("skin");
            let host = node.id.clone();
            let owner = node.owner().map(str::to_owned);
            out.push(node);
            for (at, instance) in held.instances.iter().enumerate() {
                let mut child = dome_scene::Node::new(unique(&format!("{host}_i{at}"), &mut used));
                child.parent = Some(host.clone());
                child.set_transform(instance.transform);
                if let Some(owner) = &owner {
                    child.set_owner(owner.as_str());
                }
                let mut mesh_ref = held.clone();
                mesh_ref.tint = instance.tint;
                mesh_ref.instances = Vec::new();
                child.insert_component(Box::new(Erased(mesh_ref)));
                if let Some(skin) = &skin {
                    child.insert_component(skin.clone_box());
                }
                out.push(child);
            }
        }
        Ok(out)
    }
    fn validate(&self, scene: &Scene) -> Result<(), String> {
        self.validate_buses(scene)?;
        self.validate_camera(scene)?;
        self.validate_selection(scene)?;
        self.validate_skins(scene)
    }
}

fn unique(candidate: &str, used: &mut std::collections::HashSet<String>) -> String {
    if used.insert(candidate.to_owned()) {
        return candidate.to_owned();
    }
    for suffix in 1.. {
        let next = format!("{candidate}_{suffix}");
        if used.insert(next.clone()) {
            return next;
        }
    }
    unreachable!("an unbounded suffix search always finds a free name")
}

impl Registry {
    fn validate_buses(&self, scene: &Scene) -> Result<(), String> {
        let links = scene
            .nodes()
            .iter()
            .filter_map(|node| {
                node.component::<AudioBusRef>()
                    .map(|bus| dome_audio::BusLink {
                        id: node.id.as_str(),
                        parent: bus.parent.as_ref().map(|parent| parent.as_str()),
                        send: bus.send.as_ref().map(|send| send.as_str()),
                    })
            })
            .collect::<Vec<_>>();
        dome_audio::validate_buses(&links)
    }

    fn validate_camera(&self, scene: &Scene) -> Result<(), String> {
        if scene.is_prefab() {
            return Ok(());
        }
        let visible = scene.nodes().iter().enumerate().any(|(index, node)| {
            node.component::<Camera>().is_some() && !effectively_hidden(scene, index)
        });
        if visible {
            Ok(())
        } else {
            Err(String::from(
                "the scene holds no visible camera, so it renders no view",
            ))
        }
    }

    fn validate_selection(&self, scene: &Scene) -> Result<(), String> {
        if scene.is_prefab() {
            return Ok(());
        }
        let mut listeners = 0;
        let mut spatial_sources = 0;
        for (index, node) in scene.nodes().iter().enumerate() {
            if effectively_hidden(scene, index) {
                continue;
            }
            if node.component::<AudioListenerRef>().is_some() {
                listeners += 1;
            }
            if node
                .component::<AudioSourceRef>()
                .is_some_and(|source| source.spatial)
            {
                spatial_sources += 1;
            }
        }
        if listeners > 1 {
            return Err(format!(
                "the scene holds {listeners} visible audio listeners, so only one of them can hear",
            ));
        }
        if spatial_sources > 0 && listeners == 0 {
            return Err(String::from(
                "the scene holds spatial audio sources but no visible audio listener, so they cannot be placed",
            ));
        }
        Ok(())
    }

    fn validate_skins(&self, scene: &Scene) -> Result<(), String> {
        for node in scene.nodes().iter() {
            let Some(skin) = node.component::<SkinRef>() else {
                continue;
            };
            let Some(mesh) = node.component::<MeshRef>() else {
                continue;
            };
            let Some(entry) = scene.mesh(mesh.mesh.as_str()) else {
                continue;
            };
            let Some(joints) = scene
                .skin(skin.skin.as_str())
                .map(|held| held.asset.joints().len())
            else {
                continue;
            };
            let Some(seen) = entry.asset.skin() else {
                return Err(format!(
                    "the node {} deforms the mesh {} through the skin {}, and the mesh holds no skin weight",
                    node.id, mesh.mesh, skin.skin,
                ));
            };
            if seen.joint_bound() as usize > joints {
                return Err(format!(
                    "the node {} deforms the mesh {} of the skin {} joint {joint_bound}, and the skin holds {joints} joints",
                    node.id,
                    mesh.mesh,
                    skin.skin,
                    joint_bound = seen.joint_bound() - 1,
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn effectively_hidden(scene: &Scene, index: usize) -> bool {
    scene.nodes()[index].has_component("hidden") || scene.ancestors_hold(index, "hidden")
}

pub(crate) fn holds_visible_collider(scene: &Scene, index: usize) -> bool {
    scene
        .subtree(index)
        .into_iter()
        .any(|at| scene.nodes()[at].has_component("collider") && !effectively_hidden(scene, at))
}

impl Default for Registry {
    fn default() -> Self {
        let mut registry = Self::new();
        registry
            .register::<Camera>()
            .register::<DirectionalLight>()
            .register::<crate::environment::EnvironmentRef>()
            .register::<PointLight>()
            .register::<SpotLight>()
            .register::<MeshRef>()
            .register::<SkinRef>()
            .register::<AnimationRef>()
            .register::<AudioBusRef>()
            .register::<AudioFilterRef>()
            .register::<AudioCompressorRef>()
            .register::<AudioReverbRef>()
            .register::<AudioSourceRef>()
            .register::<AudioListenerRef>()
            .register::<BodyRef>()
            .register::<ColliderRef>()
            .register::<CharacterRef>()
            .register::<JointRef>()
            .register::<Hidden>();
        registry
    }
}

fn create<T: SceneComponent>(scene: &Scene) -> Result<Box<dyn Component>, String> {
    T::create(scene).map(|component| Box::new(Erased(component)) as Box<dyn Component>)
}

fn parse<T: SceneComponent>(value: Toml, what: &str) -> Result<Box<dyn Component>, String> {
    Ok(Box::new(Erased(T::from_toml(value, what)?)))
}

fn observe<T: SceneComponent>(world: &World, entity: Entity) -> Option<Box<dyn Component>> {
    T::observe(world, entity).map(|component| Box::new(Erased(component)) as Box<dyn Component>)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_scene::Scene;
    use std::sync::Arc;

    fn parse(text: &str) -> Result<Scene, String> {
        let schema: Arc<dyn Schema> = Arc::new(Registry::default());
        Scene::parse(text, ".", "the test scene", schema)
    }

    const CAMERA: &str = "camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }\n";

    #[test]
    fn camera_under_a_hidden_parent_is_not_visible() {
        let text = format!(
            "format = \"dome_scene\"\nmodels = []\nmeshes = []\nmaterials = []\nimages = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n[[nodes]]\nid = \"root\"\nhidden = {{}}\n[[nodes]]\nid = \"child\"\nparent = \"root\"\n{CAMERA}[[nodes]]\nid = \"main\"\n{CAMERA}"
        );
        parse(&text).expect("a visible camera remains beside the hidden one");
    }

    #[test]
    fn a_scene_whose_only_camera_is_hidden_by_its_parent_fails() {
        let text = format!(
            "format = \"dome_scene\"\nmodels = []\nmeshes = []\nmaterials = []\nimages = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n[[nodes]]\nid = \"root\"\nhidden = {{}}\n[[nodes]]\nid = \"child\"\nparent = \"root\"\n{CAMERA}"
        );
        let error = parse(&text).expect_err("no camera renders");
        assert!(error.contains("no visible camera"), "{error}");
    }

    const HEADER: &str = "format = \"dome_scene\"\nmodels = []\nmeshes = []\nmaterials = []\nimages = []\nsounds = [{ id = \"beep\", path = \"assets/beep.wav\" }]\nenvironments = []\nanimations = []\ngraphs = []\n";
    const SPATIAL: &str = "audio_source = { sound = \"beep\", gain = 1.0, looping = false, spatial = true, min_distance = 1.0, max_distance = 50.0, pitch = 1.0, autoplay = true }\n";
    const FLAT: &str = "audio_source = { sound = \"beep\", gain = 1.0, looping = false, spatial = false, min_distance = 1.0, max_distance = 50.0, pitch = 1.0, autoplay = true }\n";

    #[test]
    fn spatial_sources_require_a_visible_listener() {
        let text = format!(
            "{HEADER}[[nodes]]\nid = \"main\"\n{CAMERA}[[nodes]]\nid = \"speaker\"\n{SPATIAL}"
        );
        let error = parse(&text).expect_err("spatial sources hear nowhere");
        assert!(error.contains("no visible audio listener"), "{error}");
    }

    #[test]
    fn spatial_sources_with_one_listener_validate() {
        let text = format!(
            "{HEADER}[[nodes]]\nid = \"main\"\n{CAMERA}audio_listener = {{}}\n[[nodes]]\nid = \"speaker\"\n{SPATIAL}"
        );
        parse(&text).expect("one listener places the spatial source");
    }

    #[test]
    fn two_visible_listeners_fail_validation() {
        let text = format!(
            "{HEADER}[[nodes]]\nid = \"main\"\n{CAMERA}audio_listener = {{}}\n[[nodes]]\nid = \"echo\"\naudio_listener = {{}}\n"
        );
        let error = parse(&text).expect_err("only one listener can hear");
        assert!(error.contains("only one of them can hear"), "{error}");
    }

    #[test]
    fn flat_sources_need_no_listener() {
        let text = format!(
            "{HEADER}[[nodes]]\nid = \"main\"\n{CAMERA}[[nodes]]\nid = \"speaker\"\n{FLAT}"
        );
        parse(&text).expect("a flat source plays without a listener");
    }

    #[test]
    fn multiple_views_lights_and_environments_validate() {
        let light = "directional_light = { color = [1.0, 1.0, 1.0], intensity = 1.0, shadow_distance = 100.0 }\n";
        let text = format!(
            "{HEADER}[[nodes]]\nid = \"left\"\n{CAMERA}{light}[[nodes]]\nid = \"right\"\ntransform = {{ translation = [1.0, 0.0, 0.0] }}\n{CAMERA}{light}"
        );
        parse(&text).expect("multiple views select their own camera and light");
    }

    #[test]
    fn dangling_component_references_fail_validation() {
        let text = "\
format = \"dome_scene\"
images = []
meshes = [{ id = \"cube\", shape = \"cube\" }]
materials = [{ id = \"grey\", base_color = [1.0, 1.0, 1.0], alpha = 1.0, alpha_mode = \"opaque\", alpha_cutoff = 0.5, metallic = 0.0, roughness = 0.6, normal_scale = 1.0, occlusion_strength = 1.0, emissive = [0.0, 0.0, 0.0] }]
nodes = [
  { id = \"main\", camera = { vertical_fov = 60.0, near = 0.1, far = 100.0 } },
  { id = \"cube\", mesh = { mesh = \"cube\", material = \"missing\", tint = [1.0, 1.0, 1.0] } },
]
";
        let error = parse(text).expect_err("a missing material fails validation");
        assert!(error.contains("missing"), "{error}");
        let text = "\
format = \"dome_scene\"
images = []
meshes = [{ id = \"cube\", shape = \"cube\" }]
materials = [{ id = \"grey\", base_color = [1.0, 1.0, 1.0], alpha = 1.0, alpha_mode = \"opaque\", alpha_cutoff = 0.5, metallic = 0.0, roughness = 0.6, normal_scale = 1.0, occlusion_strength = 1.0, emissive = [0.0, 0.0, 0.0] }]
nodes = [
  { id = \"main\", camera = { vertical_fov = 60.0, near = 0.1, far = 100.0 } },
  { id = \"floor\", collider = { shape = \"sphere\", mesh = \"missing\", radius = 1.0, half_extents = [1.0, 1.0, 1.0], half_height = 0.5, center = [0.0, 0.0, 0.0], friction = 0.5, restitution = 0.0, sensor = false, layer = 0, mask = 65535 } },
]
";
        let error = parse(text).expect_err("a missing mesh fails validation");
        assert!(error.contains("missing"), "{error}");
    }

    #[test]
    fn dangling_asset_references_fail_validation() {
        let material = "[[materials]]\nid = \"grey\"\nbase_color = [1.0, 1.0, 1.0]\nalpha = 1.0\nalpha_mode = \"opaque\"\nalpha_cutoff = 0.5\nmetallic = 0.0\nroughness = 0.6\nnormal_scale = 1.0\nocclusion_strength = 1.0\nemissive = [0.0, 0.0, 0.0]\n";
        let text = "format = \"dome_scene\"\nmodels = []\nimages = [{ id = \"img\", model = \"missing\", image = 0, min_filter = \"linear\", mag_filter = \"linear\", mip_filter = \"linear\", wrap_u = \"repeat\", wrap_v = \"repeat\" }]\nmeshes = []\nmaterials = []\nnodes = []\n";
        let error = parse(text).expect_err("the image model dangles");
        assert!(error.contains("missing"), "{error}");
        let text = "format = \"dome_scene\"\nmodels = []\nimages = []\nmeshes = [{ id = \"m\", model = \"missing\", mesh = 0, primitive = 0 }]\nmaterials = []\nnodes = []\n";
        let error = parse(text).expect_err("the mesh model dangles");
        assert!(error.contains("missing"), "{error}");
        let text = "format = \"dome_scene\"\nmodels = [{ id = \"m\", path = \"assets/m.glb\" }]\nimages = []\nmeshes = []\nmaterials = []\nanimations = [{ id = \"walk\", model = \"missing\", animation = 0, targets = [\"node\"] }]\nnodes = []\n";
        let error = parse(text).expect_err("the animation model dangles");
        assert!(error.contains("missing"), "{error}");
        let text = "format = \"dome_scene\"\nmodels = [{ id = \"m\", path = \"assets/m.glb\" }]\nimages = []\nmeshes = []\nmaterials = []\nanimations = [{ id = \"walk\", model = \"m\", animation = 0, targets = [\"ghost\"] }]\nnodes = []\n";
        let error = parse(text).expect_err("the animation target dangles");
        assert!(error.contains("ghost"), "{error}");
        let text = format!(
            "format = \"dome_scene\"\nmodels = []\nimages = []\nmeshes = []\nnodes = []\n{material}base_color_image = \"ghost\"\n"
        );
        let error = parse(&text).expect_err("the material image dangles");
        assert!(error.contains("ghost"), "{error}");
        let text = "format = \"dome_scene\"\nmodels = []\nimages = []\nmeshes = []\nmaterials = []\ngraphs = [{ id = \"g\", entry = \"idle\", states = [{ id = \"idle\", clip = \"ghost\", speed = 1.0, looped = true }] }]\nnodes = []\n";
        let error = parse(text).expect_err("the graph clip dangles");
        assert!(error.contains("ghost"), "{error}");
    }

    #[test]
    fn authored_instances_expand_to_child_nodes() {
        let text = format!(
            "format = \"dome_scene\"\nmodels = []\nimages = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n\
             [[meshes]]\nid = \"cube\"\nshape = \"cube\"\n\
             [[materials]]\nid = \"grey\"\nbase_color = [1, 1, 1]\nalpha = 1\nalpha_mode = \"opaque\"\nalpha_cutoff = 0.5\nmetallic = 0\nroughness = 0.5\nnormal_scale = 1\nocclusion_strength = 1\nemissive = [0, 0, 0]\n\
             [[nodes]]\nid = \"main\"\n{CAMERA}\
             [[nodes]]\nid = \"host\"\ntransform = {{ translation = [0.0, 1.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }}\n\
             mesh = {{ mesh = \"cube\", material = \"grey\", tint = [1.0, 1.0, 1.0], instances = [\
             {{ transform = {{ translation = [1.0, 0.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [2.0, 2.0, 2.0] }}, tint = [1.0, 0.0, 0.0] }}, \
             {{ tint = [0.0, 1.0, 0.0] }}] }}\n"
        );
        let scene = parse(&text).expect("the authored instances expand");
        let by_id = |id: &str| {
            scene
                .nodes()
                .iter()
                .find(|node| node.id == id)
                .unwrap_or_else(|| panic!("node {id} exists"))
        };
        let host = by_id("host");
        assert!(host.component_by_name("mesh").is_none());
        let first = by_id("host_i0");
        assert_eq!(first.parent.as_deref(), Some("host"));
        let first_mesh = first.component::<MeshRef>().expect("the child renders");
        assert_eq!(first_mesh.tint, dome_math::Vec3::new(1.0, 0.0, 0.0));
        assert!(first_mesh.instances.is_empty());
        assert_eq!(first.transform().translation.x, 1.0);
        assert_eq!(first.transform().scale.x, 2.0);
        let second = by_id("host_i1");
        let second_mesh = second.component::<MeshRef>().expect("the child renders");
        assert_eq!(second_mesh.tint, dome_math::Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(second.transform(), dome_math::Transform::IDENTITY);
    }

    fn sample_number(range: Option<dome_scene::FieldRange>) -> f32 {
        let Some(range) = range else {
            return 1.0;
        };
        match (range.min, range.max) {
            (Some(low), Some(high)) => low + (high - low) / 2.0,
            (Some(low), None) if range.min_exclusive => low * 2.0 + 1.0,
            (Some(low), None) => low + 1.0,
            (None, Some(high)) => high - 1.0,
            (None, None) => 1.0,
        }
    }

    fn sample_whole(range: Option<dome_scene::FieldRange>) -> u64 {
        let Some(range) = range else {
            return 0;
        };
        let low = range.min.unwrap_or(0.0);
        let high = range.max.unwrap_or(low);
        (low + (high - low) / 2.0).floor() as u64
    }

    fn sample_count(length: dome_scene::LengthRange) -> usize {
        let mut count = length.min().unwrap_or(1).max(1);
        if let Some(max) = length.max() {
            count = count.min(max);
        }
        if let Some(step) = length.multiple() {
            count = count.div_ceil(step) * step;
            if let Some(max) = length.max() {
                count = count.min(max / step * step);
            }
        }
        count
    }

    fn sample_field(spec: &dome_scene::ComponentSpec, field: &dome_scene::ComponentField) -> Toml {
        let metadata = field.metadata();
        match metadata.kind {
            dome_scene::FieldType::Bool => Toml::boolean(true),
            dome_scene::FieldType::Number => Toml::from(sample_number(metadata.range)),
            dome_scene::FieldType::Whole => Toml::whole(sample_whole(metadata.range)),
            dome_scene::FieldType::Text => {
                if let Some(domain) = metadata.domain {
                    let values = dome_scene::enum_values(spec.domains, domain);
                    Toml::string(values[0])
                } else {
                    Toml::string("sample")
                }
            }
            dome_scene::FieldType::Vector(size) => {
                let value = Toml::from(sample_number(metadata.range));
                Toml::array((0..size.count()).map(|_| value.clone()).collect())
            }
            dome_scene::FieldType::Numbers(length) => {
                let value = Toml::from(sample_number(metadata.range));
                Toml::array((0..sample_count(length)).map(|_| value.clone()).collect())
            }
            dome_scene::FieldType::Objects(_) => Toml::array(Vec::new()),
            dome_scene::FieldType::Value | dome_scene::FieldType::Any => Toml::from(1.0),
            other => panic!(
                "the {} component holds no sample for a {} field",
                spec.name,
                other.name(),
            ),
        }
    }

    #[test]
    fn every_component_parser_reads_its_whole_schema() {
        let registry = Registry::default();
        for registration in registry.registrations() {
            let spec = registration.spec;
            let explicit = Toml::object(
                spec.fields
                    .iter()
                    .map(|field| (field.name, sample_field(spec, field))),
            );
            let mut component = registry
                .parse(spec.name, explicit, "the sample component")
                .unwrap_or_else(|error| panic!("{}: {error}", spec.name));
            let observed = component
                .observed()
                .object_fields("the observed component")
                .unwrap_or_else(|error| panic!("{}: {error}", spec.name));
            for (name, _) in observed {
                assert!(
                    spec.field(&name).is_some(),
                    "the {} component observes the unknown field {name}",
                    spec.name,
                );
            }
            assert_eq!(component.read("__missing"), None, "{}", spec.name);
            let error = component
                .write("__missing", None, &Value::Bool(false))
                .expect_err("an unknown component field fails fast");
            assert!(error.contains("__missing"), "{}: {error}", spec.name);
            for field in spec.runtime_fields {
                if field.access == RuntimeAccess::ReadOnly {
                    let error = component
                        .write(field.pattern, None, &Value::Number(1.0))
                        .expect_err("a read-only runtime field rejects writes");
                    assert!(
                        error.contains("read-only") || error.contains("holds no property"),
                        "{}: {error}",
                        spec.name,
                    );
                }
            }
            let defaulted = Toml::object(
                spec.fields
                    .iter()
                    .filter(|field| field.default.is_none())
                    .map(|field| (field.name, sample_field(spec, field))),
            );
            registry
                .parse(spec.name, defaulted, "the defaulted component")
                .unwrap_or_else(|error| panic!("{}: {error}", spec.name));
        }
    }
}

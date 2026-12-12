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
use dome_ecs::{Entity, Hidden, World};
use dome_render::{Camera, DirectionalLight, PointLight};
use dome_scene::Scene;
use dome_scene::Value;
use dome_scene::field::Axis;
use dome_scene::valid_id;
use dome_scene::{Component, ComponentSpec, Schema};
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
        self.specs.push(spec);
        self.registrations.push(ComponentRegistration {
            spec,
            create: create::<T>,
            parse: parse::<T>,
            observe: observe::<T>,
            remove: T::remove,
            write_world: T::write_world,
            runtime: runtime::<T>,
        });
        self
    }

    pub fn components(&self) -> &[&'static ComponentSpec] {
        &self.specs
    }

    pub fn runtime_paths(&self) -> Vec<String> {
        self.registrations
            .iter()
            .flat_map(|registration| {
                registration
                    .spec
                    .runtime_fields
                    .iter()
                    .map(move |field| format!("{}.{field}", registration.spec.name))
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
    fn validate(&self, scene: &Scene) -> Result<(), String> {
        self.validate_buses(scene)?;
        self.validate_camera(scene)?;
        self.validate_selection(scene)?;
        self.validate_skins(scene)
    }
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
        let mut cameras = 0;
        let mut lights = 0;
        let mut globals = 0;
        let mut locals = 0;
        let mut listeners = 0;
        let mut spatial_sources = 0;
        for (index, node) in scene.nodes().iter().enumerate() {
            if effectively_hidden(scene, index) {
                continue;
            }
            if node.component::<Camera>().is_some() {
                cameras += 1;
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
            if node.component::<DirectionalLight>().is_some() {
                lights += 1;
            }
            if let Some(environment) = node.component::<crate::environment::EnvironmentRef>() {
                if environment.local {
                    locals += 1;
                } else {
                    globals += 1;
                }
            }
        }
        if cameras > 1 {
            return Err(format!(
                "the scene holds {cameras} visible cameras, so only one of them can render",
            ));
        }
        if lights > 1 {
            return Err(format!(
                "the scene holds {lights} directional lights, so only one of them can light",
            ));
        }
        if globals > 1 {
            return Err(format!(
                "the scene holds {globals} global environments, so only one of them can light",
            ));
        }
        if locals > dome_render::PROBE_LIMIT as usize {
            return Err(format!(
                "the scene holds {locals} local environments, beyond the {} its probes bind",
                dome_render::PROBE_LIMIT,
            ));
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
}

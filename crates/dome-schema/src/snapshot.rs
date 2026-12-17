use crate::AudioSourceRef;
use crate::assets::Assets;
use crate::collider::{ColliderRef, ShapeKind};
use crate::component::NodeComponents;
use crate::node::SkinRef;
use dome_animation::Clip;
use dome_audio::Source;
use dome_physics::TriangleMesh;
use dome_render::{CaptureProbe, Environment, Material, Mesh};
use dome_scene::{NodeId, ReferenceKind, Scene, SkinData};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct SnapshotAssets {
    meshes: HashMap<String, Mesh>,
    materials: HashMap<String, Material>,
    environments: HashMap<String, Environment>,
    captures: HashMap<String, Option<CaptureProbe>>,
    sounds: HashMap<String, Source>,
    skins: HashMap<String, SkinData>,
    shapes: HashMap<String, Arc<TriangleMesh>>,
    animations: HashMap<String, Arc<Clip>>,
}

impl SnapshotAssets {
    pub(crate) fn capture(scene: &Scene, assets: &dyn Assets) -> Self {
        let meshes = scene
            .meshes()
            .iter()
            .map(|entry| (entry.id.clone(), assets.mesh(entry.id.as_str())))
            .collect();
        let materials = scene
            .materials()
            .iter()
            .map(|entry| (entry.id.clone(), assets.material(entry.id.as_str())))
            .collect();
        let environments = scene
            .environments()
            .iter()
            .map(|entry| (entry.id.clone(), assets.environment(entry.id.as_str())))
            .collect();
        let captures = scene
            .environments()
            .iter()
            .map(|entry| (entry.id.clone(), assets.capture(entry.id.as_str())))
            .collect();
        let mut sounds = HashMap::new();
        let mut skins = HashMap::new();
        let mut shapes = HashMap::new();
        for node in scene.nodes() {
            if let Some(component) = node.component::<AudioSourceRef>() {
                let id = component.sound.as_str();
                sounds
                    .entry(String::from(id))
                    .or_insert_with(|| assets.sound(id));
            }
            if let Some(component) = node.component::<SkinRef>() {
                let id = component.skin.as_str();
                skins
                    .entry(String::from(id))
                    .or_insert_with(|| assets.skin(id, node.id.as_str()));
            }
            if let Some(component) = node.component::<ColliderRef>()
                && component.shape == ShapeKind::Mesh
            {
                let id = component
                    .mesh
                    .as_ref()
                    .expect("a mesh collider names a mesh")
                    .as_str();
                shapes
                    .entry(String::from(id))
                    .or_insert_with(|| assets.mesh_shape(id));
            }
        }
        for entry in scene.sounds() {
            if scene.is_catalog_asset(ReferenceKind::Sound, &entry.id) {
                sounds
                    .entry(entry.id.clone())
                    .or_insert_with(|| assets.sound(&entry.id));
            }
        }
        for entry in scene.skins() {
            if scene.is_catalog_asset(ReferenceKind::Skin, &entry.id) {
                skins
                    .entry(entry.id.clone())
                    .or_insert_with(|| assets.skin(&entry.id, &entry.id));
            }
        }
        let animations = scene
            .animations()
            .iter()
            .map(|entry| {
                (
                    entry.id.clone(),
                    assets.animation(entry.id.as_str(), entry.asset.targets()),
                )
            })
            .collect();
        Self {
            meshes,
            materials,
            environments,
            captures,
            sounds,
            skins,
            shapes,
            animations,
        }
    }
}

impl Assets for SnapshotAssets {
    fn mesh(&self, id: &str) -> Mesh {
        *self
            .meshes
            .get(id)
            .unwrap_or_else(|| panic!("the scene holds no mesh {id}"))
    }

    fn environment(&self, id: &str) -> Environment {
        self.environments
            .get(id)
            .cloned()
            .unwrap_or_else(|| panic!("the assets hold no environment {id}"))
    }

    fn capture(&self, id: &str) -> Option<CaptureProbe> {
        self.captures.get(id).copied().flatten()
    }

    fn material(&self, id: &str) -> Material {
        *self
            .materials
            .get(id)
            .unwrap_or_else(|| panic!("the scene holds no material {id}"))
    }

    fn skin(&self, id: &str, _node: &str) -> SkinData {
        self.skins
            .get(id)
            .cloned()
            .unwrap_or_else(|| panic!("the assets hold no skin {id}"))
    }

    fn animation(&self, id: &str, _targets: &[NodeId]) -> Arc<Clip> {
        Arc::clone(
            self.animations
                .get(id)
                .unwrap_or_else(|| panic!("the assets hold no animation {id}")),
        )
    }

    fn mesh_shape(&self, id: &str) -> Arc<TriangleMesh> {
        Arc::clone(
            self.shapes
                .get(id)
                .unwrap_or_else(|| panic!("the assets hold no mesh shape {id}")),
        )
    }

    fn sound(&self, id: &str) -> Source {
        self.sounds
            .get(id)
            .cloned()
            .unwrap_or_else(|| panic!("the assets hold no sound {id}"))
    }
}

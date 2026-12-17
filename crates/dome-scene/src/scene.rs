use crate::animation::AnimationEntry;
use crate::component::{ReferenceKind, Schema};
use crate::diff::diff;
use crate::environment::EnvironmentEntry;
use crate::folder::Folder;
use crate::graph::GraphEntry;
use crate::image::ImageEntry;
use crate::material::MaterialEntry;
use crate::mesh::MeshEntry;
use crate::model::ModelEntry;
use crate::nodes::Nodes;
use crate::owner::Owners;
use crate::skin::SkinEntry;
use crate::sound::SoundEntry;
use crate::table::Table;
use dome_gltf::Cancel;
use dome_math::{Mat4, Transform};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const FORMAT: &str = "dome_scene";

#[derive(Clone)]
pub struct Scene {
    pub(crate) revision: u64,
    pub(crate) root: PathBuf,
    pub(crate) schema: Arc<dyn Schema>,
    pub(crate) prefab: bool,
    pub(crate) owners: Arc<Owners>,
    pub(crate) prefabs: Arc<BTreeSet<PathBuf>>,
    pub(crate) catalog: Arc<BTreeMap<PathBuf, Arc<Scene>>>,
    pub(crate) catalog_assets: Arc<BTreeSet<(ReferenceKind, String)>>,
    pub(crate) images: Arc<Table<ImageEntry>>,
    pub(crate) sounds: Arc<Table<SoundEntry>>,
    pub(crate) environments: Arc<Table<EnvironmentEntry>>,
    pub(crate) meshes: Arc<Table<MeshEntry>>,
    pub(crate) materials: Arc<Table<MaterialEntry>>,
    pub(crate) models: Arc<Table<ModelEntry>>,
    pub(crate) skins: Arc<Table<SkinEntry>>,
    pub(crate) animations: Arc<Table<AnimationEntry>>,
    pub(crate) graphs: Arc<Table<GraphEntry>>,
    pub(crate) nodes: Nodes,
    pub(crate) views: crate::view::ViewLayout,
}

impl fmt::Debug for Scene {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Scene")
            .field("root", &self.root)
            .field("prefab", &self.prefab)
            .field("owners", &self.owners)
            .field("prefabs", &self.prefabs)
            .field("catalog", &self.catalog)
            .field("images", &self.images)
            .field("sounds", &self.sounds)
            .field("environments", &self.environments)
            .field("meshes", &self.meshes)
            .field("materials", &self.materials)
            .field("models", &self.models)
            .field("skins", &self.skins)
            .field("animations", &self.animations)
            .field("graphs", &self.graphs)
            .field("nodes", &self.nodes)
            .field("views", &self.views)
            .finish()
    }
}

impl PartialEq for Scene {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
            && self.prefab == other.prefab
            && shared(&self.owners, &other.owners)
            && shared(&self.prefabs, &other.prefabs)
            && self.catalog == other.catalog
            && self.catalog_assets == other.catalog_assets
            && shared(&self.images, &other.images)
            && shared(&self.sounds, &other.sounds)
            && shared(&self.environments, &other.environments)
            && shared(&self.materials, &other.materials)
            && shared(&self.models, &other.models)
            && shared(&self.meshes, &other.meshes)
            && shared(&self.skins, &other.skins)
            && shared(&self.animations, &other.animations)
            && shared(&self.graphs, &other.graphs)
            && self.nodes == other.nodes
            && self.views == other.views
    }
}

impl Scene {
    pub fn new(root: impl Into<PathBuf>, schema: Arc<dyn Schema>) -> Self {
        Self {
            revision: crate::revision::next(),
            root: root.into(),
            schema,
            prefab: false,
            owners: Arc::new(Owners::new()),
            prefabs: Arc::new(BTreeSet::new()),
            catalog: Arc::new(BTreeMap::new()),
            catalog_assets: Arc::new(BTreeSet::new()),
            images: Arc::new(Table::new()),
            sounds: Arc::new(Table::new()),
            environments: Arc::new(Table::new()),
            meshes: Arc::new(Table::new()),
            materials: Arc::new(Table::new()),
            models: Arc::new(Table::new()),
            skins: Arc::new(Table::new()),
            animations: Arc::new(Table::new()),
            graphs: Arc::new(Table::new()),
            nodes: Nodes::new(),
            views: crate::view::ViewLayout::Single,
        }
    }

    pub fn load(
        path: impl AsRef<Path>,
        root: impl Into<PathBuf>,
        schema: Arc<dyn Schema>,
    ) -> Result<Scene, String> {
        let cancel = Cancel::default();
        Self::load_with(path, root, schema, &cancel)
    }

    pub fn load_with(
        path: impl AsRef<Path>,
        root: impl Into<PathBuf>,
        schema: Arc<dyn Schema>,
        cancel: &Cancel,
    ) -> Result<Scene, String> {
        let path = path.as_ref();
        let what = format!("the scene {}", path.display());
        cancel.check(&what)?;
        let text = fs::read_to_string(path)
            .map_err(|error| format!("the scene {} reads no text: {error}", path.display()))?;
        cancel.check(&what)?;
        Self::parse_with(&text, root, &what, schema, cancel)
    }

    pub fn parse(
        text: &str,
        root: impl Into<PathBuf>,
        what: &str,
        schema: Arc<dyn Schema>,
    ) -> Result<Scene, String> {
        let cancel = Cancel::default();
        Self::parse_with(text, root, what, schema, &cancel)
    }

    pub fn parse_with(
        text: &str,
        root: impl Into<PathBuf>,
        what: &str,
        schema: Arc<dyn Schema>,
        cancel: &Cancel,
    ) -> Result<Scene, String> {
        crate::prefab::Loader::with_cancel(root.into(), schema, cancel.clone()).document(text, what)
    }

    pub fn schema(&self) -> &dyn Schema {
        self.schema.as_ref()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn schema_arc(&self) -> Arc<dyn Schema> {
        Arc::clone(&self.schema)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn asset(&self, path: &Path) -> PathBuf {
        Folder::Asset.resolve(&self.root, path)
    }

    pub fn prefab(&self, path: &Path) -> PathBuf {
        Folder::Prefab.resolve(&self.root, path)
    }

    pub fn prefabs(&self) -> &BTreeSet<PathBuf> {
        &self.prefabs
    }

    pub fn prefab_scene(&self, path: &Path) -> Option<Arc<Scene>> {
        self.catalog.get(path).cloned()
    }

    pub fn is_catalog_asset(&self, kind: ReferenceKind, id: &str) -> bool {
        self.catalog_assets.contains(&(kind, String::from(id)))
    }

    pub fn is_prefab(&self) -> bool {
        self.prefab
    }

    pub fn asset_owner(&self, kind: ReferenceKind, id: &str) -> Option<&Path> {
        self.owners.get(kind, id).map(|held| held.source.as_path())
    }

    pub fn prefab_declarations(
        &self,
    ) -> &std::collections::BTreeMap<PathBuf, std::collections::BTreeSet<(ReferenceKind, String)>>
    {
        self.owners.declarations()
    }

    pub fn images(&self) -> &[ImageEntry] {
        self.images.entries()
    }

    pub fn meshes(&self) -> &[MeshEntry] {
        self.meshes.entries()
    }

    pub fn materials(&self) -> &[MaterialEntry] {
        self.materials.entries()
    }

    pub fn models(&self) -> &[ModelEntry] {
        self.models.entries()
    }

    pub fn skins(&self) -> &[SkinEntry] {
        self.skins.entries()
    }

    pub fn animations(&self) -> &[AnimationEntry] {
        self.animations.entries()
    }

    pub fn graphs(&self) -> &[GraphEntry] {
        self.graphs.entries()
    }

    pub fn nodes(&self) -> &Nodes {
        &self.nodes
    }

    pub fn sounds(&self) -> &[SoundEntry] {
        self.sounds.entries()
    }

    pub fn environments(&self) -> &[EnvironmentEntry] {
        self.environments.entries()
    }

    pub fn views(&self) -> crate::view::ViewLayout {
        self.views
    }

    pub fn node_index(&self, id: &str) -> Option<usize> {
        self.nodes.index_of(id)
    }

    pub fn mesh_index(&self, id: &str) -> Option<usize> {
        self.meshes.index_of(id)
    }

    pub fn material_index(&self, id: &str) -> Option<usize> {
        self.materials.index_of(id)
    }

    pub fn image_index(&self, id: &str) -> Option<usize> {
        self.images.index_of(id)
    }

    pub fn sound_index(&self, id: &str) -> Option<usize> {
        self.sounds.index_of(id)
    }

    pub fn environment_index(&self, id: &str) -> Option<usize> {
        self.environments.index_of(id)
    }

    pub fn model_index(&self, id: &str) -> Option<usize> {
        self.models.index_of(id)
    }

    pub fn skin_index(&self, id: &str) -> Option<usize> {
        self.skins.index_of(id)
    }

    pub fn animation_index(&self, id: &str) -> Option<usize> {
        self.animations.index_of(id)
    }

    pub fn graph_index(&self, id: &str) -> Option<usize> {
        self.graphs.index_of(id)
    }

    pub fn image(&self, id: &str) -> Option<&ImageEntry> {
        self.images.get(id)
    }

    pub fn sound(&self, id: &str) -> Option<&SoundEntry> {
        self.sounds.get(id)
    }

    pub fn environment(&self, id: &str) -> Option<&EnvironmentEntry> {
        self.environments.get(id)
    }

    pub fn mesh(&self, id: &str) -> Option<&MeshEntry> {
        self.meshes.get(id)
    }

    pub fn material(&self, id: &str) -> Option<&MaterialEntry> {
        self.materials.get(id)
    }

    pub fn model(&self, id: &str) -> Option<&ModelEntry> {
        self.models.get(id)
    }

    pub fn skin(&self, id: &str) -> Option<&SkinEntry> {
        self.skins.get(id)
    }

    pub fn animation(&self, id: &str) -> Option<&AnimationEntry> {
        self.animations.get(id)
    }

    pub fn graph(&self, id: &str) -> Option<&GraphEntry> {
        self.graphs.get(id)
    }

    pub fn holds_reference(&self, kind: ReferenceKind, id: &str) -> bool {
        match kind {
            ReferenceKind::Node => self.node_index(id).is_some(),
            ReferenceKind::Mesh => self.mesh_index(id).is_some(),
            ReferenceKind::Material => self.material_index(id).is_some(),
            ReferenceKind::Image => self.image_index(id).is_some(),
            ReferenceKind::Model => self.model_index(id).is_some(),
            ReferenceKind::Skin => self.skin_index(id).is_some(),
            ReferenceKind::Animation => self.animation_index(id).is_some(),
            ReferenceKind::Graph => self.graph_index(id).is_some(),
            ReferenceKind::Sound => self.sound_index(id).is_some(),
            ReferenceKind::Environment => self.environment_index(id).is_some(),
            ReferenceKind::AudioBus => self
                .node_index(id)
                .is_some_and(|index| self.nodes[index].has_component("audio_bus")),
        }
    }

    pub fn asset_ids(&self, kind: ReferenceKind) -> Vec<&str> {
        match kind {
            ReferenceKind::Node => self.nodes.iter().map(|node| node.id.as_str()).collect(),
            ReferenceKind::Mesh => self.meshes.iter().map(|mesh| mesh.id.as_str()).collect(),
            ReferenceKind::Material => self
                .materials
                .iter()
                .map(|material| material.id.as_str())
                .collect(),
            ReferenceKind::Image => self.images.iter().map(|image| image.id.as_str()).collect(),
            ReferenceKind::Model => self.models.iter().map(|model| model.id.as_str()).collect(),
            ReferenceKind::Skin => self.skins.iter().map(|skin| skin.id.as_str()).collect(),
            ReferenceKind::Animation => self
                .animations
                .iter()
                .map(|animation| animation.id.as_str())
                .collect(),
            ReferenceKind::Graph => self.graphs.iter().map(|graph| graph.id.as_str()).collect(),
            ReferenceKind::Sound => self.sounds.iter().map(|sound| sound.id.as_str()).collect(),
            ReferenceKind::Environment => self
                .environments
                .iter()
                .map(|environment| environment.id.as_str())
                .collect(),
            ReferenceKind::AudioBus => self
                .nodes
                .iter()
                .filter(|node| node.has_component("audio_bus"))
                .map(|node| node.id.as_str())
                .collect(),
        }
    }

    pub fn diff(&self, other: &Scene) -> crate::Changed {
        if self.revision == other.revision {
            return crate::Changed::none();
        }
        diff(self, other)
    }

    pub(crate) fn check_audio_buses(&self) -> Result<(), String> {
        self.schema.validate(self)
    }

    pub fn parent_index(&self, index: usize) -> Option<usize> {
        let parent = self.nodes.get(index)?.parent.as_deref()?;
        self.node_index(parent)
    }

    pub fn ancestors_hold(&self, index: usize, component: &str) -> bool {
        let mut at = self.parent_index(index);
        let mut steps = 0;
        while let Some(current) = at {
            if self.nodes[current].has_component(component) {
                return true;
            }
            steps += 1;
            assert!(
                steps <= self.nodes.len(),
                "the scene closes the parent chain of {} into a cycle",
                self.nodes[index].id,
            );
            at = self.parent_index(current);
        }
        false
    }

    pub fn subtree_holds(&self, index: usize, component: &str) -> bool {
        self.subtree(index)
            .into_iter()
            .any(|at| self.nodes[at].has_component(component))
    }

    pub fn is_ancestor(&self, ancestor: usize, node: usize) -> bool {
        let mut at = Some(node);
        let mut steps = 0;
        while let Some(current) = at {
            if current == ancestor {
                return true;
            }
            steps += 1;
            assert!(
                steps <= self.nodes.len(),
                "the scene closes the parent chain of {} into a cycle",
                self.nodes[node].id,
            );
            at = self.parent_index(current);
        }
        false
    }

    pub fn children(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes.children_of(index).iter().copied()
    }

    pub fn roots(&self) -> impl Iterator<Item = usize> + '_ {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.parent.is_none())
            .map(|(at, _)| at)
    }

    pub fn subtree(&self, index: usize) -> Vec<usize> {
        let mut held = Vec::new();
        let mut stack = vec![index];
        while let Some(at) = stack.pop() {
            held.push(at);
            stack.extend(self.children(at));
        }
        held.sort_unstable();
        held
    }

    pub fn transform(&self, index: usize) -> Transform {
        self.nodes
            .get(index)
            .unwrap_or_else(|| panic!("a scene node holds its transform"))
            .transform()
    }

    pub fn world_matrix(&self, index: usize) -> Mat4 {
        let mut chain = Vec::new();
        let mut at = Some(index);
        while let Some(current) = at {
            chain.push(current);
            assert!(
                chain.len() <= self.nodes.len(),
                "the scene closes the parent chain of {} into a cycle",
                self.nodes[index].id,
            );
            at = self.parent_index(current);
        }
        let mut world = Mat4::IDENTITY;
        for at in chain.into_iter().rev() {
            world = world * self.transform(at).matrix();
        }
        world
    }
}

fn shared<T: PartialEq>(left: &Arc<T>, right: &Arc<T>) -> bool {
    Arc::ptr_eq(left, right) || left == right
}

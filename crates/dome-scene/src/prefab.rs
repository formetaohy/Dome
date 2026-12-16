use crate::animation::AnimationEntry;
use crate::assemble::Entry;
use crate::component::ReferenceKind;
use crate::component::Schema;
use crate::graph::GraphEntry;
use crate::image::ImageEntry;
use crate::material::MaterialEntry;
use crate::mesh::MeshEntry;
use crate::model::ModelEntry;
use crate::node::Node;
use crate::scene::Scene;
use crate::skin::SkinEntry;
use crate::sound::SoundEntry;
use crate::value::Value;
use dome_gltf::Cancel;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const FORMAT: &str = "dome_prefab";

pub(crate) struct Loader {
    root: PathBuf,
    schema: Arc<dyn Schema>,
    stack: Vec<PathBuf>,
    cache: HashMap<PathBuf, Scene>,
    models: HashMap<PathBuf, Arc<dome_gltf::Model>>,
    cancel: Cancel,
}

impl Loader {
    pub(crate) fn with_cancel(root: PathBuf, schema: Arc<dyn Schema>, cancel: Cancel) -> Self {
        Self {
            root,
            schema,
            stack: Vec::new(),
            cache: HashMap::new(),
            models: HashMap::new(),
            cancel,
        }
    }

    pub(crate) fn document(&mut self, text: &str, what: &str) -> Result<Scene, String> {
        self.cancel.check(what)?;
        let mut scene =
            crate::parse::document(text, self.root.clone(), what, Arc::clone(&self.schema))?;
        self.cancel.check(what)?;
        self.expand(&mut scene, what)?;
        let nodes = self
            .schema
            .expand_nodes(scene.nodes().iter().cloned().collect())?;
        scene.replace_nodes(nodes);
        self.pose_meshes(&mut scene, what)?;
        self.cancel.check(what)?;
        scene.validate(what)?;
        Ok(scene)
    }

    fn pose_meshes(&mut self, scene: &mut Scene, what: &str) -> Result<(), String> {
        let mut pending = Vec::new();
        for entry in scene.meshes() {
            self.cancel.check(what)?;
            let Some((model, mesh, primitive)) = entry.asset.model_of() else {
                continue;
            };
            if entry.asset.skin().is_some() {
                continue;
            }
            pending.push((
                String::from(entry.id.as_str()),
                model.clone(),
                mesh,
                primitive,
            ));
        }
        let mut posed = Vec::with_capacity(pending.len());
        for (id, model, mesh, primitive) in pending {
            self.cancel.check(what)?;
            let Some(entry) = scene.model(model.as_str()).cloned() else {
                continue;
            };
            let held = self
                .model(scene, &entry)
                .map_err(|error| format!("{what}: {error}"))?;
            self.cancel.check(what)?;
            let source = held
                .meshes
                .get(mesh as usize)
                .and_then(|held| held.primitives.get(primitive as usize))
                .ok_or_else(|| {
                    format!(
                        "{what} holds the mesh {id} of the primitive {primitive} in the mesh {mesh} of the model {model}, which the model does not hold",
                    )
                })?;
            posed.push((id, crate::mesh::MeshSkin::of(source)));
        }
        for (id, skin) in posed {
            if let Some(entry) = MeshEntry::table(scene).get_mut(&id) {
                entry.asset.pose(skin);
            }
        }
        Ok(())
    }

    fn load(&mut self, path: &Path, what: &str) -> Result<Scene, String> {
        self.cancel.check(what)?;
        if !crate::folder::Folder::Prefab.holds(path) {
            return Err(format!(
                "the path {} leaves the prefabs folder",
                path.display()
            ));
        }
        let file = crate::folder::Folder::Prefab.resolve(&self.root, path);
        let key = path.to_path_buf();
        if self.stack.iter().any(|held| held == &key) {
            return Err(format!(
                "{what} includes the prefab {} into itself",
                key.display(),
            ));
        }
        if let Some(cached) = self.cache.get(&key) {
            return Ok(cached.clone());
        }
        let text = fs::read_to_string(&file)
            .map_err(|error| format!("the prefab {} reads no text: {error}", key.display()))?;
        self.stack.push(key.clone());
        let scene = self.document(&text, &format!("the prefab {}", key.display()));
        self.stack.pop();
        let scene = scene?;
        self.cancel.check(what)?;
        if !scene.is_prefab() {
            return Err(format!(
                "the prefab {} holds the scene format",
                key.display(),
            ));
        }
        self.cache.insert(key, scene.clone());
        Ok(scene)
    }

    fn model(
        &mut self,
        scene: &Scene,
        entry: &ModelEntry,
    ) -> Result<Arc<dome_gltf::Model>, String> {
        let path = scene.asset(&entry.path);
        if let Some(held) = self.models.get(&path) {
            return Ok(Arc::clone(held));
        }
        self.cancel
            .check(&format!("the model {}", path.display()))?;
        let held = Arc::new(dome_gltf::Model::load_with(&path, &self.cancel)?);
        self.models.insert(path, Arc::clone(&held));
        Ok(held)
    }

    fn expand(&mut self, scene: &mut Scene, what: &str) -> Result<(), String> {
        let mut ids = scene
            .nodes()
            .iter()
            .map(|node| node.id.clone())
            .collect::<HashSet<_>>();
        let mut materialized = Vec::with_capacity(scene.nodes().len());
        for node in scene.nodes().iter().cloned().collect::<Vec<_>>() {
            self.cancel.check(what)?;
            materialized.push(node.clone());
            self.materialize(scene, &node, &mut ids, &mut materialized, what)?;
        }
        scene.replace_nodes(materialized);
        apply_overrides(scene, &self.cancel, what)
    }

    fn materialize(
        &mut self,
        scene: &mut Scene,
        marker: &Node,
        ids: &mut HashSet<String>,
        out: &mut Vec<Node>,
        what: &str,
    ) -> Result<(), String> {
        self.cancel.check(what)?;
        if let Some(path) = marker.prefab().map(Path::to_path_buf) {
            let key = path.clone();
            let template = self
                .load(&path, what)
                .map_err(|error| format!("{what}: {error}"))?;
            import(scene, &template, &key, &marker.id)?;
            scene.add_prefab(&key);
            for nested in template.prefabs() {
                scene.add_prefab(nested);
            }
            out.extend(instantiate(marker, &template, ids)?);
        } else if let Some(model) = marker.model().cloned() {
            let entry = scene.model(model.as_str()).cloned().ok_or_else(|| {
                format!(
                    "{what} instances the node {} through the model {model}, which it does not hold",
                    marker.id,
                )
            })?;
            let held = self.model(scene, &entry)?;
            let schema = scene.schema_arc();
            let expansion = schema
                .expand_model(marker, &entry, &held)
                .map_err(|error| format!("{what}: {error}"))?;
            let generated = claim_model(scene, &entry.path, expansion)
                .map_err(|error| format!("{what}: {error}"))?;
            for held in &generated {
                if !ids.insert(held.id.clone()) {
                    return Err(format!(
                        "{what} expands the model {model} into the node {}, which the scene holds",
                        held.id,
                    ));
                }
            }
            out.extend(generated);
        } else {
            return Ok(());
        }
        self.additions(scene, marker, ids, out, what)?;
        apply_removals(marker, out, what)?;
        Ok(())
    }

    fn additions(
        &mut self,
        scene: &mut Scene,
        marker: &Node,
        ids: &mut HashSet<String>,
        out: &mut Vec<Node>,
        what: &str,
    ) -> Result<(), String> {
        let prefix = format!("{}_", marker.id);
        for addition in marker.additions() {
            self.cancel.check(what)?;
            let mut held = addition.clone();
            held.id = format!("{prefix}{}", addition.id);
            if !ids.insert(held.id.clone()) {
                return Err(format!(
                    "{what} materializes the addition {} of {}, which the scene holds",
                    addition.id, marker.id,
                ));
            }
            held.parent = Some(match &addition.parent {
                Some(parent) => format!("{prefix}{parent}"),
                None => marker.id.clone(),
            });
            held.owner = Some(marker.id.clone());
            out.push(held.clone());
            self.materialize(scene, &held, ids, out, what)?;
        }
        Ok(())
    }
}

pub(crate) fn instantiate(
    marker: &Node,
    template: &Scene,
    ids: &mut HashSet<String>,
) -> Result<Vec<Node>, String> {
    let prefix = format!("{}_", marker.id);
    let mut nodes = Vec::with_capacity(template.nodes().len());
    for node in template.nodes() {
        let mut held = node.clone();
        held.id = format!("{prefix}{}", node.id);
        if !ids.insert(held.id.clone()) {
            return Err(format!(
                "the prefab instance {} generates the node {}, which the document holds",
                marker.id, held.id,
            ));
        }
        held.parent = match &node.parent {
            Some(parent) => Some(format!("{prefix}{parent}")),
            None => Some(marker.id.clone()),
        };
        held.owner = Some(match &node.owner {
            Some(owner) => format!("{prefix}{owner}"),
            None => marker.id.clone(),
        });
        for component in held.components.values_mut() {
            component.remap(&prefix);
        }
        remap_overrides(template, &mut held, &prefix, &marker.id)?;
        nodes.push(held);
    }
    Ok(nodes)
}

fn remap_overrides(
    template: &Scene,
    node: &mut Node,
    prefix: &str,
    marker: &str,
) -> Result<(), String> {
    for entry in &mut node.overrides {
        let Some((component, rest)) = entry.path.split_once('.') else {
            continue;
        };
        let (field, _) = crate::field::split(rest);
        let Value::Text(id) = &mut entry.value else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        if !ReferenceKind::ALL
            .iter()
            .any(|kind| instance_owned(*kind) && template.holds_reference(*kind, id))
        {
            continue;
        }
        *id = rebound(template, component, field, id, prefix).map_err(|error| {
            format!(
                "the prefab instance {marker} overrides {} of {}: {error}",
                entry.path, entry.node,
            )
        })?;
    }
    Ok(())
}

fn instance_owned(kind: ReferenceKind) -> bool {
    matches!(
        kind,
        ReferenceKind::Node
            | ReferenceKind::Skin
            | ReferenceKind::Animation
            | ReferenceKind::Graph
            | ReferenceKind::AudioBus
    )
}

fn rebound(
    template: &Scene,
    component: &str,
    field: &str,
    id: &str,
    prefix: &str,
) -> Result<String, String> {
    let mut probe = template.schema().create(template, component)?;
    probe.write(field, None, &Value::Text(String::from(id)))?;
    let mut rebound = probe.clone_box();
    rebound.remap(prefix);
    match (probe.read(field), rebound.read(field)) {
        (Some(Value::Text(before)), Some(Value::Text(after))) if before != after => Ok(after),
        _ => Err(format!(
            "the {component} component holds the asset {id} of its template, which its remap does not rebase",
        )),
    }
}

fn apply_removals(marker: &Node, nodes: &mut Vec<Node>, what: &str) -> Result<(), String> {
    if marker.removals().is_empty() {
        return Ok(());
    }
    let prefix = format!("{}_", marker.id);
    let held = nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect::<HashMap<_, _>>();
    let parent = nodes
        .iter()
        .filter_map(|node| {
            node.parent
                .as_deref()
                .map(|parent| (node.id.as_str(), parent))
        })
        .collect::<HashMap<_, _>>();
    let mut targets = Vec::new();
    let mut removed = HashSet::new();
    for removal in marker.removals() {
        let id = format!("{prefix}{removal}");
        if !held.contains_key(id.as_str()) {
            return Err(format!(
                "{what} removes the node {id} of the instance {}, which it does not hold",
                marker.id,
            ));
        }
        targets.push(id.clone());
        let mut stack = vec![id];
        while let Some(at) = stack.pop() {
            if !removed.insert(at.clone()) {
                continue;
            }
            stack.extend(
                nodes
                    .iter()
                    .filter(|node| {
                        node.parent.as_deref() == Some(at.as_str())
                            && produced(&held, &node.id, &marker.id)
                    })
                    .map(|node| node.id.clone()),
            );
        }
    }
    if removed.is_empty() {
        return Ok(());
    }
    let mut kept = Vec::new();
    for removal in marker.removals() {
        let id = format!("{prefix}{removal}");
        let mut subsumed = false;
        for target in &targets {
            if target != &id && descendant(&parent, &id, target)? {
                subsumed = true;
                break;
            }
        }
        if !subsumed {
            kept.push(removal.clone());
        }
    }
    nodes.retain(|node| !removed.contains(&node.id));
    let Some(at) = nodes.iter().position(|node| node.id == marker.id) else {
        return Ok(());
    };
    let held = &mut nodes[at];
    held.removals = kept;
    held.additions
        .retain(|addition| !removed.contains(&format!("{prefix}{}", addition.id)));
    held.overrides
        .retain(|entry| !removed.contains(&format!("{prefix}{}", entry.node)));
    Ok(())
}

fn produced(nodes: &HashMap<&str, &Node>, id: &str, marker: &str) -> bool {
    let mut owner = nodes.get(id).and_then(|node| node.owner.as_deref());
    let mut steps = 0;
    while let Some(held) = owner {
        if held == marker {
            return true;
        }
        steps += 1;
        assert!(
            steps <= nodes.len(),
            "the node {id} closes its owner chain into a cycle",
        );
        owner = nodes.get(held).and_then(|node| node.owner.as_deref());
    }
    false
}

fn descendant(parent: &HashMap<&str, &str>, of: &str, ancestor: &str) -> Result<bool, String> {
    let mut at = parent.get(of).copied();
    for _ in 0..parent.len() {
        let Some(held) = at else {
            return Ok(false);
        };
        if held == ancestor {
            return Ok(true);
        }
        at = parent.get(held).copied();
    }
    Err(format!(
        "the node {of} closes its parent chain into a cycle"
    ))
}

fn apply_overrides(scene: &mut Scene, cancel: &Cancel, what: &str) -> Result<(), String> {
    let mut markers = (0..scene.nodes().len())
        .filter(|index| {
            let node = &scene.nodes()[*index];
            (node.prefab().is_some() || node.model().is_some()) && !node.overrides().is_empty()
        })
        .map(|index| (depth(scene, index), index))
        .collect::<Vec<_>>();
    markers.sort_by_key(|(depth, index)| (Reverse(*depth), *index));
    markers.dedup_by_key(|(_, index)| *index);
    for (_, marker) in markers {
        cancel.check(what)?;
        cancel.check(what)?;
        let marker_id = scene.nodes()[marker].id.clone();
        let overrides = scene.nodes()[marker].overrides().to_vec();
        for entry in overrides {
            let id = format!("{marker_id}_{}", entry.node);
            let index = scene.node_index(&id).ok_or_else(|| {
                format!(
                    "the instance {marker_id} overrides {} of {}, which it does not hold",
                    entry.path, entry.node,
                )
            })?;
            if !owned(scene, index, &marker_id) {
                return Err(format!(
                    "the instance {marker_id} overrides {} of {}, which it does not hold",
                    entry.path, entry.node,
                ));
            }
            apply_override(scene, index, &entry.path, &entry.value).map_err(|error| {
                format!(
                    "the instance {marker_id} overrides {} of {}: {error}",
                    entry.path, entry.node,
                )
            })?;
        }
    }
    Ok(())
}

fn owned(scene: &Scene, index: usize, marker: &str) -> bool {
    let mut owner = scene.nodes()[index].owner.as_deref();
    let mut steps = 0;
    while let Some(held) = owner {
        if held == marker {
            return true;
        }
        steps += 1;
        assert!(
            steps <= scene.nodes().len(),
            "the scene closes the owner chain of {} into a cycle",
            scene.nodes()[index].id,
        );
        owner = scene
            .node_index(held)
            .and_then(|at| scene.nodes()[at].owner.as_deref());
    }
    false
}

fn depth(scene: &Scene, index: usize) -> usize {
    let mut depth = 0;
    let mut at = Some(index);
    while let Some(current) = at {
        depth += 1;
        at = scene.nodes()[current]
            .owner()
            .and_then(|owner| scene.node_index(owner));
    }
    depth
}

fn apply_override(
    scene: &mut Scene,
    index: usize,
    path: &str,
    value: &Value,
) -> Result<(), String> {
    let id = scene.nodes()[index].id.clone();
    let mut node = scene.nodes()[index].clone();
    if path == "parent" {
        return Err(format!("the instance keeps the parent of {id}"));
    }
    if let Some(rest) = path.strip_prefix("transform.") {
        if rest.is_empty() {
            return Err(format!("the node {id} holds its transform"));
        }
        let (field, axis) = crate::field::split(rest);
        let mut transform = node.transform();
        crate::transform::write(&mut transform, field, axis, value)?;
        node.set_transform(transform);
        scene.place_node(index, node);
        return Ok(());
    }
    let (component, rest) = path.split_once('.').unwrap_or((path, ""));
    if rest.is_empty() {
        let wanted = value.boolean()?;
        if wanted == node.has_component(component) {
            return Ok(());
        }
        if wanted {
            let created = scene.schema().create(scene, component)?;
            created.validate(scene, &id)?;
            node.insert_component(created);
        } else {
            if scene
                .schema()
                .spec(component)
                .is_some_and(|spec| spec.required)
            {
                return Err(format!("the node {id} keeps its {component}"));
            }
            node.remove_component(component);
        }
        scene.place_node(index, node);
        return Ok(());
    }
    let (field, axis) = crate::field::split(rest);
    let mut next = node
        .component_by_name(component)
        .ok_or_else(|| format!("the node {id} holds no {component}"))?
        .clone_box();
    next.write(field, axis, value)?;
    next.validate(scene, &id)?;
    node.insert_component(next);
    scene.place_node(index, node);
    Ok(())
}

fn claim_model(
    scene: &mut Scene,
    owner: &Path,
    expansion: crate::model::ModelExpansion,
) -> Result<Vec<Node>, String> {
    for entry in expansion.images {
        scene.claim(ReferenceKind::Image, owner, entry)?;
    }
    for entry in expansion.materials {
        scene.claim(ReferenceKind::Material, owner, entry)?;
    }
    for entry in expansion.meshes {
        scene.claim(ReferenceKind::Mesh, owner, entry)?;
    }
    for entry in expansion.skins {
        scene.claim(ReferenceKind::Skin, owner, entry)?;
    }
    for entry in expansion.animations {
        scene.claim(ReferenceKind::Animation, owner, entry)?;
    }
    Ok(expansion.nodes)
}

fn import(scene: &mut Scene, template: &Scene, key: &Path, scope: &str) -> Result<(), String> {
    let prefix = format!("{scope}_");
    for entry in template.images() {
        claim::<ImageEntry>(scene, template, key, ReferenceKind::Image, entry.clone())?;
    }
    for entry in template.sounds() {
        claim::<SoundEntry>(scene, template, key, ReferenceKind::Sound, entry.clone())?;
    }
    for entry in template.environments() {
        claim::<crate::environment::EnvironmentEntry>(
            scene,
            template,
            key,
            ReferenceKind::Environment,
            entry.clone(),
        )?;
    }
    for entry in template.models() {
        claim::<ModelEntry>(scene, template, key, ReferenceKind::Model, entry.clone())?;
    }
    for entry in template.meshes() {
        claim::<MeshEntry>(scene, template, key, ReferenceKind::Mesh, entry.clone())?;
    }
    for entry in template.materials() {
        claim::<MaterialEntry>(scene, template, key, ReferenceKind::Material, entry.clone())?;
    }
    for entry in template.skins() {
        let held = SkinEntry::new(
            format!("{prefix}{}", entry.id),
            entry.asset.rebased(&prefix),
        );
        claim::<SkinEntry>(scene, template, key, ReferenceKind::Skin, held)?;
    }
    for entry in template.animations() {
        let held = AnimationEntry::new(
            format!("{prefix}{}", entry.id),
            entry.asset.rebased(&prefix),
        );
        claim::<AnimationEntry>(scene, template, key, ReferenceKind::Animation, held)?;
    }
    for entry in template.graphs() {
        let held = GraphEntry::new(
            format!("{prefix}{}", entry.id),
            entry.asset.rebased(&prefix),
        );
        claim::<GraphEntry>(scene, template, key, ReferenceKind::Graph, held)?;
    }
    Ok(())
}

fn claim<A: Entry>(
    scene: &mut Scene,
    template: &Scene,
    key: &Path,
    kind: ReferenceKind,
    entry: A,
) -> Result<(), String> {
    let owner = template
        .asset_owner(kind, entry.id())
        .map_or_else(|| key.to_path_buf(), Path::to_path_buf);
    scene
        .claim::<A>(kind, &owner, entry)
        .map_err(|error| format!("the prefab {} {error}", key.display()))
}

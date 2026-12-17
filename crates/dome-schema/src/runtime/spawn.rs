use crate::animation_library::AnimationLibrary;
use crate::assets::Assets;
use crate::component::NodeComponents;
use crate::graph_library::GraphLibrary;
use crate::install::NodeMap;
use crate::node::{AnimationRef, SkinRef};
use crate::registry::Registry;
use crate::snapshot::SnapshotAssets;
use dome_ecs::{AuthoredTransform, Entity, LocalTransform, State, StateHasher, World, set_parent};
use dome_math::Transform;
use dome_scene::{Changed, Folder, Node, ReferenceKind, Scene};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone)]
pub struct RuntimeAssets(pub(crate) Arc<SnapshotAssets>);

impl State for RuntimeAssets {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(1);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RuntimeSource {
    Template(String),
    Prefab(String),
}

impl RuntimeSource {
    fn feed_state(&self, state: &mut StateHasher) {
        match self {
            Self::Template(node) => {
                state.feed_u32(0);
                state.feed_text(node);
            }
            Self::Prefab(path) => {
                state.feed_u32(1);
                state.feed_text(path);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct RuntimeInstance {
    source: RuntimeSource,
    source_revision: u64,
    version: u64,
    stem: String,
    parent: Option<Entity>,
    container: Option<String>,
    root: String,
    nodes: Vec<String>,
    snapshot: Vec<Node>,
    animations: Vec<String>,
    graphs: Vec<String>,
}

impl RuntimeInstance {
    fn prefix(&self) -> String {
        format!("{}_", self.stem)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeNodes {
    entries: BTreeMap<String, Entity>,
    instances: BTreeMap<String, RuntimeInstance>,
    next: u64,
}

impl RuntimeNodes {
    pub fn id(&self, id: &str) -> Option<Entity> {
        self.entries.get(id).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    pub fn version(&self, id: &str) -> Option<u64> {
        self.instances
            .values()
            .find(|instance| {
                instance.stem == id
                    || instance.root == id
                    || instance.container.as_deref() == Some(id)
                    || instance
                        .nodes
                        .iter()
                        .any(|node| format!("{}{}", instance.prefix(), node) == id)
            })
            .map(|instance| instance.version)
    }

    fn allocate(&mut self, base: &str) -> (u64, String) {
        self.next = self
            .next
            .checked_add(1)
            .expect("the runtime node counter reaches its end");
        let sequence = self.next;
        (sequence, format!("{base}_{sequence}"))
    }

    fn insert_instance(&mut self, instance: RuntimeInstance) -> Option<RuntimeInstance> {
        self.instances.insert(instance.stem.clone(), instance)
    }

    fn prune(&mut self, world: &World) -> Vec<RuntimeInstance> {
        self.entries.retain(|_, entity| world.is_alive(*entity));
        let dead = self
            .instances
            .iter()
            .filter_map(|(stem, instance)| {
                let root = instance
                    .container
                    .as_ref()
                    .unwrap_or(&instance.root)
                    .clone();
                (!self.entries.contains_key(&root)).then(|| stem.clone())
            })
            .collect::<Vec<_>>();
        let mut removed = Vec::new();
        for stem in dead {
            if let Some(instance) = self.instances.remove(&stem) {
                removed.push(instance);
            }
        }
        removed
    }
}

impl State for RuntimeNodes {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.next);
        state.feed_u64(self.entries.len() as u64);
        for (id, entity) in &self.entries {
            state.feed_text(id);
            state.feed_entity(*entity);
        }
        state.feed_u64(self.instances.len() as u64);
        for (stem, instance) in &self.instances {
            state.feed_text(stem);
            instance.source.feed_state(state);
            state.feed_u64(instance.source_revision);
            state.feed_u64(instance.version);
            state.feed_text(&instance.stem);
            match instance.parent {
                Some(parent) => {
                    state.feed_bool(true);
                    state.feed_entity(parent);
                }
                None => state.feed_bool(false),
            }
            match &instance.container {
                Some(container) => {
                    state.feed_bool(true);
                    state.feed_text(container);
                }
                None => state.feed_bool(false),
            }
            state.feed_text(&instance.root);
            state.feed_u64(instance.nodes.len() as u64);
            for node in &instance.nodes {
                state.feed_text(node);
            }
            state.feed_u64(instance.snapshot.len() as u64);
            for node in &instance.snapshot {
                state.feed_text(&node.id);
                state.feed_f32(node.transform().translation.x);
                state.feed_f32(node.transform().translation.y);
                state.feed_f32(node.transform().translation.z);
            }
            state.feed_u64(instance.animations.len() as u64);
            for id in &instance.animations {
                state.feed_text(id);
            }
            state.feed_u64(instance.graphs.len() as u64);
            for id in &instance.graphs {
                state.feed_text(id);
            }
        }
    }
}

pub struct SpawnedNodes {
    pub root: Entity,
    pub entities: Vec<Entity>,
}

struct SpawnSpec {
    nodes: Vec<Node>,
    container: bool,
    base: String,
    parent: Option<Entity>,
    source: RuntimeSource,
    source_revision: u64,
}

pub fn instantiate_template(
    world: &mut World,
    registry: &Arc<Registry>,
    template: &str,
    parent: Option<Entity>,
) -> Result<SpawnedNodes, String> {
    check_parent(world, parent)?;
    cleanup_runtime(world);
    let scene = world
        .resource::<NodeMap>()
        .ok_or_else(|| String::from("the world holds no scene to instantiate a node from"))?
        .scene()
        .clone();
    let nodes = subtree(&scene, template)?;
    let source_revision = scene.revision();
    spawn_nodes(
        world,
        registry,
        &scene,
        &scene,
        SpawnSpec {
            nodes,
            container: false,
            base: template.to_string(),
            parent,
            source: RuntimeSource::Template(String::from(template)),
            source_revision,
        },
    )
}

pub fn instantiate_prefab(
    world: &mut World,
    registry: &Arc<Registry>,
    path: &str,
    parent: Option<Entity>,
) -> Result<SpawnedNodes, String> {
    check_parent(world, parent)?;
    cleanup_runtime(world);
    let scene = world
        .resource::<NodeMap>()
        .ok_or_else(|| String::from("the world holds no scene to instantiate a prefab from"))?
        .scene()
        .clone();
    let relative = Path::new(path);
    if !Folder::Prefab.holds(relative) {
        return Err(format!("the prefab {path} leaves the prefabs folder"));
    }
    let prefab = scene
        .prefab_scene(relative)
        .ok_or_else(|| format!("the scene holds no prefab {path}"))?;
    if !prefab.is_prefab() {
        return Err(format!("the prefab {path} holds the scene format"));
    }
    for kind in [
        ReferenceKind::Image,
        ReferenceKind::Material,
        ReferenceKind::Mesh,
        ReferenceKind::Model,
        ReferenceKind::Sound,
        ReferenceKind::Environment,
        ReferenceKind::Skin,
        ReferenceKind::Animation,
        ReferenceKind::Graph,
    ] {
        for id in prefab.asset_ids(kind) {
            if !scene.holds_reference(kind, id) {
                return Err(format!(
                    "the prefab {path} names the {} {id}, which the scene does not hold",
                    kind.name(),
                ));
            }
        }
    }
    let nodes = prefab.nodes().iter().cloned().collect::<Vec<_>>();
    if !nodes.iter().any(|node| node.parent.is_none()) {
        return Err(format!("the prefab {path} holds no root node"));
    }
    let stem = relative
        .file_stem()
        .and_then(|held| held.to_str())
        .unwrap_or("prefab");
    let base = stem
        .chars()
        .map(|held| {
            if held.is_ascii_alphanumeric() || held == '_' || held == '-' {
                held
            } else {
                '_'
            }
        })
        .collect::<String>();
    let source_revision = prefab.revision();
    spawn_nodes(
        world,
        registry,
        &scene,
        &prefab,
        SpawnSpec {
            nodes,
            container: true,
            base,
            parent,
            source: RuntimeSource::Prefab(String::from(path)),
            source_revision,
        },
    )
}

fn check_parent(world: &World, parent: Option<Entity>) -> Result<(), String> {
    let Some(parent) = parent else {
        return Ok(());
    };
    if !world.is_alive(parent) {
        return Err(format!(
            "the runtime instance parents to the dead entity {}",
            parent.index(),
        ));
    }
    if !world.contains::<LocalTransform>(parent) {
        return Err(format!(
            "the runtime instance parents to the entity {}, which holds no local transform",
            parent.index(),
        ));
    }
    Ok(())
}

fn subtree(scene: &Scene, id: &str) -> Result<Vec<Node>, String> {
    let index = scene
        .node_index(id)
        .ok_or_else(|| format!("the scene holds no node {id}"))?;
    let mut order = vec![index];
    let mut at = 0;
    while at < order.len() {
        for child in scene.children(order[at]) {
            order.push(child);
        }
        at += 1;
    }
    Ok(order
        .into_iter()
        .map(|index| scene.nodes()[index].clone())
        .collect())
}

fn cleanup_runtime(world: &mut World) {
    let removed = if let Some(mut runtime) = world.resource::<RuntimeNodes>().cloned() {
        let removed = runtime.prune(world);
        world.insert_resource(runtime);
        removed
    } else {
        Vec::new()
    };
    for instance in removed {
        clear_bindings(world, &instance.animations, &instance.graphs);
    }
    if let Some(mut nodes) = world.resource::<NodeMap>().cloned() {
        let dead = nodes
            .runtime_entries()
            .iter()
            .filter(|(_, entity)| !world.is_alive(**entity))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        if !dead.is_empty() {
            for id in dead {
                nodes.remove_runtime(&id);
            }
            world.insert_resource(nodes);
        }
    }
}

fn clear_bindings(world: &mut World, animations: &[String], graphs: &[String]) {
    if let Some(mut library) = world.remove_resource::<AnimationLibrary>() {
        library.remove_instance(animations);
        world.insert_resource(library);
    }
    if let Some(mut library) = world.remove_resource::<GraphLibrary>() {
        library.remove_instance(graphs);
        world.insert_resource(library);
    }
}

fn register_bindings(
    world: &mut World,
    scene: &Scene,
    prefix: &str,
    assets: &dyn Assets,
    nodes: &NodeMap,
) -> (Vec<String>, Vec<String>) {
    let mut animations = world
        .remove_resource::<AnimationLibrary>()
        .unwrap_or_default();
    let mut graphs = world.remove_resource::<GraphLibrary>().unwrap_or_default();
    let animation_ids = animations.register_instance(scene, prefix, assets, nodes);
    let graph_ids = graphs.register_instance(scene, prefix, &animations);
    world.insert_resource(animations);
    world.insert_resource(graphs);
    (animation_ids, graph_ids)
}

fn validate_runtime_nodes(scene: &Scene, nodes: &[Node]) -> Result<(), String> {
    let originals = nodes
        .iter()
        .map(|node| node.id.as_str())
        .collect::<BTreeSet<_>>();
    for node in nodes {
        if let Some(skin) = node.component::<SkinRef>() {
            let entry = scene.skin(skin.skin.as_str()).ok_or_else(|| {
                format!(
                    "the runtime node {} names the skin {}, which the scene does not hold",
                    node.id,
                    skin.skin.as_str(),
                )
            })?;
            for joint in entry.asset.joints() {
                if !originals.contains(joint.as_str()) {
                    return Err(format!(
                        "the skin {} of the runtime node {} names the joint {}, which the instance does not hold",
                        skin.skin.as_str(),
                        node.id,
                        joint.as_str(),
                    ));
                }
            }
        }
        if let Some(animation) = node.component::<AnimationRef>() {
            let graph = scene.graph(animation.graph.as_str()).ok_or_else(|| {
                format!(
                    "the runtime node {} names the graph {}, which the scene does not hold",
                    node.id,
                    animation.graph.as_str(),
                )
            })?;
            for state in graph.asset.states() {
                let clip = scene.animation(state.clip().as_str()).ok_or_else(|| {
                    format!(
                        "the graph {} of the runtime node {} names the clip {}, which the scene does not hold",
                        animation.graph.as_str(),
                        node.id,
                        state.clip().as_str(),
                    )
                })?;
                for target in clip.asset.targets() {
                    if !originals.contains(target.as_str()) {
                        return Err(format!(
                            "the clip {} of the graph {} targets the node {}, which the instance does not hold",
                            state.clip().as_str(),
                            animation.graph.as_str(),
                            target.as_str(),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn spawn_nodes(
    world: &mut World,
    registry: &Arc<Registry>,
    main_scene: &Scene,
    template_scene: &Scene,
    spec: SpawnSpec,
) -> Result<SpawnedNodes, String> {
    let assets = Arc::clone(
        &world
            .resource::<RuntimeAssets>()
            .ok_or_else(|| String::from("the world holds no scene assets to instantiate with"))?
            .0,
    );
    let assets = assets.as_ref() as &dyn Assets;
    let mut runtime = world
        .resource::<RuntimeNodes>()
        .cloned()
        .unwrap_or_default();
    let mut node_map = world
        .resource::<NodeMap>()
        .ok_or_else(|| String::from("the world holds no scene to instantiate into"))?
        .clone();
    for node in &spec.nodes {
        registry.validate_node(template_scene, node, &node.id)?;
    }
    validate_runtime_nodes(template_scene, &spec.nodes)?;
    let (_, stem) = runtime.allocate(&spec.base);
    let prefix = format!("{stem}_");
    let container_id = spec.container.then(|| stem.clone());
    let originals = spec
        .nodes
        .iter()
        .map(|node| node.id.clone())
        .collect::<BTreeSet<_>>();
    let snapshot = spec.nodes.clone();
    let node_ids = snapshot
        .iter()
        .map(|node| node.id.clone())
        .collect::<Vec<_>>();
    let mut nodes = Vec::with_capacity(spec.nodes.len());
    for original in spec.nodes {
        let template_id = original.id.clone();
        let parent = original
            .parent
            .clone()
            .filter(|held| originals.contains(held));
        let mut node = original;
        node.id = format!("{prefix}{template_id}");
        for (_, component) in node.components_mut() {
            component.remap_runtime(&prefix, &originals);
        }
        nodes.push((node, parent, template_id));
    }
    for (node, _, _) in &nodes {
        if !dome_scene::valid_id(&node.id) {
            return Err(format!("the runtime node id {} holds no valid id", node.id));
        }
        if main_scene.node_index(&node.id).is_some() || runtime.contains(&node.id) {
            return Err(format!("the runtime node id {} already stands", node.id));
        }
    }
    if let Some(id) = &container_id
        && (main_scene.node_index(id).is_some() || runtime.contains(id))
    {
        return Err(format!("the runtime node id {id} already stands"));
    }
    let mut entities = Vec::with_capacity(nodes.len() + usize::from(container_id.is_some()));
    let container = if let Some(id) = &container_id {
        let entity = world.spawn();
        world.insert(entity, crate::SceneNode { id: id.clone() });
        world.insert(entity, AuthoredTransform(Transform::IDENTITY));
        world.insert(entity, LocalTransform(Transform::IDENTITY));
        runtime.entries.insert(id.clone(), entity);
        node_map.insert_runtime(id.clone(), entity);
        entities.push(entity);
        Some(entity)
    } else {
        None
    };
    let mut mapping = BTreeMap::new();
    for (node, _, _) in &nodes {
        let entity = world.spawn();
        world.insert(
            entity,
            crate::SceneNode {
                id: node.id.clone(),
            },
        );
        world.insert(entity, AuthoredTransform(node.transform()));
        world.insert(entity, LocalTransform(node.transform()));
        mapping.insert(node.id.clone(), entity);
        runtime.entries.insert(node.id.clone(), entity);
        node_map.insert_runtime(node.id.clone(), entity);
        entities.push(entity);
    }
    if let Some((container, parent)) = container.zip(spec.parent) {
        set_parent(world, container, parent);
    }
    for (node, original_parent, _) in &nodes {
        let entity = mapping[&node.id];
        if let Some(parent) = original_parent {
            set_parent(world, entity, mapping[&format!("{prefix}{parent}")]);
        } else if let Some(container) = container {
            set_parent(world, entity, container);
        } else if let Some(parent) = spec.parent {
            set_parent(world, entity, parent);
        }
    }
    let (animations, graphs) = register_bindings(world, template_scene, &prefix, assets, &node_map);
    world.insert_resource(node_map);
    for (node, _, template_id) in &nodes {
        let entity = mapping[&node.id];
        registry.install_node(template_scene, node, template_id, world, entity, assets);
    }
    let root_id = container_id.clone().unwrap_or_else(|| {
        nodes
            .first()
            .expect("a runtime spawn holds a node")
            .0
            .id
            .clone()
    });
    let instance = RuntimeInstance {
        source: spec.source,
        source_revision: spec.source_revision,
        version: 1,
        stem,
        parent: spec.parent,
        container: container_id,
        root: root_id.clone(),
        nodes: node_ids,
        snapshot,
        animations,
        graphs,
    };
    runtime.insert_instance(instance);
    world.insert_resource(runtime);
    world.add_reset_hook(cleanup_runtime);
    let root = container.unwrap_or_else(|| mapping[&root_id]);
    dome_ecs::propagate(world);
    Ok(SpawnedNodes { root, entities })
}

pub(crate) fn migrate_runtime(
    world: &mut World,
    registry: &Arc<Registry>,
    scene: &Arc<Scene>,
    previous: Option<&Scene>,
    changed: &Changed,
    assets: &dyn Assets,
) {
    cleanup_runtime(world);
    let Some(mut runtime) = world.remove_resource::<RuntimeNodes>() else {
        return;
    };
    let stems = runtime.instances.keys().cloned().collect::<Vec<_>>();
    for stem in stems {
        let Some(instance) = runtime.instances.get(&stem).cloned() else {
            continue;
        };
        let (template_scene, new_nodes, source_revision, delta, revised) = match &instance.source {
            RuntimeSource::Template(template_id) => {
                let new_nodes = match subtree(scene, template_id) {
                    Ok(nodes) => nodes,
                    Err(_) => {
                        remove_instance(world, registry, &mut runtime, &instance);
                        continue;
                    }
                };
                let revision = scene.revision();
                let delta = changed.clone();
                if new_nodes == instance.snapshot && !delta.any() {
                    if instance.source_revision != revision {
                        let mut held = instance.clone();
                        held.source_revision = revision;
                        runtime.insert_instance(held);
                    }
                    continue;
                }
                (Arc::clone(scene), new_nodes, revision, delta, false)
            }
            RuntimeSource::Prefab(path) => {
                let Some(prefab) = scene.prefab_scene(Path::new(path)) else {
                    remove_instance(world, registry, &mut runtime, &instance);
                    continue;
                };
                let new_nodes = prefab.nodes().iter().cloned().collect::<Vec<_>>();
                let revision = prefab.revision();
                let mut delta = changed.clone();
                if let Some(old) = previous.and_then(|held| held.prefab_scene(Path::new(path))) {
                    delta.extend(&old.diff(prefab.as_ref()));
                }
                if new_nodes == instance.snapshot
                    && revision == instance.source_revision
                    && !delta.any()
                {
                    continue;
                }
                (
                    prefab,
                    new_nodes,
                    revision,
                    delta,
                    revision != instance.source_revision,
                )
            }
        };
        let context = Migrate {
            registry,
            scene: &template_scene,
            assets,
            changed: &delta,
        };
        let mut updated = instance.clone();
        if let Ok(mutated) =
            migrate_instance(world, &context, &mut runtime, &mut updated, &new_nodes)
        {
            if mutated || revised || new_nodes != instance.snapshot {
                updated.version = instance.version.wrapping_add(1);
            }
            updated.source_revision = source_revision;
            updated.nodes = new_nodes.iter().map(|node| node.id.clone()).collect();
            updated.snapshot = new_nodes;
            runtime.insert_instance(updated);
        }
    }
    world.insert_resource(runtime);
    dome_ecs::propagate(world);
}

fn remove_instance(
    world: &mut World,
    registry: &Arc<Registry>,
    runtime: &mut RuntimeNodes,
    instance: &RuntimeInstance,
) {
    clear_bindings(world, &instance.animations, &instance.graphs);
    let mut ids = Vec::new();
    if let Some(container) = &instance.container {
        ids.push(container.clone());
    }
    let prefix = instance.prefix();
    for node in &instance.nodes {
        ids.push(format!("{prefix}{node}"));
    }
    let mut entities = Vec::new();
    for id in &ids {
        if let Some(nodes) = world.resource_mut::<NodeMap>() {
            nodes.remove_runtime(id);
        }
        if let Some(entity) = runtime.entries.remove(id)
            && world.is_alive(entity)
        {
            for registration in registry.registrations() {
                registry.remove(registration.spec.name, world, entity);
            }
            entities.push(entity);
        }
    }
    for entity in entities {
        if world.is_alive(entity) {
            world.despawn(entity);
        }
    }
    runtime.instances.remove(&instance.stem);
}

struct Migrate<'a> {
    registry: &'a Arc<Registry>,
    scene: &'a Arc<Scene>,
    assets: &'a dyn Assets,
    changed: &'a Changed,
}

fn migrate_instance(
    world: &mut World,
    context: &Migrate<'_>,
    runtime: &mut RuntimeNodes,
    instance: &mut RuntimeInstance,
    new_nodes: &[Node],
) -> Result<bool, String> {
    let registry = context.registry;
    let scene = context.scene;
    let assets = context.assets;
    let changed = context.changed;
    for node in new_nodes {
        registry.validate_node(scene, node, &node.id)?;
    }
    validate_runtime_nodes(scene, new_nodes)?;
    let prefix = instance.prefix();
    let originals = new_nodes
        .iter()
        .map(|node| node.id.clone())
        .collect::<BTreeSet<_>>();
    let mut nodes = Vec::with_capacity(new_nodes.len());
    for original in new_nodes {
        let template_id = original.id.clone();
        let parent = original
            .parent
            .clone()
            .filter(|held| originals.contains(held));
        let mut node = original.clone();
        node.id = format!("{prefix}{template_id}");
        for (_, component) in node.components_mut() {
            component.remap_runtime(&prefix, &originals);
        }
        nodes.push((node, parent, template_id));
    }
    let mut node_map = world
        .resource::<NodeMap>()
        .cloned()
        .ok_or_else(|| String::from("the world holds no scene to migrate into"))?;
    let mut mutated = false;
    let container = if let Some(id) = &instance.container {
        if let Some(entity) = runtime
            .entries
            .get(id)
            .copied()
            .filter(|entity| world.is_alive(*entity))
        {
            Some(entity)
        } else {
            let entity = world.spawn();
            world.insert(entity, crate::SceneNode { id: id.clone() });
            world.insert(entity, AuthoredTransform(Transform::IDENTITY));
            world.insert(entity, LocalTransform(Transform::IDENTITY));
            runtime.entries.insert(id.clone(), entity);
            node_map.insert_runtime(id.clone(), entity);
            mutated = true;
            Some(entity)
        }
    } else {
        None
    };
    let mut mapping = BTreeMap::new();
    let mut created = BTreeSet::new();
    for (node, _, template_id) in &nodes {
        let existing = runtime
            .entries
            .get(&node.id)
            .copied()
            .filter(|entity| world.is_alive(*entity));
        let entity = match existing {
            Some(entity) => entity,
            None => {
                let entity = world.spawn();
                world.insert(
                    entity,
                    crate::SceneNode {
                        id: node.id.clone(),
                    },
                );
                world.insert(entity, AuthoredTransform(node.transform()));
                world.insert(entity, LocalTransform(node.transform()));
                runtime.entries.insert(node.id.clone(), entity);
                created.insert(node.id.clone());
                mutated = true;
                entity
            }
        };
        node_map.insert_runtime(node.id.clone(), entity);
        mapping.insert(node.id.clone(), entity);
        let old = instance
            .snapshot
            .iter()
            .find(|held| held.id == *template_id);
        let current = new_nodes
            .iter()
            .find(|held| held.id == *template_id)
            .ok_or_else(|| format!("the template node {template_id} stands nowhere"))?;
        if old.is_none_or(|old| old.transform() != current.transform()) {
            world.insert(entity, AuthoredTransform(current.transform()));
            world.insert(entity, LocalTransform(current.transform()));
            if old.is_some() {
                mutated = true;
            }
        }
        if old.is_some_and(|old| old.parent != current.parent) {
            mutated = true;
        }
    }
    if let Some((container, parent)) = container.zip(instance.parent) {
        set_parent(world, container, parent);
    }
    for (node, original_parent, _) in &nodes {
        let entity = mapping[&node.id];
        if let Some(parent) = original_parent {
            set_parent(world, entity, mapping[&format!("{prefix}{parent}")]);
        } else if let Some(container) = container {
            set_parent(world, entity, container);
        } else if let Some(parent) = instance.parent {
            set_parent(world, entity, parent);
        }
    }
    if new_nodes != instance.snapshot
        || changed.holds(ReferenceKind::Animation)
        || changed.holds(ReferenceKind::Graph)
    {
        clear_bindings(world, &instance.animations, &instance.graphs);
        let (animations, graphs) = register_bindings(world, scene, &prefix, assets, &node_map);
        instance.animations = animations;
        instance.graphs = graphs;
    }
    world.insert_resource(node_map);
    for (_, _, template_id) in &nodes {
        let runtime_id = format!("{prefix}{template_id}");
        let entity = mapping[&runtime_id];
        let old = instance
            .snapshot
            .iter()
            .find(|held| held.id == *template_id);
        let current = new_nodes
            .iter()
            .find(|held| held.id == *template_id)
            .ok_or_else(|| format!("the template node {template_id} stands nowhere"))?;
        let fresh = created.contains(&runtime_id);
        for registration in registry.registrations() {
            let name = registration.spec.name;
            match current.component_by_name(name) {
                Some(component) => {
                    let unchanged = old
                        .and_then(|old| old.component_by_name(name))
                        .is_some_and(|old| old.equals(component));
                    let stale = (registration.runtime)(component).stale(changed);
                    if fresh || !unchanged || stale {
                        (registration.runtime)(component).replace(
                            scene,
                            template_id,
                            world,
                            entity,
                            assets,
                        );
                        mutated = true;
                    }
                }
                None => {
                    if old.is_some_and(|old| old.has_component(name)) {
                        registry.remove(name, world, entity);
                        mutated = true;
                    }
                }
            }
        }
    }
    let kept = nodes
        .iter()
        .map(|(node, _, _)| node.id.clone())
        .collect::<BTreeSet<_>>();
    let mut removed_entities = Vec::new();
    for template_id in &instance.nodes {
        let runtime_id = format!("{prefix}{template_id}");
        if kept.contains(&runtime_id) {
            continue;
        }
        mutated = true;
        if let Some(entity) = runtime.entries.remove(&runtime_id)
            && world.is_alive(entity)
        {
            for registration in registry.registrations() {
                registry.remove(registration.spec.name, world, entity);
            }
            removed_entities.push(entity);
        }
        if let Some(mut map) = world.resource::<NodeMap>().cloned() {
            map.remove_runtime(&runtime_id);
            world.insert_resource(map);
        }
    }
    for entity in removed_entities {
        if world.is_alive(entity) {
            world.despawn(entity);
        }
    }
    instance.root = if container.is_some() {
        instance.container.clone().unwrap_or_default()
    } else {
        nodes
            .first()
            .expect("a migrated template holds a node")
            .0
            .id
            .clone()
    };
    Ok(mutated)
}

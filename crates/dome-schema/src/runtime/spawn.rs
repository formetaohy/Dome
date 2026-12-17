use crate::assets::Assets;
use crate::install::NodeMap;
use crate::registry::Registry;
use crate::snapshot::SnapshotAssets;
use dome_ecs::{AuthoredTransform, Entity, LocalTransform, State, StateHasher, World, set_parent};
use dome_math::Transform;
use dome_scene::{Folder, Node, ReferenceKind, Scene, Schema};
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeNodes {
    entries: BTreeMap<String, Entity>,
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

    fn allocate(&mut self, base: &str) -> (u64, String) {
        self.next = self
            .next
            .checked_add(1)
            .expect("the runtime node counter reaches its end");
        let sequence = self.next;
        (sequence, format!("{base}_{sequence}"))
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
}

pub fn instantiate_template(
    world: &mut World,
    registry: &Arc<Registry>,
    template: &str,
    parent: Option<Entity>,
) -> Result<SpawnedNodes, String> {
    check_parent(world, parent)?;
    let scene = world
        .resource::<NodeMap>()
        .ok_or_else(|| String::from("the world holds no scene to instantiate a node from"))?
        .scene()
        .clone();
    let nodes = subtree(&scene, template)?;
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
    let scene = world
        .resource::<NodeMap>()
        .ok_or_else(|| String::from("the world holds no scene to instantiate a prefab from"))?
        .scene()
        .clone();
    let relative = Path::new(path);
    if !Folder::Prefab.holds(relative) {
        return Err(format!("the prefab {path} leaves the prefabs folder"));
    }
    let schema: Arc<dyn Schema> = registry.clone();
    let prefab = Scene::load(scene.prefab(relative), scene.root(), schema)?;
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
    let (_, stem) = runtime.allocate(&spec.base);
    let prefix = format!("{stem}_");
    let container_id = spec.container.then_some(stem);
    let originals = spec
        .nodes
        .iter()
        .map(|node| node.id.clone())
        .collect::<BTreeSet<_>>();
    let mut nodes = spec
        .nodes
        .into_iter()
        .map(|mut node| {
            let template_id = node.id.clone();
            let parent = node.parent.clone().filter(|held| originals.contains(held));
            node.id = format!("{prefix}{template_id}");
            for (_, component) in node.components_mut() {
                component.remap(&prefix);
            }
            (node, parent, template_id)
        })
        .collect::<Vec<_>>();
    for (node, _, template_id) in &nodes {
        if !dome_scene::valid_id(&node.id) {
            return Err(format!("the runtime node id {} holds no valid id", node.id));
        }
        if main_scene.node_index(&node.id).is_some() || runtime.contains(&node.id) {
            return Err(format!("the runtime node id {} already stands", node.id));
        }
        registry.validate_node(template_scene, node, template_id)?;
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
        entities.push(entity);
        Some(entity)
    } else {
        None
    };
    let mut mapping = BTreeMap::new();
    for (node, _, template_id) in &nodes {
        let entity = world.spawn();
        world.insert(
            entity,
            crate::SceneNode {
                id: node.id.clone(),
            },
        );
        world.insert(entity, AuthoredTransform(node.transform()));
        world.insert(entity, LocalTransform(node.transform()));
        registry.install_node(template_scene, node, template_id, world, entity, assets);
        mapping.insert(node.id.clone(), entity);
        runtime.entries.insert(node.id.clone(), entity);
        entities.push(entity);
    }
    let root = container.unwrap_or_else(|| {
        mapping[&nodes
            .first()
            .expect("a runtime spawn holds at least one node")
            .0
            .id]
    });
    for (node, original_parent, _) in &nodes {
        let entity = mapping[&node.id];
        if let Some(parent) = original_parent
            .as_ref()
            .and_then(|held| mapping.get(&format!("{prefix}{held}")))
        {
            set_parent(world, entity, *parent);
        } else if let Some(container) = container {
            set_parent(world, entity, container);
        }
    }
    if let Some(parent) = spec.parent {
        set_parent(world, root, parent);
    }
    nodes.clear();
    world.insert_resource(runtime);
    dome_ecs::propagate(world);
    Ok(SpawnedNodes { root, entities })
}

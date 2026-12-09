use crate::SceneNode;
use crate::animation_library::AnimationLibrary;
use crate::assets::Assets;
use crate::graph_library::GraphLibrary;
use crate::install::NodeMap;
use crate::registry::Registry;
use dome_ecs::{Entity, World, clear_parent, propagate, set_parent};
use dome_render::SceneDamage;
use dome_scene::Changed;
use dome_scene::Node;
use dome_scene::Scene;
use dome_scene::{Reach, ReferenceKind};
use std::collections::HashSet;
use std::sync::Arc;

pub struct SceneSync {
    registry: Arc<Registry>,
    applied: Option<Arc<Scene>>,
    entities: Vec<Entity>,
    despawn_generation: u64,
    stale: bool,
}

impl SceneSync {
    pub fn new(registry: Arc<Registry>) -> Self {
        Self {
            registry,
            applied: None,
            entities: Vec::new(),
            despawn_generation: 0,
            stale: false,
        }
    }

    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    pub fn applied(&self) -> Option<&Scene> {
        self.applied.as_deref()
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    pub fn entity(&self, index: usize) -> Option<Entity> {
        self.entities.get(index).copied()
    }

    pub fn id(&self, id: &str) -> Option<Entity> {
        let applied = self.applied.as_ref()?;
        self.entities.get(applied.node_index(id)?).copied()
    }

    pub fn sync(
        &mut self,
        scene: &Scene,
        world: &mut World,
        assets: &dyn Assets,
        changed: &Changed,
    ) {
        let generation = world.despawn_generation();
        let obsolete = self.obsolete(world, generation);
        if !obsolete {
            self.despawn_generation = generation;
        }
        let scene_changed = self.stale
            || self
                .applied
                .as_ref()
                .is_none_or(|applied| applied.revision() != scene.revision());
        if !obsolete && !scene_changed && !changed.any() {
            return;
        }
        let registry = Arc::clone(&self.registry);
        registry.check(scene);
        let applied = self.applied.as_deref();
        let mut changed = self.graphs_changed(scene, changed);
        let mut entities = Vec::with_capacity(scene.nodes().len());
        let mut fresh = Vec::with_capacity(scene.nodes().len());
        let mut installed = HashSet::new();
        for node in scene.nodes() {
            let alive = self.id(&node.id).filter(|entity| world.is_alive(*entity));
            let entity = match alive {
                Some(entity) => entity,
                None => {
                    installed.insert(node.id.clone());
                    world.spawn()
                }
            };
            entities.push(entity);
            fresh.push(alive.is_none());
        }
        let retained = entities.iter().copied().collect::<HashSet<_>>();
        let mut damaged = Vec::new();
        for (index, node) in scene.nodes().iter().enumerate() {
            let entity = entities[index];
            match node.parent.as_deref() {
                Some(parent) => {
                    let parent = scene.node_index(parent).unwrap_or_else(|| {
                        panic!(
                            "the scene parents {} to {parent}, which it does not hold",
                            node.id,
                        )
                    });
                    set_parent(world, entity, entities[parent]);
                }
                None => {
                    clear_parent(world, entity);
                }
            }
        }
        let mut sky = changed.holds(ReferenceKind::Environment);
        for (index, entity) in self.entities.iter().enumerate() {
            if retained.contains(entity) {
                continue;
            }
            if let Some(previous) = applied.and_then(|held| held.nodes().get(index)) {
                installed.insert(previous.id.clone());
                sky |= registry.registrations().iter().any(|registration| {
                    registration.spec.reach == Reach::World
                        && previous.component_by_name(registration.spec.name).is_some()
                });
            }
            retire(&registry, world, *entity);
            world.despawn(*entity);
            damaged.push(*entity);
        }
        if !installed.is_empty() {
            for entry in scene.animations() {
                if entry
                    .asset
                    .targets()
                    .iter()
                    .any(|target| installed.contains(target.as_str()))
                {
                    changed.insert(ReferenceKind::Animation, &entry.id);
                }
            }
        }
        let mut rebuilt = scene_changed;
        let snapshot = match &self.applied {
            Some(held) if !scene_changed => Arc::clone(held),
            _ => Arc::new(scene.clone()),
        };
        let nodes = NodeMap::new(Arc::clone(&snapshot), entities.clone());
        if scene_changed
            || world.resource::<GraphLibrary>().is_none()
            || changed.holds(ReferenceKind::Animation)
            || changed.holds(ReferenceKind::Graph)
        {
            let mut animations = world
                .remove_resource::<AnimationLibrary>()
                .unwrap_or_default();
            let mut graphs = world.remove_resource::<GraphLibrary>().unwrap_or_default();
            if scene_changed {
                animations.rebuild(scene, assets, &nodes);
                graphs.rebuild(scene, &animations);
            } else {
                let revised = animations.revise(scene, assets, &nodes, &changed);
                rebuilt |= !revised.is_empty();
                graphs.revise(scene, &animations, &revised, &changed);
            }
            world.insert_resource(animations);
            world.insert_resource(graphs);
        }
        world.insert_resource(nodes);
        let visual = Visual::of(scene, &changed);
        let shared = !self.stale && !scene_changed;
        for (index, node) in scene.nodes().iter().enumerate() {
            let entity = entities[index];
            let reused = !fresh[index];
            let previous = previous(applied, index, node);
            let mut touched = !reused;
            if !reused {
                rebuilt = true;
                world.insert(
                    entity,
                    SceneNode {
                        id: node.id.clone(),
                    },
                );
            }
            if !reused
                || self.stale
                || previous.is_none_or(|held| held.transform() != node.transform())
            {
                crate::runtime::transform::install(world, entity, node.transform());
            }
            for registration in registry.registrations() {
                let spec = registration.spec;
                let authored = node.component_by_name(spec.name);
                let bound = !installed.is_empty()
                    && authored.is_some_and(|component| {
                        component
                            .binds(scene)
                            .iter()
                            .any(|id| installed.contains(*id))
                    });
                let refreshed = bound
                    || authored
                        .is_some_and(|component| (registration.runtime)(component).stale(&changed));
                let replaced = !reused
                    || self.stale
                    || (!shared
                        && previous.is_none_or(|previous| {
                            match (previous.component_by_name(spec.name), authored) {
                                (None, None) => false,
                                (Some(held), Some(next)) => !held.equals(next),
                                _ => true,
                            }
                        }));
                if !refreshed && !replaced {
                    continue;
                }
                rebuilt |= replaced;
                touched |= spec.reach == Reach::Node;
                sky |= spec.reach == Reach::World;
                match authored {
                    Some(component) if replaced => (registration.runtime)(component)
                        .replace(scene, &node.id, world, entity, assets),
                    Some(component) => (registration.runtime)(component)
                        .refresh(scene, &node.id, world, entity, assets),
                    None => registry.remove(spec.name, world, entity),
                }
            }
            touched |= visual.holds(node);
            if touched {
                damaged.push(entity);
            }
        }
        self.applied = Some(snapshot);
        self.entities = entities;
        self.despawn_generation = world.despawn_generation();
        self.stale = false;
        publish(world, damaged, sky);
        if rebuilt {
            dome_animation::settle(world);
        }
        propagate(world);
    }

    fn obsolete(&self, world: &World, generation: u64) -> bool {
        generation != self.despawn_generation
            && self.entities.iter().any(|entity| !world.is_alive(*entity))
    }

    fn graphs_changed(&self, scene: &Scene, changed: &Changed) -> Changed {
        let mut held = changed.clone();
        let Some(applied) = &self.applied else {
            return held;
        };
        for graph in scene.graphs() {
            if applied.graph(&graph.id) != Some(graph) {
                held.insert(ReferenceKind::Graph, &graph.id);
            }
        }
        for graph in applied.graphs() {
            if scene.graph(&graph.id).is_none() {
                held.insert(ReferenceKind::Graph, &graph.id);
            }
        }
        held
    }
}

fn retire(registry: &Registry, world: &mut World, entity: Entity) {
    for registration in registry.registrations() {
        registry.remove(registration.spec.name, world, entity);
    }
}

fn previous<'a>(applied: Option<&'a Scene>, index: usize, node: &Node) -> Option<&'a Node> {
    let applied = applied?;
    let at = applied
        .nodes()
        .get(index)
        .filter(|held| held.id == node.id)
        .map_or_else(|| applied.node_index(&node.id), |_| Some(index))?;
    applied.nodes().get(at)
}

fn publish(world: &mut World, nodes: Vec<Entity>, sky: bool) {
    if nodes.is_empty() && !sky {
        return;
    }
    match world.resource_mut::<SceneDamage>() {
        Some(held) => held.absorb(nodes, sky),
        None => {
            world.insert_resource(SceneDamage::new(1, nodes, sky));
        }
    }
}

struct Visual<'a> {
    meshes: HashSet<&'a str>,
    skins: HashSet<&'a str>,
    materials: HashSet<&'a str>,
}

impl<'a> Visual<'a> {
    fn of(scene: &'a Scene, changed: &'a Changed) -> Self {
        let materials = scene
            .materials()
            .iter()
            .filter(|entry| {
                changed.touches(ReferenceKind::Material, &entry.id)
                    || changed
                        .ids(ReferenceKind::Image)
                        .any(|id| entry.asset.references_image(id))
            })
            .map(|entry| entry.id.as_str())
            .collect();
        Self {
            meshes: changed.ids(ReferenceKind::Mesh).collect(),
            skins: changed.ids(ReferenceKind::Skin).collect(),
            materials,
        }
    }

    fn holds(&self, node: &Node) -> bool {
        if self.meshes.is_empty() && self.skins.is_empty() && self.materials.is_empty() {
            return false;
        }
        node.components().any(|(_, component)| {
            self.meshes
                .iter()
                .any(|id| component.references(ReferenceKind::Mesh, id))
                || self
                    .skins
                    .iter()
                    .any(|id| component.references(ReferenceKind::Skin, id))
                || self
                    .materials
                    .iter()
                    .any(|id| component.references(ReferenceKind::Material, id))
        })
    }
}

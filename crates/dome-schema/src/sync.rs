use crate::SceneNode;
use crate::animation_library::AnimationLibrary;
use crate::assets::Assets;
use crate::graph_library::GraphLibrary;
use crate::install::NodeMap;
use crate::registry::Registry;
use crate::runtime::{RuntimeAssets, RuntimeNodes};
use crate::snapshot::SnapshotAssets;
use dome_animation::AnimationMachine;
use dome_ecs::{
    Access, AuthoredTransform, EffectiveHidden, Entity, EntityRef, Hidden, LocalTransform,
    MorphWeights, Parent, PreviousTransform, World, WorldTransform, WorldView, propagate,
    propagate_step,
};
use dome_material::MaterialOverride;
use dome_math::Transform;
use dome_scene::Changed;
use dome_scene::Node;
use dome_scene::Scene;
use dome_scene::{Reach, ReferenceKind};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

struct SyncState {
    applied: Option<Arc<Scene>>,
    entities: Arc<[Entity]>,
    material_entities: Vec<(String, Entity)>,
    despawn_generation: u64,
    stale: bool,
}

impl Default for SyncState {
    fn default() -> Self {
        Self {
            applied: None,
            entities: Arc::from(Vec::new()),
            material_entities: Vec::new(),
            despawn_generation: 0,
            stale: false,
        }
    }
}

pub struct SceneSync {
    registry: Arc<Registry>,
    state: Arc<Mutex<SyncState>>,
}

#[derive(Clone, Copy)]
enum Action {
    Replace,
    Refresh,
    Remove,
}

impl SceneSync {
    pub fn new(registry: Arc<Registry>) -> Self {
        Self {
            registry,
            state: Arc::new(Mutex::new(SyncState::default())),
        }
    }

    pub fn access(&self) -> Access {
        let base = Access::new()
            .write_world()
            .declare_component_write::<SceneNode>()
            .declare_component_write::<AuthoredTransform>()
            .declare_component_write::<LocalTransform>()
            .read_component::<Parent>()
            .read_component::<Hidden>()
            .declare_component_write::<WorldTransform>()
            .declare_component_write::<EffectiveHidden>()
            .declare_component_write::<PreviousTransform>()
            .declare_component_write::<AnimationMachine>()
            .declare_component_write::<MorphWeights>()
            .declare_component_write::<dome_ecs::ColorOverride>()
            .declare_component_write::<dome_ecs::IntensityOverride>()
            .declare_component_write::<dome_ecs::RangeOverride>()
            .declare_component_write::<dome_ecs::SpotInnerOverride>()
            .declare_component_write::<dome_ecs::SpotOuterOverride>()
            .declare_component_write::<MaterialOverride>()
            .write_resource::<NodeMap>()
            .write_resource::<RuntimeAssets>()
            .write_resource::<crate::runtime::RuntimeNodes>()
            .write_resource::<AnimationLibrary>()
            .write_resource::<GraphLibrary>()
            .write_resource::<dome_render::SceneDamage>();
        base.merge(&self.registry.access())
    }

    pub fn entities(&self) -> Arc<[Entity]> {
        let held = self
            .state
            .lock()
            .expect("the scene sync state is not poisoned");
        Arc::clone(&held.entities)
    }

    pub fn applied(&self) -> Option<Arc<Scene>> {
        let held = self
            .state
            .lock()
            .expect("the scene sync state is not poisoned");
        held.applied.clone()
    }

    pub fn invalidate(&self) {
        let mut held = self
            .state
            .lock()
            .expect("the scene sync state is not poisoned");
        held.stale = true;
    }

    pub fn entity(&self, index: usize) -> Option<Entity> {
        let held = self
            .state
            .lock()
            .expect("the scene sync state is not poisoned");
        held.entities.get(index).copied()
    }

    pub fn id(&self, id: &str) -> Option<Entity> {
        let held = self
            .state
            .lock()
            .expect("the scene sync state is not poisoned");
        let applied = held.applied.as_ref()?;
        held.entities.get(applied.node_index(id)?).copied()
    }

    pub fn sync(
        &mut self,
        scene: &Arc<Scene>,
        world: &mut World,
        assets: &dyn Assets,
        changed: &Changed,
    ) {
        let access = self.access();
        world.with_view(access, |view| {
            self.sync_view(scene, view, assets, changed);
        });
    }

    pub fn sync_view(
        &self,
        scene: &Arc<Scene>,
        view: &mut WorldView,
        assets: &dyn Assets,
        changed: &Changed,
    ) {
        let generation = view.despawn_generation();
        let (applied, previous_entities, previous_materials, despawn_generation, stale) = {
            let held = self
                .state
                .lock()
                .expect("the scene sync state is not poisoned");
            (
                held.applied.clone(),
                Arc::clone(&held.entities),
                held.material_entities.clone(),
                held.despawn_generation,
                held.stale,
            )
        };
        let obsolete = generation != despawn_generation
            && previous_entities
                .iter()
                .any(|entity| !view.is_alive(*entity));
        if !obsolete {
            let mut held = self
                .state
                .lock()
                .expect("the scene sync state is not poisoned");
            held.despawn_generation = generation;
        }
        let differed = applied
            .as_ref()
            .map(|applied| applied.diff(scene))
            .unwrap_or_default();
        let scene_changed = stale || applied.is_none();
        if !obsolete && !scene_changed && !changed.any() && !differed.any() {
            return;
        }
        let registry = Arc::clone(&self.registry);
        registry.check(scene);
        let snapshot_assets = Arc::new(SnapshotAssets::capture(scene, assets));
        let applied_ref = applied.as_deref();
        let mut changed = changed.clone();
        changed.extend(&differed);

        let alive_nodes: HashSet<Entity> = previous_entities
            .iter()
            .copied()
            .filter(|entity| view.is_alive(*entity))
            .collect();
        let alive_materials: HashSet<Entity> = previous_materials
            .iter()
            .map(|(_, entity)| *entity)
            .filter(|entity| view.is_alive(*entity))
            .collect();

        let mut existing: Vec<Option<Entity>> = Vec::with_capacity(scene.nodes().len());
        let mut fresh: Vec<bool> = Vec::with_capacity(scene.nodes().len());
        for node in scene.nodes() {
            let alive = applied
                .as_ref()
                .and_then(|held| held.node_index(&node.id))
                .and_then(|index| previous_entities.get(index).copied())
                .filter(|entity| alive_nodes.contains(entity));
            existing.push(alive);
            fresh.push(alive.is_none());
        }

        let mut wanted_materials: Vec<String> = Vec::new();
        for animation in scene.animations() {
            for target in animation.asset.targets() {
                let id = target.as_str();
                if scene.material_index(id).is_some()
                    && !wanted_materials.iter().any(|held| held == id)
                {
                    wanted_materials.push(String::from(id));
                }
            }
        }
        let mut kept_materials = Vec::new();
        let mut removed_materials = Vec::new();
        for (id, entity) in &previous_materials {
            let keep = wanted_materials.contains(id) && alive_materials.contains(entity);
            if keep {
                kept_materials.push((id.clone(), *entity));
            } else {
                removed_materials.push((id.clone(), *entity));
            }
        }
        let new_materials: Vec<String> = wanted_materials
            .iter()
            .filter(|id| !kept_materials.iter().any(|(held, _)| held == *id))
            .cloned()
            .collect();

        let mut installed = HashSet::new();
        for (index, node) in scene.nodes().iter().enumerate() {
            if fresh[index] {
                installed.insert(node.id.clone());
            }
        }
        for (id, _) in &removed_materials {
            installed.insert(id.clone());
        }
        for id in &new_materials {
            installed.insert(id.clone());
        }
        let retained_real: HashSet<Entity> = existing.iter().flatten().copied().collect();
        let mut obsolete_nodes: Vec<(Entity, Option<&Node>)> = Vec::new();
        let mut sky = changed.holds(ReferenceKind::Environment);
        for (index, entity) in previous_entities.iter().enumerate() {
            if retained_real.contains(entity) {
                continue;
            }
            if let Some(previous) = applied_ref.and_then(|held| held.nodes().get(index)) {
                installed.insert(previous.id.clone());
                sky |= registry.registrations().iter().any(|registration| {
                    registration.spec.reach == Reach::World
                        && previous.component_by_name(registration.spec.name).is_some()
                });
                obsolete_nodes.push((*entity, Some(previous)));
            } else {
                obsolete_nodes.push((*entity, None));
            }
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
        let visual = Visual::of(scene, &changed);
        let mut plan: Vec<(usize, &'static str, Action, bool)> = Vec::new();
        for (index, node) in scene.nodes().iter().enumerate() {
            let previous = previous(applied_ref, index, node);
            let reused = !fresh[index];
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
                    || stale
                    || previous.is_none_or(|previous| {
                        match (previous.component_by_name(spec.name), authored) {
                            (None, None) => false,
                            (Some(held), Some(next)) => !held.equals(next),
                            _ => true,
                        }
                    });
                if !refreshed && !replaced {
                    continue;
                }
                let touched = !reused || spec.reach == Reach::Node;
                let action = match (authored, replaced) {
                    (Some(_), true) => Action::Replace,
                    (Some(_), false) => Action::Refresh,
                    (None, _) => Action::Remove,
                };
                plan.push((index, spec.name, action, touched));
            }
        }

        let mut damaged_refs = Vec::new();
        for (entity, _) in &obsolete_nodes {
            damaged_refs.push(EntityRef::Entity(*entity));
        }
        let library_changed = scene_changed
            || !view.contains_resource::<GraphLibrary>()
            || changed.holds(ReferenceKind::Animation)
            || changed.holds(ReferenceKind::Graph);
        let mut touched_nodes = Vec::with_capacity(scene.nodes().len());
        for (index, node) in scene.nodes().iter().enumerate() {
            let touched = fresh[index]
                || visual.holds(node)
                || plan
                    .iter()
                    .any(|(at, _, _, touched)| *at == index && *touched);
            touched_nodes.push(touched);
        }

        let mut commands = view.commands();
        let mut entities_refs: Vec<EntityRef> = Vec::with_capacity(scene.nodes().len());
        for entity in &existing {
            let entity_ref = match *entity {
                Some(entity) => EntityRef::Entity(entity),
                None => EntityRef::Deferred(commands.spawn()),
            };
            entities_refs.push(entity_ref);
        }
        for (index, node) in scene.nodes().iter().enumerate() {
            if fresh[index] {
                commands.insert(
                    entities_refs[index],
                    SceneNode {
                        id: node.id.clone(),
                    },
                );
            }
            if fresh[index]
                || stale
                || previous(applied_ref, index, node)
                    .is_none_or(|held| held.transform() != node.transform())
            {
                commands.insert(entities_refs[index], AuthoredTransform(node.transform()));
                commands.insert(entities_refs[index], LocalTransform(node.transform()));
            }
            if touched_nodes[index] {
                damaged_refs.push(entities_refs[index]);
            }
        }
        for (index, node) in scene.nodes().iter().enumerate() {
            match node.parent.as_deref() {
                Some(parent) => {
                    let parent = scene.node_index(parent).unwrap_or_else(|| {
                        panic!(
                            "the scene parents {} to {parent}, which it does not hold",
                            node.id,
                        )
                    });
                    commands.set_parent(entities_refs[index], entities_refs[parent]);
                }
                None => {
                    commands.clear_parent(entities_refs[index]);
                }
            }
        }
        for (_, entity) in &removed_materials {
            commands.despawn(*entity);
        }
        let mut material_refs: Vec<(String, EntityRef)> = kept_materials
            .into_iter()
            .map(|(id, entity)| (id, EntityRef::Entity(entity)))
            .collect();
        for id in &new_materials {
            let token = commands.spawn();
            commands.insert(token, AuthoredTransform(Transform::IDENTITY));
            material_refs.push((id.clone(), EntityRef::Deferred(token)));
        }
        let registry_access = Access::new().write_world().merge(&registry.access());
        for (entity, _) in &obsolete_nodes {
            let registry = Arc::clone(&registry);
            let entity = *entity;
            commands.run(registry_access.clone(), move |world, _| {
                retire(&registry, world, entity);
                world.despawn(entity);
            });
        }
        {
            let scene = Arc::clone(scene);
            let entities = entities_refs.clone();
            let materials = material_refs.clone();
            let runtime = snapshot_assets.clone();
            let access = Access::new()
                .write_world()
                .write_resource::<NodeMap>()
                .write_resource::<RuntimeAssets>();
            commands.run(access, move |world, resolver| {
                let entities: Vec<Entity> = entities
                    .iter()
                    .map(|entity| resolver.resolve(*entity))
                    .collect();
                let materials: Vec<(String, Entity)> = materials
                    .iter()
                    .map(|(id, entity)| (id.clone(), resolver.resolve(*entity)))
                    .collect();
                let runtime_nodes = world
                    .resource::<NodeMap>()
                    .map(|held| held.runtime_entries().clone())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|(_, entity)| world.is_alive(*entity))
                    .collect();
                world.insert_resource(RuntimeAssets(runtime));
                world.insert_resource(NodeMap::with_runtime(
                    scene,
                    Arc::from(entities),
                    Arc::from(materials),
                    runtime_nodes,
                ));
            });
        }
        if library_changed {
            let scene = Arc::clone(scene);
            let snapshot = Arc::clone(&snapshot_assets);
            let changed = changed.clone();
            let access = Access::new()
                .write_world()
                .write_resource::<AnimationLibrary>()
                .write_resource::<GraphLibrary>()
                .read_resource::<NodeMap>();
            commands.run(access, move |world, _| {
                let nodes = world
                    .resource::<NodeMap>()
                    .expect("a scene installs the node map its libraries read")
                    .clone();
                let mut animations = world
                    .remove_resource::<AnimationLibrary>()
                    .unwrap_or_default();
                let mut graphs = world.remove_resource::<GraphLibrary>().unwrap_or_default();
                let assets = snapshot.as_ref() as &dyn Assets;
                if scene_changed {
                    animations.rebuild(&scene, assets, &nodes);
                    graphs.rebuild(&scene, &animations);
                } else {
                    let revised = animations.revise(&scene, assets, &nodes, &changed);
                    graphs.revise(&scene, &animations, &revised, &changed);
                }
                world.insert_resource(animations);
                world.insert_resource(graphs);
            });
        }
        for (index, name, action, _) in plan {
            let registration = registry
                .registration(name)
                .expect("a scene component stays in its registry");
            let access = registration.access.clone();
            let registry = Arc::clone(&registry);
            let scene = Arc::clone(scene);
            let snapshot = Arc::clone(&snapshot_assets);
            let entity = entities_refs[index];
            commands.run(access, move |world, resolver| {
                let entity = resolver.resolve(entity);
                let node = &scene.nodes()[index];
                match action {
                    Action::Replace => {
                        let component = node
                            .component_by_name(name)
                            .expect("a replaced component stays in its scene");
                        let registration = registry
                            .registration(name)
                            .expect("a scene component stays in its registry");
                        (registration.runtime)(component).replace(
                            &scene,
                            &node.id,
                            world,
                            entity,
                            snapshot.as_ref() as &dyn Assets,
                        );
                    }
                    Action::Refresh => {
                        let component = node
                            .component_by_name(name)
                            .expect("a refreshed component stays in its scene");
                        let registration = registry
                            .registration(name)
                            .expect("a scene component stays in its registry");
                        (registration.runtime)(component).refresh(
                            &scene,
                            &node.id,
                            world,
                            entity,
                            snapshot.as_ref() as &dyn Assets,
                        );
                    }
                    Action::Remove => {
                        registry.remove(name, world, entity);
                    }
                }
            });
        }
        {
            let scene = Arc::clone(scene);
            let registry = Arc::clone(&registry);
            let snapshot = Arc::clone(&snapshot_assets);
            let previous_scene = applied.clone();
            let delta = changed.clone();
            let access = Access::new()
                .write_world()
                .write_resource::<NodeMap>()
                .write_resource::<RuntimeNodes>()
                .write_resource::<RuntimeAssets>()
                .write_resource::<AnimationLibrary>()
                .write_resource::<GraphLibrary>()
                .merge(&registry.access());
            commands.run(access, move |world, _| {
                crate::runtime::migrate_runtime(
                    world,
                    &registry,
                    &scene,
                    previous_scene.as_deref(),
                    &delta,
                    snapshot.as_ref() as &dyn Assets,
                );
            });
        }
        let state = Arc::clone(&self.state);
        let scene = Arc::clone(scene);
        let entities = entities_refs;
        let materials = material_refs;
        let access = dome_animation::access()
            .merge(&dome_ecs::propagation_access())
            .merge(&Access::new().write_resource::<dome_render::SceneDamage>());
        commands.run(access, move |world, resolver| {
            let resolved_entities = entities
                .iter()
                .map(|entity| resolver.resolve(*entity))
                .collect::<Vec<_>>();
            let resolved_materials = materials
                .iter()
                .map(|(id, entity)| (id.clone(), resolver.resolve(*entity)))
                .collect::<Vec<_>>();
            {
                let mut held = state.lock().expect("the scene sync state is not poisoned");
                held.applied = Some(scene);
                held.entities = Arc::from(resolved_entities);
                held.material_entities = resolved_materials;
                held.despawn_generation = world.despawn_generation();
                held.stale = false;
            }
            let damaged = damaged_refs
                .iter()
                .map(|entity| resolver.resolve(*entity))
                .collect::<Vec<_>>();
            publish(world, damaged, sky);
            if scene_changed {
                dome_animation::settle(world);
                propagate(world);
            } else {
                propagate_step(world);
            }
        });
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
    match world.resource_mut::<dome_render::SceneDamage>() {
        Some(held) => held.absorb(nodes, sky),
        None => {
            world.insert_resource(dome_render::SceneDamage::new(1, nodes, sky));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Registry;
    use crate::component::SceneComponent;
    use dome_ecs::{LocalTransform, Schedule, StateHasher, WorldTransform};
    use dome_scene::{
        ComponentField, ComponentSpec, Effect, FieldRange, ObjectFields, Reach, Schema, Value,
    };
    use dome_toml::Toml;
    use std::sync::Arc;

    struct EmptyAssets;

    impl Assets for EmptyAssets {
        fn mesh(&self, id: &str) -> dome_render::Mesh {
            panic!("the scene holds no mesh {id}")
        }

        fn material(&self, id: &str) -> dome_render::Material {
            panic!("the scene holds no material {id}")
        }

        fn skin(&self, id: &str, node: &str) -> dome_scene::SkinData {
            panic!("the scene holds no skin {id} for {node}")
        }

        fn animation(
            &self,
            id: &str,
            _targets: &[dome_scene::NodeId],
        ) -> Arc<dome_animation::Clip> {
            panic!("the scene holds no animation {id}")
        }
    }

    fn scene(height: f32) -> Arc<Scene> {
        let text = format!(
            "format = \"dome_scene\"\nmodels = []\nmeshes = []\nmaterials = []\nimages = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n[[nodes]]\nid = \"root\"\ntransform = {{ translation = [0.0, {height}, 0.0] }}\n[[nodes]]\nid = \"child\"\nparent = \"root\"\ntransform = {{ translation = [1.0, 0.0, 0.0] }}\n[[nodes]]\nid = \"main\"\ncamera = {{ vertical_fov = 60.0, near = 0.1, far = 100.0 }}\n"
        );
        Arc::new(
            Scene::parse(&text, ".", "the sync scene", Arc::new(Registry::default()))
                .expect("the scene parses"),
        )
    }

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn sync_builds_the_scene_and_reuses_entities_across_edits() {
        let registry = Arc::new(Registry::default());
        let mut sync = SceneSync::new(Arc::clone(&registry));
        let mut world = World::new();
        sync.sync(&scene(0.0), &mut world, &EmptyAssets, &Changed::none());
        let root = sync.id("root").expect("the root nodes");
        let child = sync.id("child").expect("the child nodes");
        assert_ne!(root, child);
        assert!(sync.applied().is_some());
        assert_eq!(
            world
                .get::<LocalTransform>(root)
                .map(|held| held.0.translation.y),
            Some(0.0),
        );
        assert_eq!(
            world
                .get::<WorldTransform>(child)
                .map(|held| held.0.translation().y),
            Some(0.0),
        );
        assert_eq!(dome_ecs::children(&world, root), [child]);
        let before = digest(&world);
        sync.sync(&scene(2.0), &mut world, &EmptyAssets, &Changed::none());
        assert_eq!(sync.id("root"), Some(root));
        assert_eq!(sync.id("child"), Some(child));
        assert_ne!(digest(&world), before);
        assert_eq!(
            world
                .get::<WorldTransform>(child)
                .map(|held| held.0.translation().y),
            Some(2.0),
        );
    }

    #[test]
    fn shared_view_sync_matches_the_direct_path() {
        let scene = scene(1.0);
        let mut direct = World::new();
        let mut direct_sync = SceneSync::new(Arc::new(Registry::default()));
        direct_sync.sync(&scene, &mut direct, &EmptyAssets, &Changed::none());
        let mut shared = World::new();
        let shared_sync = SceneSync::new(Arc::new(Registry::default()));
        shared.with_view(shared_sync.access(), |view| {
            shared_sync.sync_view(&scene, view, &EmptyAssets, &Changed::none());
        });
        assert_eq!(digest(&direct), digest(&shared));
        assert_eq!(shared_sync.id("child"), direct_sync.id("child"));
    }

    static STAMP_SPEC: ComponentSpec = ComponentSpec {
        name: "stamp",
        required: false,
        objects: &[],
        domains: &[],
        fields: &[ComponentField::required("value").whole(FieldRange::non_negative())],
        runtime_fields: &[],
        observed_fields: &["value"],
        observed_derived: &[],
        observed_conditions: &[],
        reach: Reach::None,
    };

    static STAMP_ACCESS: &[crate::component::FieldAccess<Stamp>] =
        &[crate::component::FieldAccess {
            name: "value",
            read: |held: &Stamp| Some(Value::Number(held.value as f32)),
            write: Some(|held: &mut Stamp, axis, value| {
                dome_scene::field::no_axis(axis, "the stamp value")?;
                held.value = value.number()? as u32;
                Ok(Effect::Value)
            }),
        }];

    #[derive(Clone, Debug, PartialEq)]
    struct Stamp {
        value: u32,
    }

    impl dome_ecs::State for Stamp {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.value);
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    struct StampValue(u32);

    impl dome_ecs::State for StampValue {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Other;

    impl dome_ecs::State for Other {
        fn feed_state(&self, _state: &mut StateHasher) {}
    }

    impl SceneComponent for Stamp {
        const SPEC: &'static ComponentSpec = &STAMP_SPEC;
        const ACCESS: &'static [crate::component::FieldAccess<Self>] = STAMP_ACCESS;

        fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
            access.write_world().declare_component_write::<StampValue>()
        }

        fn install(
            &self,
            _scene: &Scene,
            _node: &str,
            world: &mut World,
            entity: Entity,
            _assets: &dyn Assets,
        ) {
            world.insert(entity, StampValue(self.value));
        }

        fn create(_scene: &Scene) -> Result<Self, String> {
            Ok(Self { value: 0 })
        }

        fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
            let mut fields = ObjectFields::of_component(&STAMP_SPEC, value, what)?;
            let value = fields.take_whole("value")? as u32;
            fields.done()?;
            Ok(Self { value })
        }

        fn observe(world: &World, entity: Entity) -> Option<Self> {
            world
                .get::<StampValue>(entity)
                .map(|held| Self { value: held.0 })
        }

        fn remove(world: &mut World, entity: Entity) {
            world.remove::<StampValue>(entity);
        }
    }

    fn stamped_scene() -> Arc<Scene> {
        let mut registry = Registry::new();
        registry.register::<Stamp>();
        let schema: Arc<dyn Schema> = Arc::new(registry);
        Arc::new(
            Scene::parse(
                "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\n[[nodes]]\nid = \"hero\"\nstamp = { value = 1 }\n",
                ".",
                "the stamped scene",
                schema,
            )
            .expect("the stamped scene parses"),
        )
    }

    #[test]
    fn custom_component_access_drives_sync_conflicts_and_commands() {
        let mut registry = Registry::new();
        registry.register::<Stamp>();
        let registry = Arc::new(registry);
        let sync = Arc::new(SceneSync::new(Arc::clone(&registry)));
        let scene = stamped_scene();
        assert!(
            sync.access()
                .conflicts(&dome_ecs::Access::new().write_component::<StampValue>())
        );
        assert!(
            sync.access()
                .conflicts(&dome_ecs::Access::new().read_component::<StampValue>())
        );
        assert!(
            !sync
                .access()
                .conflicts(&dome_ecs::Access::new().write_component::<Other>())
        );

        let mut world = World::new();
        let mut schedule = Schedule::new();
        let syncing = Arc::clone(&sync);
        let held = Arc::clone(&scene);
        schedule.add_parallel(sync.access(), move |view| {
            syncing.sync_view(&held, view, &EmptyAssets, &Changed::none());
        });
        schedule.add_parallel(
            dome_ecs::Access::new().write_component::<StampValue>(),
            |view| {
                for (_, mut value) in view.iter_mut::<StampValue>() {
                    value.0 += 10;
                }
            },
        );
        schedule.run(&mut world);
        let hero = sync.id("hero").expect("the stamped node syncs");
        assert_eq!(world.get::<StampValue>(hero), Some(&StampValue(11)));
    }

    fn template_scene(
        template_x: f32,
        part_y: f32,
        with_part: bool,
        with_extra: bool,
    ) -> Arc<Scene> {
        let mut nodes = format!(
            "[[nodes]]\nid = \"main\"\ncamera = {{ vertical_fov = 60.0, near = 0.1, far = 100.0 }}\n[[nodes]]\nid = \"template\"\ntransform = {{ translation = [{template_x}, 0.0, 0.0] }}\n"
        );
        if with_part {
            nodes.push_str(&format!(
                "[[nodes]]\nid = \"part\"\nparent = \"template\"\ntransform = {{ translation = [0.0, {part_y}, 0.0] }}\n"
            ));
        }
        if with_extra {
            nodes.push_str(
                "[[nodes]]\nid = \"extra\"\nparent = \"template\"\ntransform = { translation = [3.0, 0.0, 0.0] }\n",
            );
        }
        Arc::new(
            Scene::parse(
                &format!(
                    "format = \"dome_scene\"\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n{nodes}"
                ),
                ".",
                "the template scene",
                Arc::new(Registry::default()),
            )
            .expect("the template scene parses"),
        )
    }

    #[test]
    fn runtime_template_instances_join_the_node_map_and_migrate_across_scene_reloads() {
        let registry = Arc::new(Registry::default());
        let mut sync = SceneSync::new(Arc::clone(&registry));
        let mut world = World::new();
        sync.sync(
            &template_scene(1.0, 1.0, true, false),
            &mut world,
            &EmptyAssets,
            &Changed::none(),
        );
        let spawned = crate::runtime::instantiate_template(&mut world, &registry, "template", None)
            .expect("the template instantiates");
        let root = spawned.root;
        let part = world
            .resource::<crate::NodeMap>()
            .expect("the scene maps its nodes")
            .id("template_1_part")
            .expect("the runtime child joins the node map");
        assert_eq!(
            world
                .resource::<crate::NodeMap>()
                .unwrap()
                .id("template_1_template"),
            Some(root)
        );
        assert_eq!(
            world
                .resource::<crate::RuntimeNodes>()
                .unwrap()
                .version("template_1_template"),
            Some(1)
        );
        assert_eq!(
            world
                .get::<LocalTransform>(part)
                .expect("the part holds its transform")
                .0
                .translation
                .y,
            1.0
        );
        sync.sync(
            &template_scene(4.0, 1.0, true, true),
            &mut world,
            &EmptyAssets,
            &Changed::none(),
        );
        let migrated = world
            .resource::<crate::NodeMap>()
            .unwrap()
            .id("template_1_template")
            .expect("the migrated root keeps its id");
        assert_eq!(migrated, root);
        assert_eq!(
            world
                .get::<LocalTransform>(root)
                .expect("the migrated root holds its transform")
                .0
                .translation
                .x,
            4.0
        );
        assert_eq!(
            world
                .resource::<crate::NodeMap>()
                .unwrap()
                .id("template_1_part"),
            Some(part)
        );
        let extra = world
            .resource::<crate::NodeMap>()
            .unwrap()
            .id("template_1_extra")
            .expect("the added child joins the node map");
        assert_eq!(world.get::<Parent>(extra).unwrap().entity(), root);
        assert_eq!(
            world.get::<LocalTransform>(extra).unwrap().0.translation.x,
            3.0
        );
        assert_eq!(
            world
                .resource::<crate::RuntimeNodes>()
                .unwrap()
                .version("template_1_template"),
            Some(2)
        );
        sync.sync(
            &template_scene(4.0, 1.0, false, true),
            &mut world,
            &EmptyAssets,
            &Changed::none(),
        );
        assert!(!world.is_alive(part));
        assert!(
            world
                .resource::<crate::NodeMap>()
                .unwrap()
                .id("template_1_part")
                .is_none()
        );
        assert_eq!(
            world
                .resource::<crate::RuntimeNodes>()
                .unwrap()
                .version("template_1_template"),
            Some(3)
        );
    }

    #[test]
    fn runtime_template_joints_resolve_their_runtime_other_node() {
        let registry = Arc::new(Registry::default());
        let mut sync = SceneSync::new(Arc::clone(&registry));
        let mut world = World::new();
        let text = "format = \"dome_scene\"\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n[[nodes]]\nid = \"main\"\ncamera = { vertical_fov = 60.0, near = 0.1, far = 100.0 }\n[[nodes]]\nid = \"template\"\n[[nodes]]\nid = \"part\"\nparent = \"template\"\njoint = { other = \"anchor\", kind = \"hinge\", anchor = [0.0, 0.0, 0.0], other_anchor = [0.0, 0.0, 0.0], axis = [0.0, 1.0, 0.0], rest_length = 0.0, collide = false, limit = false, lower = 0.0, upper = 0.0, cone = 0.0, motor = false, motor_speed = 0.0, motor_force = 1.0 }\n[[nodes]]\nid = \"anchor\"\nparent = \"template\"\ntransform = { translation = [0.0, 1.0, 0.0] }\n";
        let scene = Arc::new(
            Scene::parse(text, ".", "the joint scene", Arc::new(Registry::default()))
                .expect("the joint scene parses"),
        );
        sync.sync(&scene, &mut world, &EmptyAssets, &Changed::none());
        let spawned = crate::runtime::instantiate_template(&mut world, &registry, "template", None)
            .expect("the joint template instantiates");
        let part = world
            .resource::<crate::NodeMap>()
            .unwrap()
            .id("template_1_part")
            .expect("the runtime joint node joins the node map");
        let anchor = world
            .resource::<crate::NodeMap>()
            .unwrap()
            .id("template_1_anchor")
            .expect("the runtime joint target joins the node map");
        let joint = world
            .get::<dome_physics::Joint>(part)
            .expect("the runtime node holds its joint");
        assert_eq!(joint.other(), anchor);
        assert_eq!(spawned.entities.len(), 3);
    }

    struct AnimationAssets;

    impl Assets for AnimationAssets {
        fn mesh(&self, id: &str) -> dome_render::Mesh {
            panic!("the animation scene holds no mesh {id}")
        }

        fn material(&self, id: &str) -> dome_render::Material {
            panic!("the animation scene holds no material {id}")
        }

        fn skin(&self, id: &str, node: &str) -> dome_scene::SkinData {
            panic!("the animation scene holds no skin {id} for {node}")
        }

        fn animation(
            &self,
            id: &str,
            _targets: &[dome_scene::NodeId],
        ) -> Arc<dome_animation::Clip> {
            let track = dome_animation::Track::new(
                "node",
                dome_animation::Property::Translation,
                dome_animation::Interpolation::Linear,
                vec![0.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
            )
            .expect("the animation track holds its keys");
            let _ = id;
            Arc::new(dome_animation::Clip::new(vec![track]))
        }
    }

    fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
        let mut body = json.as_bytes().to_vec();
        while !body.len().is_multiple_of(4) {
            body.push(b' ');
        }
        let mut payload = bin.to_vec();
        while !payload.len().is_multiple_of(4) {
            payload.push(0);
        }
        let total = 12 + 8 + body.len() + 8 + payload.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    const RIG_MODEL: &str = r#"{
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [
            {"name": "root", "children": [1], "skin": 0},
            {"name": "bone"}
        ],
        "skins": [{"joints": [0, 1]}],
        "buffers": [{"byteLength": 32}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 8},
            {"buffer": 0, "byteOffset": 8, "byteLength": 24}
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 2, "type": "SCALAR"},
            {"bufferView": 1, "componentType": 5126, "count": 2, "type": "VEC3"}
        ],
        "animations": [{
            "channels": [{"sampler": 0, "target": {"node": 1, "path": "translation"}}],
            "samplers": [{"input": 0, "output": 1}]
        }]
    }"#;

    fn prefab_text(extra: &str) -> String {
        format!(
            "format = \"dome_prefab\"\nmodels = [{{ id = \"m\", path = \"assets/rig.gltf\" }}]\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = [{{ id = \"sway\", entry = \"idle\", states = [{{ id = \"idle\", clip = \"rig_animation_0\", speed = 1.0, looped = true }}], transitions = [] }}]\n\n[[nodes]]\nid = \"rig\"\nmodel = \"m\"\n\n[[nodes]]\nid = \"carrier\"\nparent = \"rig\"\n{extra}skin = {{ skin = \"rig_skin_0\" }}\nanimation = {{ graph = \"sway\", playing = true, fade = 0.25 }}\n",
        )
    }

    fn catalog_project(name: &str, extra: &str) -> (std::path::PathBuf, Arc<Scene>) {
        let root =
            std::env::temp_dir().join(format!("dome-runtime-prefab-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        let mut bin = Vec::new();
        for value in [0.0f32, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] {
            bin.extend_from_slice(&value.to_le_bytes());
        }
        std::fs::write(root.join("assets/rig.gltf"), glb(RIG_MODEL, &bin)).unwrap();
        std::fs::write(root.join("prefabs/unit.prefab.toml"), prefab_text(extra)).unwrap();
        let scene_path = root.join("scenes/main.scene.toml");
        std::fs::write(
            &scene_path,
            "format = \"dome_scene\"\nmodels = []\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n\n[[nodes]]\nid = \"main\"\ncamera = { vertical_fov = 60.0, near = 0.1, far = 100.0 }\n",
        )
        .unwrap();
        let scene =
            Arc::new(Scene::load(&scene_path, &root, Arc::new(Registry::default())).unwrap());
        (root, scene)
    }

    struct RigAssets;

    impl Assets for RigAssets {
        fn mesh(&self, id: &str) -> dome_render::Mesh {
            panic!("the rig holds no mesh {id}")
        }

        fn material(&self, id: &str) -> dome_render::Material {
            panic!("the rig holds no material {id}")
        }

        fn skin(&self, id: &str, _node: &str) -> dome_scene::SkinData {
            assert_eq!(id, "rig_skin_0");
            dome_scene::SkinData::new([
                (
                    dome_scene::NodeId::new("rig_root"),
                    dome_math::Mat4::IDENTITY,
                ),
                (
                    dome_scene::NodeId::new("rig_bone"),
                    dome_math::Mat4::IDENTITY,
                ),
            ])
        }

        fn animation(
            &self,
            id: &str,
            _targets: &[dome_scene::NodeId],
        ) -> Arc<dome_animation::Clip> {
            assert_eq!(id, "rig_animation_0");
            let track = dome_animation::Track::new(
                "rig_bone",
                dome_animation::Property::Translation,
                dome_animation::Interpolation::Linear,
                vec![0.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0],
            )
            .unwrap();
            Arc::new(dome_animation::Clip::new(vec![track]))
        }
    }

    #[test]
    fn runtime_prefab_assets_and_skins_migrate_across_prefab_reloads() {
        let (root, scene) = catalog_project("skin", "");
        assert!(
            scene
                .prefab_scene(std::path::Path::new("prefabs/unit.prefab.toml"))
                .is_some()
        );
        assert!(scene.is_catalog_asset(ReferenceKind::Skin, "rig_skin_0"));
        assert!(scene.is_catalog_asset(ReferenceKind::Animation, "rig_animation_0"));
        assert!(scene.is_catalog_asset(ReferenceKind::Graph, "sway"));
        assert!(
            scene
                .prefab_declarations()
                .get(std::path::Path::new("prefabs/unit.prefab.toml"))
                .is_some_and(|assets| assets
                    .iter()
                    .any(|(kind, id)| *kind == ReferenceKind::Skin && id == "rig_skin_0"))
        );
        let registry = Arc::new(Registry::default());
        let mut sync = SceneSync::new(Arc::clone(&registry));
        let mut world = World::new();
        sync.sync(&scene, &mut world, &RigAssets, &Changed::none());
        let spawned = crate::runtime::instantiate_prefab(
            &mut world,
            &registry,
            "prefabs/unit.prefab.toml",
            None,
        )
        .expect("the prefab instantiates with its own assets");
        let runtime = world.resource::<crate::RuntimeNodes>().unwrap().clone();
        let carrier = runtime.id("unit_prefab_1_carrier").unwrap();
        let joint_root = runtime.id("unit_prefab_1_rig_root").unwrap();
        let joint_bone = runtime.id("unit_prefab_1_rig_bone").unwrap();
        let skin = world
            .get::<dome_render::Skin>(carrier)
            .expect("the carrier holds its skin");
        assert_eq!(skin.joints().len(), 2);
        assert_eq!(skin.joints()[0].entity(), joint_root);
        assert_eq!(skin.joints()[1].entity(), joint_bone);
        let machine = world
            .get::<dome_animation::AnimationMachine>(carrier)
            .expect("the carrier plays its graph");
        assert_eq!(machine.graph().name(), "sway");
        assert_eq!(
            machine.graph().states()[0].source().targets(),
            &[joint_bone]
        );
        assert_eq!(spawned.root, runtime.id("unit_prefab_1").unwrap());
        assert_eq!(runtime.version("unit_prefab_1"), Some(1));

        let prefab_path = root.join("prefabs/unit.prefab.toml");
        std::fs::write(
            &prefab_path,
            prefab_text("transform = { translation = [4.0, 0.0, 0.0] }\n"),
        )
        .unwrap();
        let scene_path = root.join("scenes/main.scene.toml");
        let updated =
            Arc::new(Scene::load(&scene_path, &root, Arc::new(Registry::default())).unwrap());
        sync.sync(&updated, &mut world, &RigAssets, &Changed::none());
        let migrated = world
            .resource::<crate::NodeMap>()
            .unwrap()
            .id("unit_prefab_1_carrier")
            .unwrap();
        assert_eq!(migrated, carrier);
        assert_eq!(
            world
                .get::<dome_ecs::LocalTransform>(carrier)
                .unwrap()
                .0
                .translation
                .x,
            4.0
        );
        assert_eq!(
            world
                .resource::<crate::RuntimeNodes>()
                .unwrap()
                .version("unit_prefab_1"),
            Some(2)
        );

        std::fs::write(
            &prefab_path,
            "format = \"dome_prefab\"\nmodels = []\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n\n[[nodes]]\nid = \"rig\"\n",
        )
        .unwrap();
        let updated =
            Arc::new(Scene::load(&scene_path, &root, Arc::new(Registry::default())).unwrap());
        sync.sync(&updated, &mut world, &RigAssets, &Changed::none());
        assert!(!world.is_alive(carrier));
        assert!(
            world
                .resource::<crate::NodeMap>()
                .unwrap()
                .id("unit_prefab_1_carrier")
                .is_none()
        );
        assert!(
            world
                .resource::<crate::GraphLibrary>()
                .unwrap()
                .get("unit_prefab_1_sway")
                .is_none()
        );
        assert!(
            world
                .resource::<crate::AnimationLibrary>()
                .unwrap()
                .get("unit_prefab_1_rig_animation_0")
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn runtime_template_nodes_install_animation_graphs() {
        let registry = Arc::new(Registry::default());
        let mut sync = SceneSync::new(Arc::clone(&registry));
        let mut world = World::new();
        let text = "format = \"dome_scene\"\nmodels = [{ id = \"m\", path = \"assets/m.glb\" }]\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = [{ id = \"clip\", model = \"m\", animation = 0, targets = [\"template\"] }]\ngraphs = [{ id = \"graph\", entry = \"idle\", states = [{ id = \"idle\", clip = \"clip\", speed = 1.0, looped = true }] }]\n[[nodes]]\nid = \"main\"\ncamera = { vertical_fov = 60.0, near = 0.1, far = 100.0 }\n[[nodes]]\nid = \"template\"\nanimation = { graph = \"graph\", playing = true, fade = 0.25 }\n";
        let scene = Arc::new(
            Scene::parse(
                text,
                ".",
                "the animation scene",
                Arc::new(Registry::default()),
            )
            .expect("the animation scene parses"),
        );
        sync.sync(&scene, &mut world, &AnimationAssets, &Changed::none());
        let spawned = crate::runtime::instantiate_template(&mut world, &registry, "template", None)
            .expect("the animated template instantiates");
        let machine = world
            .get::<dome_animation::AnimationMachine>(spawned.root)
            .expect("the runtime node plays its animation graph");
        assert_eq!(machine.graph().name(), "graph");
    }
}

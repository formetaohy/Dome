use dome_ecs::{Entity, State, StateHasher};
use dome_scene::Scene;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct NodeMap {
    scene: Arc<Scene>,
    entities: Arc<[Entity]>,
    materials: Arc<[(String, Entity)]>,
    runtime: Arc<BTreeMap<String, Entity>>,
}

impl NodeMap {
    pub fn new(
        scene: Arc<Scene>,
        entities: Arc<[Entity]>,
        materials: Arc<[(String, Entity)]>,
    ) -> Self {
        Self::with_runtime(scene, entities, materials, BTreeMap::new())
    }

    pub(crate) fn with_runtime(
        scene: Arc<Scene>,
        entities: Arc<[Entity]>,
        materials: Arc<[(String, Entity)]>,
        runtime: BTreeMap<String, Entity>,
    ) -> Self {
        assert_eq!(
            scene.nodes().len(),
            entities.len(),
            "a node map answers one entity for every node of its scene",
        );
        Self {
            scene,
            entities,
            materials,
            runtime: Arc::new(runtime),
        }
    }

    pub fn runtime_entries(&self) -> &BTreeMap<String, Entity> {
        &self.runtime
    }

    pub fn insert_runtime(&mut self, id: String, entity: Entity) -> Option<Entity> {
        Arc::make_mut(&mut self.runtime).insert(id, entity)
    }

    pub fn remove_runtime(&mut self, id: &str) -> Option<Entity> {
        Arc::make_mut(&mut self.runtime).remove(id)
    }

    pub fn retain_runtime(&mut self, kept: impl FnMut(&String, &mut Entity) -> bool) {
        Arc::make_mut(&mut self.runtime).retain(kept);
    }

    pub fn id(&self, id: &str) -> Option<Entity> {
        self.scene
            .node_index(id)
            .and_then(|index| self.entities.get(index).copied())
            .or_else(|| self.runtime.get(id).copied())
    }

    pub(crate) fn entity(&self, id: &str) -> Entity {
        self.id(id)
            .or_else(|| self.material_entity(id))
            .unwrap_or_else(|| panic!("the scene holds no node or material {id}"))
    }

    pub(crate) fn material_entity(&self, id: &str) -> Option<Entity> {
        self.materials
            .iter()
            .find(|(held, _)| held == id)
            .map(|(_, entity)| *entity)
    }

    pub(crate) fn scene(&self) -> &Scene {
        &self.scene
    }
}

impl State for NodeMap {
    fn feed_state(&self, state: &mut StateHasher) {
        self.scene.feed_state(state);
        let mut nodes = self
            .scene
            .nodes()
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id.as_str(), self.entities.get(index).copied()))
            .collect::<Vec<_>>();
        nodes.sort_unstable_by_key(|(id, _)| *id);
        state.feed_u64(nodes.len() as u64);
        for (id, entity) in nodes {
            state.feed_text(id);
            match entity {
                Some(entity) => {
                    state.feed_bool(true);
                    state.feed_entity(entity);
                }
                None => state.feed_bool(false),
            }
        }
        state.feed_u64(self.runtime.len() as u64);
        for (id, entity) in self.runtime.iter() {
            state.feed_text(id);
            state.feed_entity(*entity);
        }
        let mut materials = self
            .materials
            .iter()
            .map(|(id, entity)| (id.as_str(), *entity))
            .collect::<Vec<_>>();
        materials.sort_unstable();
        state.feed_u64(materials.len() as u64);
        for (id, entity) in materials {
            state.feed_text(id);
            state.feed_entity(entity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SceneNode;
    use dome_ecs::World;

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    fn scene() -> Arc<Scene> {
        Arc::new(
            Scene::parse(
                "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\n[[nodes]]\nid = \"one\"\n[[nodes]]\nid = \"two\"\n",
                ".",
                "the node map scene",
                Arc::new(crate::Registry::default()),
            )
            .expect("the prefab parses"),
        )
    }

    fn world(scene: Arc<Scene>, reverse: bool, swap_material: bool) -> (World, Entity, Entity) {
        let mut world = World::new();
        let one = world.spawn();
        world.insert(
            one,
            SceneNode {
                id: String::from("one"),
            },
        );
        let two = world.spawn();
        world.insert(
            two,
            SceneNode {
                id: String::from("two"),
            },
        );
        let mut materials = vec![(String::from("a"), one), (String::from("b"), two)];
        if swap_material {
            materials[0].1 = two;
            materials[1].1 = one;
        }
        if reverse {
            materials.reverse();
        }
        world.insert_resource(NodeMap::new(
            scene,
            Arc::from(vec![one, two]),
            Arc::from(materials),
        ));
        (world, one, two)
    }

    #[test]
    fn node_map_state_ignores_material_order() {
        let (first, _, _) = world(scene(), false, false);
        let (second, _, _) = world(scene(), true, false);
        let (changed, _, _) = world(scene(), false, true);
        assert_eq!(digest(&first), digest(&second));
        assert_ne!(digest(&first), digest(&changed));
    }

    #[test]
    fn node_map_tracks_node_entities() {
        let scene = scene();
        let build = |reverse: bool| {
            let mut world = World::new();
            let one = world.spawn();
            let two = world.spawn();
            let entities = if reverse {
                vec![two, one]
            } else {
                vec![one, two]
            };
            world.insert_resource(NodeMap::new(
                Arc::clone(&scene),
                Arc::from(entities),
                Arc::from(Vec::<(String, Entity)>::new()),
            ));
            world
        };
        let first = build(false);
        let second = build(false);
        let changed = build(true);
        assert_eq!(digest(&first), digest(&second));
        assert_ne!(digest(&first), digest(&changed));
    }

    fn scene_with_material(roughness: f32) -> Arc<Scene> {
        Arc::new(
            Scene::parse(
                &format!(
                    "format = \"dome_prefab\"\nimages = []\nmeshes = []\n[[materials]]\nid = \"paint\"\nroughness = {roughness}\n[[nodes]]\nid = \"one\"\n[[nodes]]\nid = \"two\"\n"
                ),
                ".",
                "the material scene",
                Arc::new(crate::Registry::default()),
            )
            .expect("the prefab parses"),
        )
    }

    #[test]
    fn node_map_state_covers_the_scene_assets() {
        let build = |scene: Arc<Scene>| {
            let mut world = World::new();
            let one = world.spawn();
            let two = world.spawn();
            world.insert_resource(NodeMap::new(
                scene,
                Arc::from(vec![one, two]),
                Arc::from(vec![(String::from("paint"), one)]),
            ));
            world
        };
        let first = build(scene_with_material(0.4));
        let second = build(scene_with_material(0.4));
        let changed = build(scene_with_material(0.6));
        assert_eq!(digest(&first), digest(&second));
        assert_ne!(digest(&first), digest(&changed));
    }
}

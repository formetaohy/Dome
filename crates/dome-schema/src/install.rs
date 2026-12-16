use dome_ecs::{Entity, State, StateHasher};
use dome_scene::Scene;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct NodeMap {
    scene: Arc<Scene>,
    entities: Arc<[Entity]>,
    materials: Arc<[(String, Entity)]>,
}

impl NodeMap {
    pub(crate) fn new(
        scene: Arc<Scene>,
        entities: Arc<[Entity]>,
        materials: Arc<[(String, Entity)]>,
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
        }
    }

    pub fn id(&self, id: &str) -> Option<Entity> {
        self.entities.get(self.scene.node_index(id)?).copied()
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
        state.feed_u64(self.scene.nodes().len() as u64);
        for (index, node) in self.scene.nodes().iter().enumerate() {
            state.feed_text(node.id.as_str());
            if let Some(entity) = self.entities.get(index) {
                state.feed_entity(*entity);
            }
        }
        state.feed_u64(self.materials.len() as u64);
        for (id, entity) in self.materials.iter() {
            state.feed_text(id.as_str());
            state.feed_entity(*entity);
        }
    }
}

use dome_animation::Parameter;
use dome_math::{Transform, Vec3};
use dome_scene::{GraphId, MaterialId, MeshId, SkinId};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct InstanceRef {
    pub transform: Transform,
    pub tint: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshRef {
    pub mesh: MeshId,
    pub material: MaterialId,
    pub tint: Vec3,
    pub morph_weights: Option<[f32; 4]>,
    pub instances: Vec<InstanceRef>,
}

impl MeshRef {
    pub fn new(mesh: impl Into<MeshId>, material: impl Into<MaterialId>, tint: Vec3) -> Self {
        Self {
            mesh: mesh.into(),
            material: material.into(),
            tint,
            morph_weights: None,
            instances: Vec::new(),
        }
    }

    pub fn with_morph_weights(mut self, weights: [f32; 4]) -> Self {
        self.morph_weights = Some(weights);
        self
    }

    pub fn with_instances(mut self, instances: Vec<InstanceRef>) -> Self {
        self.instances = instances;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinRef {
    pub skin: SkinId,
}

impl SkinRef {
    pub fn new(skin: impl Into<SkinId>) -> Self {
        Self { skin: skin.into() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationRef {
    pub graph: GraphId,
    pub playing: bool,
    pub fade: f32,
    state: String,
    time: f32,
    parameters: BTreeMap<String, Parameter>,
}

impl AnimationRef {
    pub const DEFAULT_FADE: f32 = 0.25;

    pub fn new(graph: impl Into<GraphId>, playing: bool, fade: f32) -> Self {
        assert!(
            fade.is_finite() && fade >= 0.0,
            "an animation fade of {fade} is no finite non-negative span",
        );
        Self {
            graph: graph.into(),
            playing,
            fade,
            state: String::new(),
            time: 0.0,
            parameters: BTreeMap::new(),
        }
    }

    pub(crate) fn with_runtime(
        mut self,
        state: impl Into<String>,
        time: f32,
        parameters: BTreeMap<String, Parameter>,
    ) -> Self {
        self.state = state.into();
        self.time = time;
        self.parameters = parameters;
        self
    }

    pub(crate) fn state(&self) -> &str {
        &self.state
    }

    pub(crate) fn time(&self) -> f32 {
        self.time
    }

    pub(crate) fn parameters(&self) -> &BTreeMap<String, Parameter> {
        &self.parameters
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneNode {
    pub id: String,
}

impl dome_ecs::State for SceneNode {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        state.feed_text(self.id.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::{State, StateHasher};

    fn digest(node: &SceneNode) -> u64 {
        let mut state = StateHasher::new();
        node.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn scene_node_state_tracks_its_id() {
        let base = SceneNode {
            id: String::from("hero"),
        };
        assert_eq!(digest(&base), digest(&base.clone()));
        assert_ne!(
            digest(&base),
            digest(&SceneNode {
                id: String::from("rival"),
            })
        );
    }
}

use crate::material::Material;
use crate::mesh::Mesh;
use dome_ecs::{State, StateHasher};
use dome_math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshInstance {
    pub mesh: Mesh,
    pub material: Material,
    pub tint: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialBinding(pub Material);

impl State for MaterialBinding {
    fn feed_state(&self, state: &mut StateHasher) {
        self.0.feed_state(state);
    }
}

impl State for MeshInstance {
    fn feed_state(&self, state: &mut StateHasher) {
        self.mesh.feed_state(state);
        self.material.feed_state(state);
        state.feed_vec3(self.tint);
    }
}

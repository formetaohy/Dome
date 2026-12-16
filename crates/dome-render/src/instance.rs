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

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::World;

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    fn sample(index: u32, generation: u64) -> MeshInstance {
        MeshInstance {
            mesh: Mesh::simulated(index, generation, 11),
            material: Material::simulated(index + 3, generation + 1, 23),
            tint: Vec3::X,
        }
    }

    #[test]
    fn mesh_instance_state_ignores_resource_allocation_order() {
        let mut first = World::new();
        let entity = first.spawn();
        first.insert(entity, sample(0, 1));
        let mut second = World::new();
        let entity = second.spawn();
        second.insert(entity, sample(7, 9));
        assert_eq!(digest(&first), digest(&second));
        for changed in [
            MeshInstance {
                mesh: Mesh::simulated(0, 1, 12),
                ..sample(0, 1)
            },
            MeshInstance {
                material: Material::simulated(3, 2, 24),
                ..sample(0, 1)
            },
            MeshInstance {
                tint: Vec3::Y,
                ..sample(0, 1)
            },
        ] {
            let mut held = World::new();
            let entity = held.spawn();
            held.insert(entity, changed);
            assert_ne!(digest(&held), digest(&first));
        }
    }

    #[test]
    fn material_binding_state_tracks_its_material() {
        let first = MaterialBinding(Material::simulated(0, 1, 31));
        let second = MaterialBinding(Material::simulated(5, 8, 31));
        let third = MaterialBinding(Material::simulated(0, 1, 32));
        let mut state = StateHasher::new();
        first.feed_state(&mut state);
        let first = state.finish();
        let mut state = StateHasher::new();
        second.feed_state(&mut state);
        assert_eq!(first, state.finish());
        let mut state = StateHasher::new();
        third.feed_state(&mut state);
        assert_ne!(first, state.finish());
    }
}

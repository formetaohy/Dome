use crate::Shape;
use dome_ecs::{State, StateHasher};
use dome_math::{Quat, Vec3};

#[derive(Clone, Debug)]
pub(crate) struct Solid {
    pub position: Vec3,
    pub rotation: Quat,
    pub shape: Shape,
}

impl Solid {
    pub(crate) fn new(position: Vec3, rotation: Quat, shape: Shape) -> Self {
        Self {
            position,
            rotation,
            shape,
        }
    }

    pub(crate) fn to_local(&self, point: Vec3) -> Vec3 {
        self.rotation.inverse().rotate_vec3(point - self.position)
    }

    pub(crate) fn to_world(&self, point: Vec3) -> Vec3 {
        self.position + self.rotation.rotate_vec3(point)
    }
}

impl State for Solid {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.position);
        state.feed_quat(self.rotation);
        self.shape.feed_state(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::digest_state;

    fn sample() -> Solid {
        Solid::new(Vec3::ZERO, Quat::IDENTITY, Shape::sphere(0.5))
    }

    fn assert_field(name: &str, mutate: impl FnOnce(&mut Solid)) {
        let base = sample();
        let before = digest_state(&base);
        let mut held = sample();
        mutate(&mut held);
        assert_ne!(before, digest_state(&held), "{name}");
    }

    #[test]
    fn every_solid_field_reaches_the_digest() {
        assert_field("position", |solid| solid.position = Vec3::X);
        assert_field("rotation", |solid| {
            solid.rotation = Quat::from_axis_angle(Vec3::Y, 0.5)
        });
        assert_field("shape", |solid| solid.shape = Shape::cuboid(Vec3::ONE));
    }
}

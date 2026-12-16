use crate::body::Body;
use dome_ecs::{State, StateHasher};
use dome_math::{Vec2, Vec3};

pub(crate) struct Tangent {
    axes: [Vec3; 2],
    response: [Vec2; 2],
    pub(crate) impulse: Vec2,
}

impl Tangent {
    pub(crate) fn new(axes: [Vec3; 2]) -> Self {
        Self::revived(axes, Vec2::ZERO)
    }

    pub(crate) fn revived(axes: [Vec3; 2], impulse: Vec2) -> Self {
        Self {
            axes,
            response: [Vec2::ZERO; 2],
            impulse,
        }
    }

    pub(crate) fn axes(&self) -> [Vec3; 2] {
        self.axes
    }

    pub(crate) fn set_axes(&mut self, axes: [Vec3; 2]) {
        self.axes = axes;
    }

    pub(crate) fn set_impulse(&mut self, impulse: Vec2) {
        self.impulse = impulse;
    }

    pub(crate) fn world_impulse(&self) -> Vec3 {
        self.axes[0] * self.impulse.x + self.axes[1] * self.impulse.y
    }

    pub(crate) fn prepare(
        &mut self,
        first: &Body,
        second: &Body,
        offset_first: Vec3,
        offset_second: Vec3,
    ) {
        let [along, across] = self.axes;
        let direct = coupling(first, second, offset_first, offset_second, along, along);
        let mixed = coupling(first, second, offset_first, offset_second, along, across);
        let lateral = coupling(first, second, offset_first, offset_second, across, across);
        let determinant = direct * lateral - mixed * mixed;
        let scale = if determinant > 0.0 && determinant.is_finite() {
            1.0 / determinant
        } else {
            0.0
        };
        self.response = [
            Vec2::new(lateral * scale, -mixed * scale),
            Vec2::new(-mixed * scale, direct * scale),
        ];
    }

    pub(crate) fn solve(&mut self, relative: Vec3, limit: f32) -> Vec3 {
        let slip = Vec2::new(relative.dot(self.axes[0]), relative.dot(self.axes[1]));
        let change = Vec2::new(self.response[0].dot(slip), self.response[1].dot(slip));
        let total = held_within(self.impulse - change, limit);
        let applied = total - self.impulse;
        self.impulse = total;
        self.axes[0] * applied.x + self.axes[1] * applied.y
    }
}

pub(crate) fn coupling(
    first: &Body,
    second: &Body,
    offset_first: Vec3,
    offset_second: Vec3,
    first_axis: Vec3,
    second_axis: Vec3,
) -> f32 {
    let mut mass = (first.inverse_mass + second.inverse_mass) * first_axis.dot(second_axis);
    if first.movable() {
        mass += first_axis.dot(
            first
                .inverse_inertia
                .mul_vec3(offset_first.cross(second_axis))
                .cross(offset_first),
        );
    }
    if second.movable() {
        mass += first_axis.dot(
            second
                .inverse_inertia
                .mul_vec3(offset_second.cross(second_axis))
                .cross(offset_second),
        );
    }
    mass
}

fn held_within(vector: Vec2, limit: f32) -> Vec2 {
    let length = vector.length();
    if length > limit {
        vector * (limit / length)
    } else {
        vector
    }
}

impl State for Tangent {
    fn feed_state(&self, state: &mut StateHasher) {
        self.axes.feed_state(state);
        self.response.feed_state(state);
        self.impulse.feed_state(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::digest_state;

    #[test]
    fn every_tangent_field_reaches_the_digest() {
        let base = Tangent::new([Vec3::X, Vec3::Z]);
        let before = digest_state(&base);
        let mut held = Tangent::revived([Vec3::X, Vec3::Z], Vec2::ZERO);
        held.set_axes([Vec3::Y, Vec3::Z]);
        assert_ne!(before, digest_state(&held), "axes");
        let mut held = Tangent::revived([Vec3::X, Vec3::Z], Vec2::ZERO);
        held.response[0] = Vec2::new(1.0, 0.0);
        assert_ne!(before, digest_state(&held), "response");
        let mut held = Tangent::revived([Vec3::X, Vec3::Z], Vec2::ZERO);
        held.set_impulse(Vec2::new(1.0, 0.0));
        assert_ne!(before, digest_state(&held), "impulse");
    }
}

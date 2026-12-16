use dome_ecs::{State, StateHasher};
use dome_math::Vec3;

const POINT_SHADOW_NEAR_RATIO: f32 = 1.0e-3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalLight {
    pub color: Vec3,
    pub intensity: f32,
    pub shadow_distance: f32,
}

impl DirectionalLight {
    pub fn new(color: Vec3, intensity: f32, shadow_distance: f32) -> Self {
        assert!(
            color.x >= 0.0 && color.y >= 0.0 && color.z >= 0.0,
            "a directional light of color {color:?} emits a negative channel",
        );
        assert!(
            intensity > 0.0 && intensity.is_finite(),
            "a directional light of intensity {intensity} emits no radiance",
        );
        assert!(
            shadow_distance > 0.0 && shadow_distance.is_finite(),
            "a directional light of shadow distance {shadow_distance} shadows no depth",
        );
        Self {
            color,
            intensity,
            shadow_distance,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
}

impl PointLight {
    pub fn new(color: Vec3, intensity: f32, range: f32) -> Self {
        assert!(
            color.x >= 0.0 && color.y >= 0.0 && color.z >= 0.0,
            "a point light of color {color:?} emits a negative channel",
        );
        assert!(
            intensity > 0.0 && intensity.is_finite(),
            "a point light of intensity {intensity} emits no radiance",
        );
        assert!(
            range > 0.0 && range.is_finite(),
            "a point light of range {range} reaches no surface",
        );
        Self {
            color,
            intensity,
            range,
        }
    }
}

pub(crate) fn shadow_near(range: f32) -> f32 {
    range * POINT_SHADOW_NEAR_RATIO
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotLight {
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
    pub inner: f32,
    pub outer: f32,
}

impl SpotLight {
    pub fn new(color: Vec3, intensity: f32, range: f32, inner: f32, outer: f32) -> Self {
        assert!(
            color.x >= 0.0 && color.y >= 0.0 && color.z >= 0.0,
            "a spot light of color {color:?} emits a negative channel",
        );
        assert!(
            intensity > 0.0 && intensity.is_finite(),
            "a spot light of intensity {intensity} emits no radiance",
        );
        assert!(
            range > 0.0 && range.is_finite(),
            "a spot light of range {range} reaches no surface",
        );
        assert!(
            inner.is_finite()
                && outer.is_finite()
                && inner >= 0.0
                && outer > 0.0
                && inner <= outer
                && outer <= std::f32::consts::FRAC_PI_2,
            "a spot light of inner angle {inner} and outer angle {outer} holds no cone",
        );
        Self {
            color,
            intensity,
            range,
            inner,
            outer,
        }
    }
}

pub(crate) fn spot_basis(forward: Vec3) -> (Vec3, Vec3) {
    let hint = if forward.y.abs() > 0.99 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let right = forward.cross(hint).normalize();
    (right, right.cross(forward))
}

impl State for DirectionalLight {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.color);
        state.feed_f32(self.intensity);
        state.feed_f32(self.shadow_distance);
    }
}

impl State for PointLight {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.color);
        state.feed_f32(self.intensity);
        state.feed_f32(self.range);
    }
}

impl State for SpotLight {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.color);
        state.feed_f32(self.intensity);
        state.feed_f32(self.range);
        state.feed_f32(self.inner);
        state.feed_f32(self.outer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn every_light_field_reaches_the_digest() {
        let sun = DirectionalLight::new(Vec3::ONE, 1.0, 100.0);
        let rest = digest(&sun);
        assert_ne!(rest, digest(&DirectionalLight::new(Vec3::X, 1.0, 100.0)));
        assert_ne!(rest, digest(&DirectionalLight::new(Vec3::ONE, 2.0, 100.0)));
        assert_ne!(rest, digest(&DirectionalLight::new(Vec3::ONE, 1.0, 200.0)));
        let point = PointLight::new(Vec3::ONE, 1.0, 10.0);
        let rest = digest(&point);
        assert_ne!(rest, digest(&PointLight::new(Vec3::X, 1.0, 10.0)));
        assert_ne!(rest, digest(&PointLight::new(Vec3::ONE, 2.0, 10.0)));
        assert_ne!(rest, digest(&PointLight::new(Vec3::ONE, 1.0, 20.0)));
        let spot = SpotLight::new(Vec3::ONE, 1.0, 10.0, 0.2, 0.5);
        let rest = digest(&spot);
        assert_ne!(rest, digest(&SpotLight::new(Vec3::X, 1.0, 10.0, 0.2, 0.5)));
        assert_ne!(
            rest,
            digest(&SpotLight::new(Vec3::ONE, 2.0, 10.0, 0.2, 0.5))
        );
        assert_ne!(
            rest,
            digest(&SpotLight::new(Vec3::ONE, 1.0, 20.0, 0.2, 0.5))
        );
        assert_ne!(
            rest,
            digest(&SpotLight::new(Vec3::ONE, 1.0, 10.0, 0.1, 0.5))
        );
        assert_ne!(
            rest,
            digest(&SpotLight::new(Vec3::ONE, 1.0, 10.0, 0.2, 0.6))
        );
    }
}

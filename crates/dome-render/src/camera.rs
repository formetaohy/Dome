use crate::view::View;
use dome_ecs::{State, StateHasher};
use dome_math::{Mat4, Vec2, Vec3, Vec4};

#[derive(Clone, Copy)]
pub(crate) struct Sight {
    pub(crate) camera: Camera,
    pub(crate) transform: Mat4,
    pub(crate) aspect: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub vertical_fov: f32,
    pub near: f32,
    pub far: f32,
}

impl Camera {
    pub fn new(vertical_fov: f32, near: f32, far: f32) -> Self {
        let camera = Self {
            vertical_fov,
            near,
            far,
        };
        camera.check();
        camera
    }

    fn check(self) {
        assert!(
            self.near >= crate::abi::MIN_NEAR_PLANE && self.far > self.near && self.far.is_finite(),
            "a camera of near {} and far {} spans no depth",
            self.near,
            self.far,
        );
        assert!(
            self.vertical_fov > 0.0 && self.vertical_fov < std::f32::consts::PI,
            "a camera of {0} radians sees no cone",
            self.vertical_fov,
        );
    }

    pub fn view(self, transform: Mat4, aspect: f32) -> View {
        self.view_jittered(transform, aspect, Vec2::ZERO, 1, 1)
    }

    pub fn view_jittered(
        self,
        transform: Mat4,
        aspect: f32,
        jitter: Vec2,
        width: u32,
        height: u32,
    ) -> View {
        self.check();
        assert!(
            width > 0 && height > 0,
            "a {width} by {height} viewport holds no subpixel offset",
        );
        let eye = transform.translation();
        let forward = transform.rotation().rotate_vec3(Vec3::new(0.0, 0.0, -1.0));
        let up = transform.rotation().rotate_vec3(Vec3::Y);
        let projection = Mat4::perspective(self.vertical_fov, aspect, self.near, self.far);
        let vertical = -0.5;
        let offset = Vec4::new(
            jitter.x * 2.0 / width as f32,
            jitter.y / height as f32 / vertical,
            0.0,
            0.0,
        );
        let projection = Mat4::from_cols(
            projection.col(0),
            projection.col(1),
            projection.col(2) + Vec4::new(-offset.x, -offset.y, 0.0, 0.0),
            projection.col(3),
        );
        View::of(projection * Mat4::look_at(eye, eye + forward, up))
    }
}

impl State for Camera {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_f32(self.vertical_fov);
        state.feed_f32(self.near);
        state.feed_f32(self.far);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_at_minimum_near_is_accepted() {
        let camera = Camera::new(1.0, crate::abi::MIN_NEAR_PLANE, 100.0);
        assert_eq!(camera.near, crate::abi::MIN_NEAR_PLANE);
    }

    #[test]
    #[should_panic(expected = "spans no depth")]
    fn camera_below_minimum_near_is_rejected() {
        let _ = Camera::new(1.0, crate::abi::MIN_NEAR_PLANE * 0.5, 100.0);
    }

    fn digest(camera: &Camera) -> u64 {
        let mut state = StateHasher::new();
        camera.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn every_camera_field_reaches_the_digest() {
        let base = Camera::new(1.0, 0.1, 100.0);
        let rest = digest(&base);
        assert_ne!(rest, digest(&Camera::new(1.2, 0.1, 100.0)));
        assert_ne!(rest, digest(&Camera::new(1.0, 0.2, 100.0)));
        assert_ne!(rest, digest(&Camera::new(1.0, 0.1, 200.0)));
    }
}

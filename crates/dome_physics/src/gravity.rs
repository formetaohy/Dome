use dome_math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gravity(Vec3);

impl Gravity {
    pub const EARTH: Self = Self(Vec3::new(0.0, -9.81, 0.0));

    pub fn new(acceleration: Vec3) -> Self {
        assert!(
            acceleration.x.is_finite() && acceleration.y.is_finite() && acceleration.z.is_finite(),
            "gravity of {acceleration:?} drives no body",
        );
        assert!(
            acceleration.length_squared() > 0.0,
            "gravity of {acceleration:?} names no direction for up",
        );
        Self(acceleration)
    }

    pub fn acceleration(self) -> Vec3 {
        self.0
    }

    pub fn magnitude(self) -> f32 {
        self.0.length()
    }

    pub fn up(self) -> Vec3 {
        -self.0 / self.0.length()
    }
}

impl Default for Gravity {
    fn default() -> Self {
        Self::EARTH
    }
}

use crate::body::integrate_rotation;
use dome_math::{Quat, Vec3};

#[derive(Clone, Copy)]
pub(crate) struct Motion {
    pub position: Vec3,
    pub rotation: Quat,
    pub linear: Vec3,
    pub angular: Vec3,
}

impl Motion {
    pub(crate) fn at(&self, time: f32) -> (Vec3, Quat) {
        (
            self.position + self.linear * time,
            integrate_rotation(self.rotation, self.angular * time),
        )
    }
}

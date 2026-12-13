use dome_math::Vec3;
use dome_scene::EnvironmentId;

#[derive(Clone, Debug, PartialEq)]
pub struct EnvironmentRef {
    pub environment: EnvironmentId,
    pub intensity: f32,
    pub sky: bool,
    pub local: bool,
    pub blend: f32,
    pub fog_density: f32,
    pub fog_height: f32,
    pub fog_scale: f32,
    pub fog_color: Vec3,
    pub fog_volume: f32,
}

impl EnvironmentRef {
    pub fn new(environment: EnvironmentId) -> Self {
        Self {
            environment,
            intensity: 1.0,
            sky: true,
            local: false,
            blend: 1.0,
            fog_density: 0.0,
            fog_height: 0.0,
            fog_scale: 4.0,
            fog_color: Vec3::new(0.45, 0.5, 0.55),
            fog_volume: 0.0,
        }
    }

    pub fn probe(mut self, blend: f32) -> Self {
        self.local = true;
        self.blend = blend;
        self
    }
}

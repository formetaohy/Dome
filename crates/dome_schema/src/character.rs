use dome_math::Vec3;
use dome_physics::Character;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterRef {
    pub radius: f32,
    pub half_height: f32,
    pub step_height: f32,
    pub max_slope: f32,
    pub snap_distance: f32,
    pub velocity: Vec3,
    pub grounded: bool,
    pub ground_normal: Vec3,
}

impl Default for CharacterRef {
    fn default() -> Self {
        Self::observe(&Character::default())
    }
}

impl CharacterRef {
    pub fn character(&self) -> Character {
        let mut held = Character::new(self.radius, self.half_height);
        held.set_step_height(self.step_height);
        held.set_max_slope(self.max_slope.to_radians());
        held.set_snap_distance(self.snap_distance);
        held.set_velocity(self.velocity);
        held
    }

    pub(crate) fn observe(character: &Character) -> Self {
        Self {
            radius: character.radius(),
            half_height: character.half_height(),
            step_height: character.step_height(),
            max_slope: character.max_slope().to_degrees(),
            snap_distance: character.snap_distance(),
            velocity: character.velocity(),
            grounded: character.is_grounded(),
            ground_normal: character.ground_normal(),
        }
    }
}

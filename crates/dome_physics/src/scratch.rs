use crate::contact::Manifold;
use dome_ecs::Entity;

#[derive(Default)]
pub struct Scratch {
    pub(crate) manifold: Vec<Manifold>,
    pub(crate) triangle: Vec<u32>,
    pub(crate) candidate: Vec<Entity>,
    pub(crate) hit: Vec<(Entity, f32)>,
}

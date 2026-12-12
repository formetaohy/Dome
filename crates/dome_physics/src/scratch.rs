use crate::contact::Manifold;
use dome_ecs::Entity;

#[derive(Default)]
pub struct Scratch {
    pub(crate) manifold: Vec<Manifold>,
    pub(crate) triangle: Vec<u32>,
    pub(crate) candidate: Vec<Entity>,
    pub(crate) hit: Vec<(Entity, f32)>,
    pub(crate) asleep: Vec<bool>,
    pub(crate) woken: Vec<usize>,
    pub(crate) pairs: Vec<(usize, usize)>,
}

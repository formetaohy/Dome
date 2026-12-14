use crate::abi::{BatchRecord, InstanceRecord, PointLightRecord};
use crate::frame::Batch;
use dome_ecs::Entity;
use dome_math::{Mat4, Vec3};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Scratch {
    pub(super) entities: Vec<Entity>,
    pub(super) spheres: Vec<(Vec3, f32)>,
    pub(super) swept: Vec<(Vec3, f32)>,
    pub(super) damaged: Vec<u32>,
    pub(super) changed: Vec<(Entity, Option<(Vec3, f32)>)>,
    pub(super) records: Vec<InstanceRecord>,
    pub(super) runs: Vec<Range<u32>>,
    pub(super) batches: Vec<Batch>,
    pub(super) batch_records: Vec<BatchRecord>,
    pub(super) batch_runs: Vec<Range<u32>>,
    pub(super) lights: Vec<PointLightRecord>,
    pub(super) gathered_lights: Vec<(Entity, PointLightRecord)>,
    pub(super) light_entities: Vec<Entity>,
    pub(super) casting: Vec<(u32, PointLightRecord)>,
    pub(super) spot_angles: Vec<(f32, f32)>,
    pub(super) dirty: Vec<u32>,
    pub(super) erased: Vec<Entity>,
    pub(super) joints: Vec<(Mat4, Mat4)>,
    pub(super) candidates: Vec<Entity>,
}

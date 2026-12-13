use std::mem::size_of;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Fvec4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Uvec4 {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub w: u32,
}

mod constants {
    include!(concat!(env!("OUT_DIR"), "/constants.rs"));
}

pub use constants::*;

const _: () = assert!(
    size_of::<AtmosphereRecord>() * ATMOSPHERE_RECORDS as usize == 512,
    "an atmosphere writes its four pass records into one setup buffer",
);

const _: () = assert!(
    IRRADIANCE_WORDS as usize * 4 == size_of::<IrradianceRecord>(),
    "the irradiance reduction strides the record its shader reads",
);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv1: [f32; 2],
    pub color: [f32; 4],
    pub tangent: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkinVertexRecord {
    pub joints: Uvec4,
    pub weights: Fvec4,
}

mod records {
    use super::{Fvec4, Uvec4};
    use std::mem::size_of;

    include!(concat!(env!("OUT_DIR"), "/records.rs"));
}

pub use records::*;

impl SkinVertexRecord {
    pub const fn new(joints: [u32; 4], weights: [f32; 4]) -> Self {
        Self {
            joints: Uvec4 {
                x: joints[0],
                y: joints[1],
                z: joints[2],
                w: joints[3],
            },
            weights: Fvec4 {
                x: weights[0],
                y: weights[1],
                z: weights[2],
                w: weights[3],
            },
        }
    }
}

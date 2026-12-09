use super::prepare::MeshData;
use dome_audio::{Channels, Sound, Source};
use dome_math::Vec3;
use dome_render::{MaterialDesc, SkinVertexRecord};
use dome_scene::Shape;
use std::sync::Arc;

const IMAGE_TEXEL: [u8; 4] = [255, 0, 255, 255];
const SAMPLE_RATE: u32 = 48_000;
const SILENT_FRAME: f32 = 0.0;

pub(super) fn texel() -> Vec<u8> {
    IMAGE_TEXEL.to_vec()
}

pub(super) fn material_desc() -> MaterialDesc {
    MaterialDesc::new(Vec3::new(0.5, 0.5, 0.5))
}

pub(super) fn mesh() -> MeshData {
    let vertices = Shape::Cube.vertices();
    let weights = vec![SkinVertexRecord::new([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]); vertices.len()];
    let positions = vertices
        .iter()
        .map(|vertex| vertex.position)
        .collect::<Vec<_>>()
        .into();
    let indices = (0..vertices.len() as u32).collect();
    MeshData {
        vertices,
        indices,
        skin: Some(weights),
        positions,
    }
}

pub(super) fn sound() -> Source {
    Source::decoded(Arc::new(Sound::new(
        SAMPLE_RATE,
        Channels::Mono,
        vec![SILENT_FRAME],
    )))
}

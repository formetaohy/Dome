use dome_audio::{Channels, Sound, Source};
use dome_math::Vec3;
use dome_render::{CookedMesh, MaterialDesc, SkinVertexRecord};
use dome_scene::Shape;
use std::sync::Arc;

const SAMPLE_RATE: u32 = 48_000;
const SILENT_FRAME: f32 = 0.0;

pub(super) fn material_desc() -> MaterialDesc {
    MaterialDesc::new(Vec3::new(0.5, 0.5, 0.5))
}

pub(super) fn mesh() -> CookedMesh {
    let vertices = Shape::Cube.vertices();
    let weights = vec![SkinVertexRecord::new([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]); vertices.len()];
    let indices = (0..vertices.len() as u32).collect::<Vec<_>>();
    CookedMesh::cook(&vertices, &indices, Some(&weights), &[], [0.0; 4])
}

pub(super) fn sound() -> Source {
    Source::decoded(Arc::new(Sound::new(
        SAMPLE_RATE,
        Channels::Mono,
        vec![SILENT_FRAME],
    )))
}

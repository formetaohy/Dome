use super::prepare::{ImageBytes, MeshData};
use super::work::EnvironmentData;
use dome_animation::{Clip, Interpolation, Property, Track};
use dome_audio::{Channels, Sound, Source};
use dome_math::{Mat4, Vec3};
use dome_render::{MaterialDesc, SkinVertexRecord};
use dome_scene::{AnimationEntry, MaterialAsset, MaterialEntry, Scene, Shape, SkinData, SkinEntry};
use std::sync::Arc;

const IMAGE_TEXEL: [u8; 4] = [255, 0, 255, 255];
const SAMPLE_RATE: u32 = 48_000;
const SILENT_FRAME: f32 = 0.0;

pub(super) fn image() -> ImageBytes {
    ImageBytes {
        width: 1,
        height: 1,
        rgba: Arc::from(IMAGE_TEXEL),
    }
}

pub(super) fn texel() -> Vec<u8> {
    IMAGE_TEXEL.to_vec()
}

pub(super) fn material(entry: &MaterialEntry) -> MaterialEntry {
    MaterialEntry::new(entry.id.as_str(), MaterialAsset::grey())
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

pub(super) fn skin(entry: &SkinEntry) -> SkinData {
    SkinData::new(
        entry
            .asset
            .joints()
            .iter()
            .cloned()
            .map(|joint| (joint, Mat4::IDENTITY)),
    )
}

pub(super) fn animation(scene: &Scene, entry: &AnimationEntry) -> Arc<Clip> {
    let tracks = entry
        .asset
        .targets()
        .iter()
        .map(|target| {
            let translation = scene
                .node_index(target.as_str())
                .map(|index| scene.transform(index).translation)
                .unwrap_or(Vec3::ZERO);
            Track::new(
                target.as_str(),
                Property::Translation,
                Interpolation::Linear,
                vec![0.0],
                vec![translation.x, translation.y, translation.z],
            )
            .expect("a placeholder animation track is valid")
        })
        .collect::<Vec<_>>();
    Arc::new(Clip::new(tracks))
}

pub(super) fn sound() -> Source {
    Source::decoded(Arc::new(Sound::new(
        SAMPLE_RATE,
        Channels::Mono,
        vec![SILENT_FRAME],
    )))
}

pub(super) fn environment() -> EnvironmentData {
    EnvironmentData::Empty
}

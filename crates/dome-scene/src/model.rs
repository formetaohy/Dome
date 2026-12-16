use crate::animation::AnimationEntry;
use crate::image::ImageEntry;
use crate::material::MaterialEntry;
use crate::mesh::MeshEntry;
use crate::node::Node;
use crate::skin::SkinEntry;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct ModelEntry {
    pub id: String,
    pub path: PathBuf,
}

impl ModelEntry {
    pub fn new(id: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            id: id.into(),
            path: path.into(),
        }
    }
}

impl crate::table::Identified for ModelEntry {
    fn id(&self) -> &str {
        &self.id
    }
}

#[derive(Default)]
pub struct ModelExpansion {
    pub images: Vec<ImageEntry>,
    pub materials: Vec<MaterialEntry>,
    pub meshes: Vec<MeshEntry>,
    pub skins: Vec<SkinEntry>,
    pub animations: Vec<AnimationEntry>,
    pub nodes: Vec<Node>,
}

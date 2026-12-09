use crate::reference::{ModelId, NodeId};
use dome_math::Mat4;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct SkinAsset {
    model: ModelId,
    skin: u32,
    joints: Vec<NodeId>,
}

impl SkinAsset {
    pub fn project(
        model: ModelId,
        skin: u32,
        joint_count: u32,
        node_of: impl FnMut(u32) -> Result<NodeId, String>,
    ) -> Result<Self, String> {
        assert!(
            joint_count > 0,
            "the skin asset {model} {skin} projects a model skin of no joint",
        );
        let joints = (0..joint_count)
            .map(node_of)
            .collect::<Result<Vec<NodeId>, String>>()?;
        Ok(Self {
            model,
            skin,
            joints,
        })
    }

    pub fn model_of(&self) -> &ModelId {
        &self.model
    }

    pub fn index(&self) -> u32 {
        self.skin
    }

    pub fn joints(&self) -> &[NodeId] {
        &self.joints
    }

    pub(crate) fn rebased(&self, prefix: &str) -> Self {
        Self {
            model: self.model.clone(),
            skin: self.skin,
            joints: self
                .joints
                .iter()
                .map(|joint| NodeId::new(format!("{prefix}{joint}")))
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkinEntry {
    pub id: String,
    pub asset: SkinAsset,
}

impl SkinEntry {
    pub fn new(id: impl Into<String>, asset: SkinAsset) -> Self {
        Self {
            id: id.into(),
            asset,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkinJoint {
    node: NodeId,
    inverse_bind: Mat4,
}

impl SkinJoint {
    pub fn node(&self) -> &NodeId {
        &self.node
    }

    pub fn inverse_bind(&self) -> Mat4 {
        self.inverse_bind
    }
}

#[derive(Clone)]
pub struct SkinData {
    joints: Arc<[SkinJoint]>,
}

impl SkinData {
    pub fn new(joints: impl IntoIterator<Item = (NodeId, Mat4)>) -> Self {
        let joints = joints
            .into_iter()
            .map(|(node, inverse_bind)| SkinJoint { node, inverse_bind })
            .collect::<Vec<SkinJoint>>();
        assert!(!joints.is_empty(), "a skin of no joint deforms no vertex",);
        Self {
            joints: joints.into(),
        }
    }

    pub fn joints(&self) -> &[SkinJoint] {
        &self.joints
    }
}

impl crate::table::Identified for SkinEntry {
    fn id(&self) -> &str {
        &self.id
    }
}

mod animation;
mod assemble;
mod asset_schema;
mod change;
mod component;
mod diff;
mod digest;
mod environment;
pub mod field;
mod field_schema;
mod folder;
mod graph;
mod image;
mod material;
mod mesh;
mod model;
mod node;
mod nodes;
mod object;
mod owner;
mod parse;
mod prefab;
mod reference;
mod revision;
mod scene;
mod scene_value;
mod schema;
mod shape;
mod skin;
mod sound;
mod structured;
mod table;
pub mod transform;
mod validation;
mod value;
mod view;

pub use animation::{AnimationAsset, AnimationEntry};
pub use asset_schema::{asset_schema, entry_fields, enum_domains, object_schema};
pub use change::Changed;
pub use component::{
    Component, ComponentField, ComponentSpec, FieldDefault, ObjectBinding, ObservedBranch,
    ObservedCondition, Reach, ReferenceKind, RuntimeAccess, RuntimeField, Schema,
};
pub use diff::diff;
pub use dome_gltf::Cancel;
pub use dome_material::TextureSlot;
pub use dome_render::environment::Atmosphere;
pub use environment::{EnvironmentEntry, EnvironmentSource};
pub use field::Axis;
pub use field_schema::{FieldMetadata, FieldRange, FieldType, LengthRange, VectorSize, field_maps};
pub use folder::{Folder, relative_path};
pub use graph::{
    GraphAsset, GraphCondition, GraphEntry, GraphParameter, GraphState, GraphTransition,
};
pub use image::{ImageEntry, ImageSource};
pub use material::{
    MaterialAsset, MaterialEntry, MaterialTexture, TEXTURE_SLOT_NAMES, TEXTURE_SLOTS,
};
pub use mesh::{Geometry, MeshAsset, MeshEntry, MeshSkin};
pub use model::{ModelEntry, ModelExpansion};
pub use node::{InstanceOverride, Node};
pub use nodes::Nodes;
pub use object::{
    FieldValue, ObjectAccess, ObjectFields, ObjectSpec, StructuredEntry, check_domain_value,
    check_field_references, check_field_scene, check_field_typed, check_field_value,
    check_object_fields, check_reference_id, check_structured, enum_values, parse_enum_field,
    parse_optional_enum_field, parse_reference_field, structured_fields,
};
pub use prefab::SceneCache;
pub use reference::{
    AnimationId, AudioBusId, EnvironmentId, GraphId, ImageId, MaterialId, MeshId, ModelId, NodeId,
    SkinId, SoundId, valid_id,
};
pub use scene::Scene;
pub use scene_value::SceneValue;
pub use schema::{
    EnumDomain, described_object, described_spec, format_object, prefab_schema, scene_objects,
    scene_schema,
};
pub use shape::Shape;
pub use skin::{SkinAsset, SkinData, SkinEntry, SkinJoint};
pub use sound::SoundEntry;
pub use value::{Effect, Value};
pub use view::ViewLayout;

#[doc(hidden)]
pub mod __private {
    pub use crate::{
        Axis, ComponentField, ComponentSpec, Effect, FieldDefault, FieldMetadata, FieldRange,
        FieldType, LengthRange, ObservedBranch, ObservedCondition, Reach, RuntimeAccess,
        RuntimeField, Scene, SceneValue, Value, VectorSize, field_maps,
    };

    pub use dome_toml::{Fields, Toml, floats};
}

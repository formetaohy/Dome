mod animation_library;
mod assets;
mod body;
mod character;
mod collider;
mod component;
mod environment;
mod graph_library;
mod install;
mod joint;
mod model;
mod node;
mod registry;
mod runtime;
mod schema;
mod sync;
mod validate;

pub use animation_library::AnimationLibrary;
pub use assets::Assets;
pub use body::BodyRef;
pub use character::CharacterRef;
pub use collider::{ColliderRef, ShapeKind};
pub use component::{NodeComponents, SceneComponent};
pub use dome_derive::SceneComponent;
pub use dome_ecs::{Entity, World};
pub use environment::EnvironmentRef;
pub use graph_library::GraphLibrary;
pub use install::NodeMap;
pub use joint::JointRef;
pub use model::{expand as expand_model, skin_vertex, vertex};
pub use node::{AnimationRef, InstanceRef, MeshRef, SceneNode, SkinRef};
pub use registry::{
    AudioBusRef, AudioCompressorRef, AudioFilterRef, AudioListenerRef, AudioReverbRef,
    AudioSourceRef, CAMERA, Registry,
};
pub use runtime::{
    WriteScript, observe_document, observe_materials, observe_runtime, read_runtime_property,
    set_runtime_property,
};
pub use schema::SchemaFragment;
pub use sync::SceneSync;

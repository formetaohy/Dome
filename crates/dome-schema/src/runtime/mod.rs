mod edit;
pub(crate) mod material;
pub(crate) mod observe;
mod spawn;
pub(crate) mod transform;
pub(crate) mod writes;

pub use edit::{read_runtime_property, set_runtime_property};
pub use material::observe_materials;
pub use observe::{observe_document, observe_runtime, validate_observation};
pub use spawn::{
    RuntimeAssets, RuntimeNodes, SpawnedNodes, instantiate_prefab, instantiate_template,
};
pub use writes::WriteScript;

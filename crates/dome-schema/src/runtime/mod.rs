mod edit;
pub(crate) mod material;
mod observation;
#[cfg(test)]
mod observation_tests;
pub(crate) mod observe;
mod spawn;
pub(crate) mod transform;
pub(crate) mod writes;

pub use edit::{read_runtime_property, set_runtime_property};
pub use material::observe_materials;
pub use observation::validate_observation;
pub use observe::{observe_document, observe_runtime};
pub(crate) use spawn::migrate_runtime;
pub use spawn::{
    RuntimeAssets, RuntimeNodes, SpawnedNodes, instantiate_prefab, instantiate_template,
};
pub use writes::WriteScript;

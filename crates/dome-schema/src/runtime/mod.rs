mod edit;
pub(crate) mod material;
pub(crate) mod observe;
pub(crate) mod transform;
pub(crate) mod writes;

pub use edit::{read_runtime_property, set_runtime_property};
pub use material::observe_materials;
pub use observe::{observe_document, observe_runtime};
pub use writes::WriteScript;

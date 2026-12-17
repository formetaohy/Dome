mod compile;
mod effects;
mod host;
mod query;
mod runner;
mod scripts;

pub use ambra_bytecode::Module;
pub use ambra_semantic::{HostSignature, Type};
pub use ambra_syntax::Diagnostic;
pub use ambra_vm::{Trap, Value};
pub use compile::{ScriptError, compile, compile_folder};
pub use dome_ecs::Kind;
pub use host::{Call, Hosts};
pub use scripts::{ScriptSpawned, Scripts, reset};

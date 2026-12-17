mod compile;
mod effects;
mod event;
mod host;
mod query;
mod runner;
mod scripts;
mod state;

pub use ambra_bytecode::{GlobalType, Module, Phase};
pub use ambra_semantic::{EventSignature, HostSignature, Intrinsic, Type};
pub use ambra_syntax::{Diagnostic, Keyword};
pub use ambra_vm::{Budget, Limits, Trap, Value};
pub use compile::{ScriptError, compile, compile_folder};
pub use dome_ecs::Kind;
pub use event::{EventValue, ScriptEvent, ScriptEvents};
pub use host::{Call, Hosts};
pub use scripts::{ScriptSpawned, Scripts, reset};
pub use state::{ScriptState, ScriptValue};

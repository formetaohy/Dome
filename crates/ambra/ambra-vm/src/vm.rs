use crate::context::Context;
use crate::journal::Journal;
use crate::limits::{Budget, Limits};
use crate::trap::Trap;
use crate::value::Value;
use ambra_bytecode::Module;
use dome_ecs::Entity;

pub(crate) const MAXIMUM_DEPTH: usize = 256;

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub(crate) function: u32,
    pub(crate) base: usize,
    pub(crate) pc: usize,
    pub(crate) dst: u8,
}

pub(crate) enum Outcome {
    Returned(Value),
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    Stopped,
}

pub struct Savepoint {
    globals: Vec<Value>,
}

pub struct Vm {
    pub(crate) stack: Vec<Value>,
    pub(crate) frames: Vec<Frame>,
    pub(crate) globals: Vec<Value>,
    pub(crate) journal: Journal,
}

impl Vm {
    pub fn new(module: &Module) -> Self {
        let globals = module
            .globals
            .iter()
            .map(|global| Value::constant(&global.value, module))
            .collect();
        Self {
            stack: Vec::new(),
            frames: Vec::new(),
            globals,
            journal: Journal::new(),
        }
    }

    pub fn globals(&self) -> &[Value] {
        &self.globals
    }

    pub fn set_globals(&mut self, globals: Vec<Value>) {
        assert_eq!(
            globals.len(),
            self.globals.len(),
            "the ambra machine restores {} globals where it holds {}",
            globals.len(),
            self.globals.len(),
        );
        self.globals = globals;
    }

    pub fn savepoint(&mut self) -> Savepoint {
        assert!(
            self.journal.is_empty(),
            "an ambra transaction begins where the last one settled",
        );
        Savepoint {
            globals: self.globals.clone(),
        }
    }

    pub fn commit(&mut self, savepoint: Savepoint) {
        assert_eq!(
            savepoint.globals.len(),
            self.globals.len(),
            "a savepoint of {} globals commits {}",
            savepoint.globals.len(),
            self.globals.len(),
        );
        self.journal.commit();
    }

    pub fn rewind(&mut self, savepoint: Savepoint) {
        assert_eq!(
            savepoint.globals.len(),
            self.globals.len(),
            "a savepoint of {} globals rewinds {}",
            savepoint.globals.len(),
            self.globals.len(),
        );
        self.journal.rewind();
        self.globals = savepoint.globals;
    }

    pub fn call(
        &mut self,
        module: &Module,
        function: u32,
        arguments: &[Value],
        context: &mut dyn Context,
    ) -> Result<Value, Trap> {
        self.call_with(
            module,
            function,
            arguments,
            context,
            &mut Budget::new(Limits::default()),
        )
    }

    pub fn call_with(
        &mut self,
        module: &Module,
        function: u32,
        arguments: &[Value],
        context: &mut dyn Context,
        budget: &mut Budget,
    ) -> Result<Value, Trap> {
        match self.invoke(module, function, arguments, context, budget)? {
            Outcome::Returned(value) => Ok(value),
            Outcome::Stopped => Err(Trap::new(format!(
                "the ambra function {} stops where its caller awaits a value",
                module.functions[function as usize].name,
            ))),
        }
    }

    pub fn boot(
        &mut self,
        module: &Module,
        function: u32,
        context: &mut dyn Context,
    ) -> Result<(), Trap> {
        self.boot_with(
            module,
            function,
            context,
            &mut Budget::new(Limits::default()),
        )
    }

    pub fn boot_with(
        &mut self,
        module: &Module,
        function: u32,
        context: &mut dyn Context,
        budget: &mut Budget,
    ) -> Result<(), Trap> {
        self.call_with(module, function, &[], context, budget)
            .map(|_| ())
    }

    pub fn run(
        &mut self,
        module: &Module,
        function: u32,
        entity: Option<Entity>,
        components: &[u32],
        context: &mut dyn Context,
    ) -> Result<RunOutcome, Trap> {
        self.run_with(
            module,
            function,
            entity,
            components,
            context,
            &mut Budget::new(Limits::default()),
        )
    }

    pub fn run_with(
        &mut self,
        module: &Module,
        function: u32,
        entity: Option<Entity>,
        components: &[u32],
        context: &mut dyn Context,
        budget: &mut Budget,
    ) -> Result<RunOutcome, Trap> {
        self.enter(module, function);
        if let Some(entity) = entity {
            self.stack.push(Value::Entity(entity));
        }
        for row in components {
            self.stack.push(Value::Component(*row));
        }
        self.start(module, function);
        let outcome = self.execute(module, context, budget);
        match self.settle(outcome)? {
            Outcome::Returned(_) => Ok(RunOutcome::Completed),
            Outcome::Stopped => Ok(RunOutcome::Stopped),
        }
    }

    fn invoke(
        &mut self,
        module: &Module,
        function: u32,
        arguments: &[Value],
        context: &mut dyn Context,
        budget: &mut Budget,
    ) -> Result<Outcome, Trap> {
        self.enter(module, function);
        self.stack.extend_from_slice(arguments);
        self.start(module, function);
        let outcome = self.execute(module, context, budget);
        self.settle(outcome)
    }

    fn settle(&mut self, outcome: Result<Outcome, Trap>) -> Result<Outcome, Trap> {
        if outcome.is_err() {
            self.stack.clear();
            self.frames.clear();
        }
        outcome
    }

    fn enter(&mut self, module: &Module, function: u32) {
        assert!(
            self.frames.is_empty() && self.stack.is_empty(),
            "an ambra machine runs one call at a time",
        );
        assert!(
            !module.functions.is_empty(),
            "an ambra module holds no function {}",
            function,
        );
    }

    fn start(&mut self, module: &Module, function: u32) {
        let registers = module.functions[function as usize].registers as usize;
        assert!(
            self.stack.len() <= registers,
            "the call passes more arguments than the function {} holds",
            module.functions[function as usize].name,
        );
        self.stack.resize(registers, Value::Unit);
        self.frames.push(Frame {
            function,
            base: 0,
            pc: 0,
            dst: 0,
        });
    }
}

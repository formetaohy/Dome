use crate::compile::ScriptError;
use crate::effects::Effects;
use crate::event::ScriptEvents;
use crate::host::Hosts;
use crate::parallel::{self, ParallelPlan};
use crate::query::Matches;
use crate::runner::Runner;
use crate::state::{ScriptState, ScriptValue};
use ambra_bytecode::{Kind, Module, Phase, ValueType};
use ambra_vm::{Budget, Limits, RunOutcome, Savepoint, Trap, Value, Vm};
use dome_ecs::{Dynamic, Layout, World};
use std::path::Path;

pub struct ScriptSpawned;

impl dome_ecs::State for ScriptSpawned {
    fn feed_state(&self, _state: &mut dome_ecs::StateHasher) {}
}

pub struct Scripts {
    module: Module,
    layout: Vec<Layout>,
    vm: Vm,
    hosts: Hosts,
    matches: Matches,
    effects: Effects,
    limits: Limits,
    plan: ParallelPlan,
}

pub fn reset(world: &mut World) {
    let spawned = world
        .iter::<ScriptSpawned>()
        .map(|(entity, _)| entity)
        .collect::<Vec<_>>();
    for entity in spawned {
        world.despawn(entity);
    }
    world.remove_resource::<ScriptState>();
    if let Some(events) = world.resource_mut::<ScriptEvents>() {
        events.clear();
    }
    world.run_reset_hooks();
}

impl Scripts {
    pub fn load(root: &Path, hosts: Hosts) -> Result<Self, ScriptError> {
        Self::load_with_limits(root, hosts, Limits::default())
    }

    pub fn load_with_limits(
        root: &Path,
        hosts: Hosts,
        limits: Limits,
    ) -> Result<Self, ScriptError> {
        let module = crate::compile_folder(root, &hosts)?;
        Ok(Self::with_limits(module, hosts, limits))
    }

    pub fn new(module: Module, hosts: Hosts) -> Self {
        Self::with_limits(module, hosts, Limits::default())
    }

    pub fn with_limits(module: Module, hosts: Hosts, limits: Limits) -> Self {
        let plan = ParallelPlan::new(&module);
        let vm = Vm::new(&module);
        let layout = module
            .components
            .iter()
            .map(|component| {
                let fields = component
                    .fields
                    .iter()
                    .map(|field| module.dynamic_type(&field.ty))
                    .collect::<Vec<_>>();
                Layout::new(component.name.clone(), fields)
            })
            .collect();
        Self {
            module,
            layout,
            vm,
            hosts,
            matches: Matches::new(),
            effects: Effects::new(),
            limits,
            plan,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    pub fn module(&self) -> &Module {
        &self.module
    }

    pub fn globals(&self) -> &[Value] {
        self.vm.globals()
    }

    pub fn snapshot(&self) -> ScriptState {
        ScriptState::new(
            self.module
                .globals
                .iter()
                .enumerate()
                .map(|(index, global)| {
                    (
                        global.name.clone(),
                        ScriptValue::from_value(&self.vm.globals()[index], &self.module),
                    )
                })
                .collect(),
        )
    }

    pub fn boot(&mut self, world: &mut World) -> Result<(), Trap> {
        ensure_events(world);
        let previous = world.reset_dynamic(&self.layout);
        let Some(function) = self.module.boot else {
            self.publish(world);
            return Ok(());
        };
        let savepoint = self.vm.savepoint();
        let outcome = {
            let mut budget = Budget::new(self.limits);
            let mut runner = Runner {
                world,
                hosts: &mut self.hosts,
                effects: &mut self.effects,
                phase: Phase::Update,
            };
            self.vm
                .boot_with(&self.module, function, &mut runner, &mut budget)
        };
        let outcome = match self.settle(world, savepoint, outcome) {
            Ok(()) => Ok(()),
            Err(trap) => {
                world.restore_dynamic(previous, &self.layout);
                Err(trap)
            }
        };
        self.publish(world);
        outcome
    }

    pub fn replace(&mut self, mut fresh: Scripts, world: &mut World) -> Result<(), Trap> {
        let mut next = Dynamic::with_layout(&fresh.layout);
        for (component_index, component) in fresh.module.components.iter().enumerate() {
            let old_component = self
                .module
                .components
                .iter()
                .position(|held| held.name == component.name);
            let old_rows =
                old_component.is_some_and(|index| !world.dynamic().column(index as u16).is_empty());
            let sources = component
                .fields
                .iter()
                .map(|field| {
                    old_component.and_then(|index| {
                        let target = fresh.module.dynamic_type(&field.ty);
                        self.module.components[index]
                            .fields
                            .iter()
                            .position(|held| {
                                held.name == field.name
                                    && self.module.dynamic_type(&held.ty) == target
                            })
                    })
                })
                .collect::<Vec<_>>();
            let defaults = component
                .fields
                .iter()
                .enumerate()
                .map(|(index, field)| {
                    if sources[index].is_some() || !old_rows {
                        return Ok(None);
                    }
                    let default = field.default.as_ref().ok_or_else(|| {
                        Trap::new(format!(
                            "the ambra script reloads the component {} but its field {} holds no default to fill the rows it keeps",
                            component.name, field.name,
                        ))
                    })?;
                    let value = Value::constant(default, &fresh.module);
                    Ok(Some(dome_ecs::Value::from(&value)))
                })
                .collect::<Result<Vec<_>, Trap>>()?;
            let Some(old_index) = old_component else {
                continue;
            };
            let old_index = old_index as u16;
            for entity in world.dynamic().entities(old_index) {
                let row = world
                    .dynamic()
                    .row(old_index, entity)
                    .expect("a dynamic component column holds the row it lists");
                let values = (0..component.fields.len())
                    .map(|index| match sources[index] {
                        Some(old_field) => world
                            .dynamic()
                            .read(row, old_index, old_field as u16)
                            .clone(),
                        None => defaults[index]
                            .clone()
                            .expect("a required migrated field holds its default"),
                    })
                    .collect::<Vec<_>>();
                next.insert(entity, component_index as u16, &values);
            }
        }
        let mut globals = fresh.vm.globals().to_vec();
        for (index, global) in fresh.module.globals.iter().enumerate() {
            let Some(old_index) = self
                .module
                .globals
                .iter()
                .position(|held| held.name == global.name)
            else {
                continue;
            };
            let held = &self.vm.globals()[old_index];
            if holds_global(&fresh.module, &global.ty, held) {
                globals[index] = held.clone();
            }
        }
        fresh.vm.set_globals(globals);
        let old = world.replace_dynamic(next);
        drop(old);
        *self = fresh;
        self.publish(world);
        Ok(())
    }

    pub fn update(&mut self, world: &mut World) -> Result<(), Trap> {
        ensure_events(world);
        let events = self.dispatch_events(world, Phase::Update);
        let phase = self.phase(world, Phase::Update);
        match (events, phase) {
            (Err(trap), _) => Err(trap),
            (Ok(()), result) => result,
        }
    }

    pub fn fixed(&mut self, world: &mut World) -> Result<(), Trap> {
        ensure_events(world);
        let events = self.dispatch_events(world, Phase::Fixed);
        let phase = self.phase(world, Phase::Fixed);
        match (events, phase) {
            (Err(trap), _) => Err(trap),
            (Ok(()), result) => result,
        }
    }

    fn dispatch_events(&mut self, world: &mut World, phase: Phase) -> Result<(), Trap> {
        let pending = world
            .resource::<ScriptEvents>()
            .expect("an application keeps its script events")
            .len_in(phase);
        let mut fault = None;
        for _ in 0..pending {
            let Some(event) = world
                .resource::<ScriptEvents>()
                .and_then(|events| events.front_in(phase).cloned())
            else {
                break;
            };
            let handlers = self
                .module
                .events
                .iter()
                .filter(|handler| handler.name == event.name && handler.phase == phase)
                .map(|handler| (handler.function, handler.params.clone()))
                .collect::<Vec<_>>();
            if handlers.is_empty() {
                world
                    .resource_mut::<ScriptEvents>()
                    .expect("an application keeps its script events")
                    .pop_front_in(phase);
                continue;
            }
            let savepoint = self.vm.savepoint();
            let mut budget = Budget::new(self.limits);
            let outcome = (|| -> Result<(), Trap> {
                let arguments = event
                    .args
                    .iter()
                    .map(crate::event::EventValue::value)
                    .collect::<Vec<_>>();
                for (function, params) in &handlers {
                    check_arguments(&event.name, &event.args, params)?;
                    let mut runner = Runner {
                        world,
                        hosts: &mut self.hosts,
                        effects: &mut self.effects,
                        phase,
                    };
                    self.vm.call_with(
                        &self.module,
                        *function,
                        &arguments,
                        &mut runner,
                        &mut budget,
                    )?;
                }
                Ok(())
            })();
            match self.settle(world, savepoint, outcome) {
                Ok(()) => {
                    world
                        .resource_mut::<ScriptEvents>()
                        .expect("an application keeps its script events")
                        .pop_front_in(phase);
                }
                Err(trap) => {
                    fault = Some(trap);
                    break;
                }
            }
        }
        match fault {
            Some(trap) => Err(trap),
            None => Ok(()),
        }
    }

    fn publish(&self, world: &mut World) {
        world.insert_resource(self.snapshot());
    }

    fn phase(&mut self, world: &mut World, phase: Phase) -> Result<(), Trap> {
        let mut fault = None;
        let order = self
            .module
            .systems
            .iter()
            .enumerate()
            .filter(|(_, system)| system.phase == phase)
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let mut at = 0;
        while at < order.len() {
            let system = order[at];
            if !self.plan.parallel(system) {
                if let Err(trap) = self.run_serial_system(world, system, phase) {
                    fault.get_or_insert(trap);
                }
                at += 1;
                continue;
            }
            let mut batch = vec![system];
            let mut next = at + 1;
            while next < order.len() {
                let candidate = order[next];
                if !self.plan.parallel(candidate) {
                    break;
                }
                let conflict = batch.iter().any(|&held| {
                    parallel::conflicts(
                        &self.module.systems[held].components,
                        &self.module.systems[candidate].components,
                    )
                });
                if conflict {
                    break;
                }
                batch.push(candidate);
                next += 1;
            }
            if let Some(trap) = self.run_parallel_batch(world, &batch, phase) {
                fault.get_or_insert(trap);
            }
            at = next;
        }
        self.publish(world);
        match fault {
            Some(trap) => Err(trap),
            None => Ok(()),
        }
    }

    fn run_serial_system(
        &mut self,
        world: &mut World,
        index: usize,
        phase: Phase,
    ) -> Result<(), Trap> {
        let function = self.module.systems[index].function;
        let width = self.module.systems[index].components.len();
        self.matches
            .collect(world, &self.module.systems[index].components);
        let savepoint = self.vm.savepoint();
        let outcome = {
            let mut budget = Budget::new(self.limits);
            let mut runner = Runner {
                world,
                hosts: &mut self.hosts,
                effects: &mut self.effects,
                phase,
            };
            if width == 0 {
                self.vm
                    .run_with(&self.module, function, None, &[], &mut runner, &mut budget)
                    .map(|_| ())
            } else {
                let mut outcome = Ok(());
                for at in 0..self.matches.len() {
                    let entity = self.matches.entity(at);
                    let rows = self.matches.rows(at);
                    match self.vm.run_with(
                        &self.module,
                        function,
                        Some(entity),
                        rows,
                        &mut runner,
                        &mut budget,
                    ) {
                        Ok(RunOutcome::Stopped) => break,
                        Ok(RunOutcome::Completed) => {}
                        Err(trap) => {
                            outcome = Err(trap);
                            break;
                        }
                    }
                }
                outcome
            }
        };
        self.settle(world, savepoint, outcome)
    }

    fn run_parallel_batch(
        &mut self,
        world: &mut World,
        batch: &[usize],
        phase: Phase,
    ) -> Option<Trap> {
        let threads = std::thread::available_parallelism()
            .map_or(1, |held| held.get())
            .max(1);
        let mut jobs = Vec::with_capacity(batch.len());
        for &index in batch {
            let system = &self.module.systems[index];
            let mut matches = Matches::new();
            matches.collect(world, &system.components);
            let mut inputs = Vec::with_capacity(matches.len());
            for at in 0..matches.len() {
                inputs.push(parallel::snapshot(
                    world,
                    &self.module,
                    &system.components,
                    matches.entity(at),
                    matches.rows(at),
                ));
            }
            jobs.push(inputs);
        }
        let mut tasks = Vec::new();
        let mut owners = Vec::new();
        for (job, mut inputs) in jobs.into_iter().enumerate() {
            if inputs.is_empty() {
                continue;
            }
            let shards = threads.min(inputs.len());
            let chunk = inputs.len().div_ceil(shards);
            let function = self.module.systems[batch[job]].function;
            while !inputs.is_empty() {
                let take = inputs.len().min(chunk);
                tasks.push(parallel::Task {
                    function,
                    inputs: inputs.drain(..take).collect(),
                });
                owners.push(job);
            }
        }
        let results = parallel::run_tasks(&self.module, &tasks, self.limits);
        let mut per_job = (0..batch.len())
            .map(|_| Vec::new())
            .collect::<Vec<Vec<parallel::EntityRun>>>();
        for (runs, job) in results.into_iter().zip(owners) {
            per_job[job].extend(runs);
        }
        let mut fault = None;
        for (job, &index) in batch.iter().enumerate() {
            let runs = std::mem::take(&mut per_job[job]);
            let mut used = 0usize;
            let mut budget_failed = false;
            let mut trap = None;
            for run in &runs {
                used = used.saturating_add(run.used);
                budget_failed |= run.budget;
                if trap.is_none() {
                    trap = run.trap.clone();
                }
            }
            if budget_failed || used > self.limits.instructions {
                if let Err(error) = self.run_serial_system(world, index, phase) {
                    fault.get_or_insert(error);
                }
                continue;
            }
            if let Some(error) = trap {
                fault.get_or_insert(error);
                continue;
            }
            for run in runs {
                for (row, component, field, value) in run.writes {
                    world.dynamic_mut().write(row, component, field, value);
                }
            }
        }
        fault
    }

    fn settle(
        &mut self,
        world: &mut World,
        savepoint: Savepoint,
        outcome: Result<(), Trap>,
    ) -> Result<(), Trap> {
        match outcome {
            Ok(()) => match self.effects.commit(world) {
                Ok(()) => {
                    self.vm.commit(savepoint);
                    Ok(())
                }
                Err(trap) => {
                    self.effects.rollback(world);
                    self.vm.rewind(savepoint);
                    Err(trap)
                }
            },
            Err(trap) => {
                self.effects.rollback(world);
                self.vm.rewind(savepoint);
                Err(trap)
            }
        }
    }
}

fn ensure_events(world: &mut World) {
    if !world.contains_resource::<ScriptEvents>() {
        world.insert_resource(ScriptEvents::default());
    }
}

fn check_arguments(
    name: &str,
    args: &[crate::event::EventValue],
    params: &[Kind],
) -> Result<(), Trap> {
    if args.len() != params.len() {
        return Err(Trap::new(format!(
            "the event {name} passes {} where its handler takes {}",
            args.len(),
            params.len(),
        )));
    }
    for (at, (arg, kind)) in args.iter().zip(params).enumerate() {
        if arg.kind() != *kind {
            return Err(Trap::new(format!(
                "the event {name} passes {} as argument {at} where {} belongs",
                arg.kind().name(),
                kind.name(),
            )));
        }
    }
    Ok(())
}

fn holds_global(module: &Module, ty: &ValueType, value: &Value) -> bool {
    match (ty, value) {
        (ValueType::Value(kind), value) => holds_kind(*kind, value),
        (ValueType::List(element), Value::List(items)) => items
            .borrow()
            .iter()
            .all(|item| holds_global(module, element, item)),
        (ValueType::Optional(_), Value::Optional(None)) => true,
        (ValueType::Optional(inner), Value::Optional(Some(value))) => {
            holds_global(module, inner, value)
        }
        (ValueType::Struct(definition), Value::Struct { name, fields }) => module
            .structs
            .get(*definition as usize)
            .is_some_and(|held| {
                held.name == name.as_ref()
                    && held.fields.len() == fields.borrow().len()
                    && held
                        .fields
                        .iter()
                        .zip(fields.borrow().iter())
                        .all(|(field, value)| holds_global(module, &field.ty, value))
            }),
        (ValueType::Enum(definition), Value::Enum { domain, variant }) => {
            module.enums.get(*definition as usize).is_some_and(|held| {
                held.name == domain.as_ref()
                    && held.variants.iter().any(|name| name == variant.as_ref())
            })
        }
        _ => false,
    }
}

fn holds_kind(kind: Kind, value: &Value) -> bool {
    matches!(
        (kind, value),
        (Kind::Bool, Value::Bool(_))
            | (Kind::Int, Value::Int(_))
            | (Kind::Float, Value::Float(_))
            | (Kind::Text, Value::Text(_))
            | (Kind::Vector, Value::Vector(_))
            | (Kind::Entity, Value::Entity(_))
    )
}

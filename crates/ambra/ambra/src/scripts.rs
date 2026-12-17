use crate::compile::ScriptError;
use crate::effects::Effects;
use crate::host::Hosts;
use crate::query::Matches;
use crate::runner::Runner;
use crate::state::{ScriptState, ScriptValue};
use ambra_bytecode::{GlobalType, Kind, Module, Phase};
use ambra_vm::{RunOutcome, Savepoint, Trap, Value, Vm};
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
}

impl Scripts {
    pub fn load(root: &Path, hosts: Hosts) -> Result<Self, ScriptError> {
        let module = crate::compile_folder(root, &hosts)?;
        Ok(Self::new(module, hosts))
    }

    pub fn new(module: Module, hosts: Hosts) -> Self {
        let vm = Vm::new(&module);
        let layout = module
            .components
            .iter()
            .map(|component| {
                let fields = component
                    .fields
                    .iter()
                    .map(|field| field.kind)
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
        }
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
                        ScriptValue::from(&self.vm.globals()[index]),
                    )
                })
                .collect(),
        )
    }

    pub fn boot(&mut self, world: &mut World) -> Result<(), Trap> {
        let previous = world.reset_dynamic(&self.layout);
        let Some(function) = self.module.boot else {
            self.publish(world);
            return Ok(());
        };
        let savepoint = self.vm.savepoint();
        let outcome = {
            let mut runner = Runner {
                world,
                hosts: &mut self.hosts,
                effects: &mut self.effects,
            };
            self.vm.boot(&self.module, function, &mut runner)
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
                        self.module.components[index]
                            .fields
                            .iter()
                            .position(|held| held.name == field.name && held.kind == field.kind)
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
                    let value = Value::constant(default);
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
            if holds_global(global.ty, held) {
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
        self.phase(world, Phase::Update)
    }

    pub fn fixed(&mut self, world: &mut World) -> Result<(), Trap> {
        self.phase(world, Phase::Fixed)
    }

    fn publish(&self, world: &mut World) {
        world.insert_resource(self.snapshot());
    }

    fn phase(&mut self, world: &mut World, phase: Phase) -> Result<(), Trap> {
        let mut fault = None;
        for index in 0..self.module.systems.len() {
            if self.module.systems[index].phase != phase {
                continue;
            }
            let function = self.module.systems[index].function;
            let width = self.module.systems[index].components.len();
            self.matches
                .collect(world, &self.module.systems[index].components);
            let savepoint = self.vm.savepoint();
            let outcome = {
                let mut runner = Runner {
                    world,
                    hosts: &mut self.hosts,
                    effects: &mut self.effects,
                };
                if width == 0 {
                    self.vm
                        .run(&self.module, function, None, &[], &mut runner)
                        .map(|_| ())
                } else {
                    let mut outcome = Ok(());
                    for at in 0..self.matches.len() {
                        let entity = self.matches.entity(at);
                        let rows = self.matches.rows(at);
                        match self
                            .vm
                            .run(&self.module, function, Some(entity), rows, &mut runner)
                        {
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
            if let Err(trap) = self.settle(world, savepoint, outcome) {
                fault.get_or_insert(trap);
            }
        }
        self.publish(world);
        match fault {
            Some(trap) => Err(trap),
            None => Ok(()),
        }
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

fn holds_global(ty: GlobalType, value: &Value) -> bool {
    match (ty, value) {
        (GlobalType::Value(kind), value) => holds_kind(kind, value),
        (GlobalType::List(kind), Value::List(items)) => {
            items.borrow().iter().all(|item| holds_kind(kind, item))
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

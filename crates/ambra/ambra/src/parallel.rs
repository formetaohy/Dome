use ambra_bytecode::{Access, ComponentParam, Module, Op};
use ambra_vm::{Budget, Context, Limits, Trap, Value, Vm};
use dome_ecs::{Entity, Value as ColumnValue, World};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) struct ParallelPlan {
    systems: Vec<bool>,
}

impl ParallelPlan {
    pub(crate) fn new(module: &Module) -> Self {
        let mut tainted = module
            .functions
            .iter()
            .map(|function| {
                function.code.iter().any(|instruction| {
                    matches!(
                        instruction.op,
                        Op::LoadGlobal
                            | Op::StoreGlobal
                            | Op::CallHost
                            | Op::EmitEvent
                            | Op::Stop
                            | Op::Has
                            | Op::Spawn
                            | Op::Despawn
                            | Op::AddComponent
                            | Op::RemoveComponent
                    )
                })
            })
            .collect::<Vec<_>>();
        loop {
            let mut changed = false;
            for (at, function) in module.functions.iter().enumerate() {
                if tainted[at] {
                    continue;
                }
                if function.code.iter().any(|instruction| {
                    instruction.op == Op::Call
                        && !tainted
                            .get(instruction.imm as usize)
                            .copied()
                            .unwrap_or(true)
                }) {
                    tainted[at] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let systems = module
            .systems
            .iter()
            .map(|system| {
                if system.components.is_empty() {
                    return false;
                }
                let declared = system
                    .components
                    .iter()
                    .map(|param| param.component)
                    .collect::<HashSet<_>>();
                let mut seen = vec![false; module.functions.len()];
                let mut pending = vec![system.function];
                while let Some(function) = pending.pop() {
                    let at = function as usize;
                    if seen[at] {
                        continue;
                    }
                    seen[at] = true;
                    if tainted[at] {
                        return false;
                    }
                    for instruction in &module.functions[at].code {
                        if matches!(instruction.op, Op::ReadField | Op::WriteField)
                            && !declared.contains(&instruction.component())
                        {
                            return false;
                        }
                        if instruction.op == Op::Call {
                            if instruction.imm as usize >= module.functions.len() {
                                return false;
                            }
                            pending.push(instruction.imm);
                        }
                    }
                }
                true
            })
            .collect();
        Self { systems }
    }

    pub(crate) fn parallel(&self, system: usize) -> bool {
        self.systems[system]
    }
}

pub(crate) fn conflicts(left: &[ComponentParam], right: &[ComponentParam]) -> bool {
    left.iter().any(|first| {
        right.iter().any(|second| {
            first.component == second.component
                && (first.access == Access::Write || second.access == Access::Write)
        })
    })
}

pub(crate) struct EntityInput {
    pub(crate) entity: Entity,
    pub(crate) rows: Vec<u32>,
    pub(crate) columns: BTreeMap<(u16, u32), Vec<ColumnValue>>,
}

pub(crate) fn snapshot(
    world: &World,
    module: &Module,
    components: &[ComponentParam],
    entity: Entity,
    rows: &[u32],
) -> EntityInput {
    let mut columns = BTreeMap::new();
    for (param, row) in components.iter().zip(rows) {
        let width = module.components[param.component as usize].fields.len();
        let values = (0..width)
            .map(|field| {
                world
                    .dynamic()
                    .read(*row, param.component, field as u16)
                    .clone()
            })
            .collect();
        columns.insert((param.component, *row), values);
    }
    EntityInput {
        entity,
        rows: rows.to_vec(),
        columns,
    }
}

pub(crate) struct EntityRun {
    pub(crate) writes: Vec<(u32, u16, u16, ColumnValue)>,
    pub(crate) used: usize,
    pub(crate) trap: Option<Trap>,
    pub(crate) budget: bool,
}

struct PureContext {
    columns: BTreeMap<(u16, u32), Vec<ColumnValue>>,
    dirty: BTreeSet<(u16, u32, u16)>,
}

impl PureContext {
    fn new(columns: BTreeMap<(u16, u32), Vec<ColumnValue>>) -> Self {
        Self {
            columns,
            dirty: BTreeSet::new(),
        }
    }

    fn take_writes(&mut self) -> Vec<(u32, u16, u16, ColumnValue)> {
        let mut writes = Vec::with_capacity(self.dirty.len());
        for (component, row, field) in std::mem::take(&mut self.dirty) {
            let value = self
                .columns
                .get(&(component, row))
                .expect("a pure system writes a column it reads")
                .get(field as usize)
                .expect("a pure system writes a field its component holds")
                .clone();
            writes.push((row, component, field, value));
        }
        writes
    }
}

impl Context for PureContext {
    fn read(&mut self, row: u32, component: u16, field: u16) -> Value {
        let held = self
            .columns
            .get(&(component, row))
            .unwrap_or_else(|| {
                panic!("the pure system reads no row {row} of component {component}")
            })
            .get(field as usize)
            .unwrap_or_else(|| {
                panic!("the pure system reads no field {field} of component {component}")
            });
        Value::from(held)
    }

    fn write(&mut self, row: u32, component: u16, field: u16, value: Value) {
        let held = self.columns.get_mut(&(component, row)).unwrap_or_else(|| {
            panic!("the pure system writes no row {row} of component {component}")
        });
        held[field as usize] = ColumnValue::from(&value);
        self.dirty.insert((component, row, field));
    }

    fn has(&mut self, _entity: Entity, _component: u16) -> bool {
        panic!("a pure system asks no component membership")
    }

    fn spawn(&mut self) -> Entity {
        panic!("a pure system spawns no entity")
    }

    fn add(&mut self, _entity: Entity, _component: u16, _fields: &[Value]) {
        panic!("a pure system adds no component")
    }

    fn remove(&mut self, _entity: Entity, _component: u16) {
        panic!("a pure system removes no component")
    }

    fn despawn(&mut self, _entity: Entity) {
        panic!("a pure system despawns no entity")
    }

    fn host(&mut self, _function: u16, _arguments: &[Value]) -> Result<Value, Trap> {
        Err(Trap::new("a pure system calls no host"))
    }

    fn emit(&mut self, _name: &str, _arguments: &[Value]) -> Result<(), Trap> {
        Err(Trap::new("a pure system emits no event"))
    }
}

pub(crate) fn run_task(
    module: &Module,
    function: u32,
    inputs: &[EntityInput],
    limits: Limits,
) -> Vec<EntityRun> {
    let mut vm = Vm::new(module);
    let mut runs = Vec::with_capacity(inputs.len());
    for input in inputs {
        let mut context = PureContext::new(input.columns.clone());
        let mut budget = Budget::new(limits);
        let savepoint = vm.savepoint();
        let outcome = vm.run_with(
            module,
            function,
            Some(input.entity),
            &input.rows,
            &mut context,
            &mut budget,
        );
        let used = budget.used();
        let exhausted = budget.exhausted();
        match outcome {
            Ok(_) => {
                vm.commit(savepoint);
                runs.push(EntityRun {
                    writes: context.take_writes(),
                    used,
                    trap: None,
                    budget: exhausted,
                });
            }
            Err(trap) => {
                runs.push(EntityRun {
                    writes: Vec::new(),
                    used,
                    trap: Some(trap),
                    budget: exhausted,
                });
                break;
            }
        }
    }
    runs
}

pub(crate) struct Task {
    pub(crate) function: u32,
    pub(crate) inputs: Vec<EntityInput>,
}

pub(crate) fn run_tasks(module: &Module, tasks: &[Task], limits: Limits) -> Vec<Vec<EntityRun>> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |held| held.get())
        .min(tasks.len())
        .max(1);
    if threads == 1 || tasks.len() == 1 {
        return tasks
            .iter()
            .map(|task| run_task(module, task.function, &task.inputs, limits))
            .collect();
    }
    let results = Mutex::new((0..tasks.len()).map(|_| None).collect::<Vec<_>>());
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some(task) = tasks.get(at) else {
                        break;
                    };
                    let held = run_task(module, task.function, &task.inputs, limits);
                    results
                        .lock()
                        .expect("the parallel shard table is not poisoned")
                        .get_mut(at)
                        .expect("a shard index lies inside the task list")
                        .replace(held);
                }
            });
        }
    });
    results
        .into_inner()
        .expect("the parallel shard table is not poisoned")
        .into_iter()
        .map(|held| held.expect("every parallel shard reports its result"))
        .collect()
}

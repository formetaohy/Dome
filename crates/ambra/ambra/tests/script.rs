use ambra::{
    EventValue, Hosts, Kind, ScriptEvents, ScriptState, ScriptValue, Scripts, Type, Value, compile,
    compile_folder,
};
use ambra_bytecode::Op;
use dome_ecs::{Entity, StateHasher, World};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

fn hosts() -> (Hosts, Rc<RefCell<Vec<String>>>) {
    let messages = Rc::new(RefCell::new(Vec::new()));
    let held = Rc::clone(&messages);
    let mut hosts = Hosts::new();
    hosts.function("log", &[Type::TEXT], Type::VOID, move |arguments, _call| {
        held.borrow_mut().push(String::from(arguments[0].text()));
        Ok(Value::Unit)
    });
    hosts.function("delta", &[], Type::FLOAT, |_, _call| Ok(Value::Float(1.0)));
    hosts.function("damage", &[], Type::FLOAT, |_, _call| Ok(Value::Float(1.0)));
    hosts.event(
        "collision",
        &[Kind::Entity, Kind::Entity, Kind::Text, Kind::Bool],
    );
    hosts.event("pulse", &[Kind::Int]);
    (hosts, messages)
}

fn component(scripts: &Scripts, name: &str) -> u16 {
    scripts
        .module()
        .components
        .iter()
        .position(|component| component.name == name)
        .unwrap_or_else(|| panic!("the script holds no {name} component")) as u16
}

fn field(scripts: &Scripts, component_name: &str, name: &str) -> u16 {
    scripts.module().components[component(scripts, component_name) as usize]
        .fields
        .iter()
        .position(|field| field.name == name)
        .unwrap_or_else(|| panic!("the {component_name} component holds no {name} field"))
        as u16
}

fn value(
    world: &World,
    scripts: &Scripts,
    entity: Entity,
    component_name: &str,
    name: &str,
) -> Value {
    let held = world
        .dynamic()
        .read_entity(
            entity,
            component(scripts, component_name),
            field(scripts, component_name, name),
        )
        .unwrap_or_else(|| panic!("the entity {} holds no {component_name}", entity.index()));
    Value::from(held)
}

fn fault_at(scripts: &Scripts, function: &str, op: Op) -> usize {
    scripts
        .module()
        .functions
        .iter()
        .find(|held| held.name == function)
        .and_then(|held| {
            held.code
                .iter()
                .position(|instruction| instruction.op == op)
        })
        .unwrap_or_else(|| panic!("the {function} function holds no {op:?} instruction"))
}

const WALK: &str = r#"
component Motion {
    speed: float,
    distance: float = 0.0,
}

component Health {
    value: float = 10.0,
}

global ticks: int = 0;

fn spend(health: write Health, amount: float) {
    health.value -= amount;
}

fn tense() -> string {
    if ticks > 0 {
        return "!";
    }
    return "?";
}

boot {
    let first = spawn();
    add(first, Motion { speed: 2.0 });
    add(first, Health {});
}

system move(motion: write Motion) {
    motion.distance += motion.speed * delta();
    if motion.distance > 5.0 {
        motion.speed = 0.0;
    }
}

system hurt(motion: read Motion, health: write Health) {
    if motion.distance > 1.0 {
        spend(health, damage());
    }
}

system count() {
    ticks += 1;
}

system report() {
    let names = ["alpha", "beta"];
    let total = 0.0;
    let size = length(names);
    for name in names {
        total += float(length(name));
    }
    log(text(total) + " " + text(size) + " " + names[0] + tense());
}

schedule update {
    move,
    hurt,
    report,
}

schedule fixed {
    count,
}
"#;

#[test]
fn a_script_walks_the_components_its_systems_hold() {
    let (hosts, messages) = hosts();
    let module = compile("walk.ama", WALK, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Motion"))
        .next()
        .expect("the boot spawns the entity its systems walk");
    assert_eq!(
        value(&world, &scripts, entity, "Motion", "distance"),
        Value::Float(0.0)
    );
    assert_eq!(
        value(&world, &scripts, entity, "Health", "value"),
        Value::Float(10.0)
    );
    for _ in 0..2 {
        scripts.fixed(&mut world).expect("the script fixes");
    }
    for _ in 0..4 {
        scripts.update(&mut world).expect("the script updates");
    }
    assert_eq!(
        value(&world, &scripts, entity, "Motion", "speed"),
        Value::Float(0.0)
    );
    assert_eq!(
        value(&world, &scripts, entity, "Motion", "distance"),
        Value::Float(6.0)
    );
    assert_eq!(
        value(&world, &scripts, entity, "Health", "value"),
        Value::Float(6.0)
    );
    assert_eq!(scripts.globals()[0], Value::Int(2));
    assert_eq!(
        messages.borrow().as_slice(),
        ["9 2 alpha!"; 4],
        "the zero component system reports once per frame",
    );
}

const CALL: &str = r#"
boot {
    let first = spawn();
    add(first, Mark {});
    add(first, Tally {});
    let second = spawn();
    add(second, Mark {});
    add(second, Tally {});
    let third = spawn();
    add(third, Mark {});
    add(third, Tally {});
}

component Mark {
    seen: int = 0,
}

component Tally {
    hits: int = 0,
}

global walks: int = 0;

system walk(mark: write Mark) {
    walks += 1;
    if walks > 1 {
        break;
    }
    mark.seen = 1;
}

system skip(mark: read Mark, tally: write Tally) {
    if mark.seen == 0 {
        continue;
    }
    tally.hits += 1;
}

schedule update {
    walk,
    skip,
}
"#;

#[test]
fn a_system_breaks_and_continues_the_entities_it_walks() {
    let (hosts, _) = hosts();
    let module = compile("call.ama", CALL, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    scripts.update(&mut world).expect("the script updates");
    let mark = component(&scripts, "Mark");
    let tally = component(&scripts, "Tally");
    let seen = world
        .dynamic()
        .entities(mark)
        .map(|entity| value(&world, &scripts, entity, "Mark", "seen"))
        .collect::<Vec<_>>();
    assert_eq!(seen, [Value::Int(1), Value::Int(0), Value::Int(0)]);
    let hits = world
        .dynamic()
        .entities(tally)
        .map(|entity| value(&world, &scripts, entity, "Tally", "hits"))
        .collect::<Vec<_>>();
    assert_eq!(hits, [Value::Int(1), Value::Int(0), Value::Int(0)]);
    assert_eq!(scripts.globals()[0], Value::Int(2));
}

const COMMANDS: &str = r#"
component Timer {
    life: float = 1.0,
}

component Mark {
    on: bool = true,
}

boot {
    let marked = spawn();
    add(marked, Mark {});
}

system age(timer: write Timer) {
    timer.life -= delta();
    if timer.life <= 0.0 {
        despawn(self);
    }
}

system breed() {
    let born = spawn();
    add(born, Timer { life: 2.0 });
}

system clear(mark: read Mark) {
    remove(self, Mark);
}

schedule update {
    age,
    breed,
    clear,
}
"#;

#[test]
fn a_script_spawns_despawns_and_marks_the_entities_it_commands() {
    let (hosts, _) = hosts();
    let module = compile("commands.ama", COMMANDS, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    assert_eq!(world.dynamic().column(component(&scripts, "Mark")).len(), 1);
    assert_eq!(
        world.dynamic().column(component(&scripts, "Timer")).len(),
        0
    );
    scripts.update(&mut world).expect("the script updates");
    assert_eq!(world.dynamic().column(component(&scripts, "Mark")).len(), 0);
    assert_eq!(
        world.dynamic().column(component(&scripts, "Timer")).len(),
        1
    );
    let first = world
        .dynamic()
        .entities(component(&scripts, "Timer"))
        .next()
        .expect("the breeding system spawns its timer");
    assert_eq!(
        value(&world, &scripts, first, "Timer", "life"),
        Value::Float(2.0)
    );
    scripts.update(&mut world).expect("the script updates");
    scripts.update(&mut world).expect("the script updates");
    assert!(
        !world.is_alive(first),
        "the aging system despawns its timer",
    );
    assert_eq!(
        world.dynamic().column(component(&scripts, "Timer")).len(),
        2
    );
    assert_eq!(world.len(), 3);
}

const WRONG: &str = r#"
component Speed {
    value: float,
}

system move(speed: write Speed) {
    speed.value = 1;
}

schedule update {
    move,
}
"#;

#[test]
fn the_checker_places_the_type_a_script_holds_wrong() {
    let (hosts, _) = hosts();
    let error = compile("wrong.ama", WRONG, &hosts).expect_err("an int holds no float place");
    assert_eq!(error.source(), "wrong.ama");
    assert_eq!(error.line(), 7);
    assert_eq!(error.message(), "int stands where float belongs");
}

const LONELY: &str = r#"
fn gate() -> bool {
    return true & false;
}
"#;

#[test]
fn the_lexer_refuses_a_sign_that_stands_alone() {
    let (hosts, _) = hosts();
    let error = compile("lonely.ama", LONELY, &hosts).expect_err("a lone sign holds no operator");
    assert_eq!(
        error.message(),
        "the source holds the & sign alone, which pairs with itself",
    );
}

fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("dome_ambra_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the ambra scripts folder makes");
    for (file, text) in files {
        std::fs::write(root.join(file), text).expect("the ambra script writes");
    }
    root
}

const ANSWER: &str = r#"
fn margin() -> int {
    let factor = 3;
    let boost = 10;
    return boost - factor;
}
"#;

const TOTAL: &str = r#"
fn shifted() -> int {
    let step = 1;
    let spare = 2;
    return step + spare;
}

boot {
    log(text(margin() + shifted()));
}
"#;

#[test]
fn a_script_holds_one_numbering_across_the_files_it_splits() {
    let (hosts, messages) = hosts();
    let root = folder("split", &[("answer.ama", ANSWER), ("total.ama", TOTAL)]);
    let module = compile_folder(&root, &hosts).expect("the split script checks");
    let _ = std::fs::remove_dir_all(&root);
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    assert_eq!(messages.borrow().as_slice(), ["10"]);
}

const DIVIDE: &str = r#"
component Mark {
    on: bool = true,
}

fn divide(value: int) -> int {
    return 10 / value;
}

boot {
    let first = spawn();
    add(first, Mark {});
    log(text(divide(0)));
}
"#;

#[test]
fn a_boot_fault_returns_the_trap_its_function_holds() {
    let (hosts, messages) = hosts();
    let module = compile("divide.ama", DIVIDE, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    let at = fault_at(&scripts, "divide", Op::DivideInt);
    let trap = scripts.boot(&mut world).expect_err("the divide faults");
    assert_eq!(trap.function(), Some("divide"));
    assert_eq!(trap.instruction(), Some(at));
    assert_eq!(trap.message(), "the int divides by zero");
    assert_eq!(
        trap.to_string(),
        format!("the ambra function divide fails at instruction {at}: the int divides by zero"),
    );
    assert!(messages.borrow().is_empty());
    assert_eq!(world.dynamic().column(component(&scripts, "Mark")).len(), 0);
    assert_eq!(
        scripts
            .boot(&mut world)
            .expect_err("the machine runs again after a fault"),
        trap,
    );
}

const FAULT: &str = r#"
component Mark {
    on: bool = true,
}

global attempts: int = 0;

system mark() {
    let first = spawn();
    add(first, Mark {});
    let second = spawn();
    add(second, Mark {});
}

system explode(mark: write Mark) {
    attempts += 1;
    if attempts > 1 {
        let items = [1, 2];
        log(text(items[5]));
    }
    mark.on = false;
    let third = spawn();
    add(third, Mark {});
}

schedule update {
    mark,
    explode,
}
"#;

#[test]
fn a_system_fault_discards_the_commands_its_run_recorded() {
    let (hosts, messages) = hosts();
    let module = compile("fault.ama", FAULT, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    let at = fault_at(&scripts, "explode", Op::ListGet);
    let trap = scripts
        .update(&mut world)
        .expect_err("the list read faults");
    assert_eq!(trap.function(), Some("explode"));
    assert_eq!(trap.instruction(), Some(at));
    assert_eq!(trap.message(), "the list holds no item 5");
    assert_eq!(
        trap.to_string(),
        format!("the ambra function explode fails at instruction {at}: the list holds no item 5"),
    );
    let mark = component(&scripts, "Mark");
    assert_eq!(
        world.dynamic().column(mark).len(),
        2,
        "the fault discards the commands of its run",
    );
    assert_eq!(
        world.len(),
        2,
        "the fault reclaims the entities its run spawned",
    );
    for held in world.dynamic().entities(mark) {
        assert_eq!(
            value(&world, &scripts, held, "Mark", "on"),
            Value::Bool(true),
            "the fault takes back the field its run wrote",
        );
    }
    assert_eq!(
        scripts.globals()[0],
        Value::Int(0),
        "the fault takes back the globals the entities it already ran wrote",
    );
    assert!(messages.borrow().is_empty());
    assert_eq!(
        scripts
            .update(&mut world)
            .expect_err("the machine runs the next frame after a fault"),
        trap,
    );
}

const RETRACT: &str = r#"
global items: list<int> = [7];
global ticks: int = 0;

system gather() {
    ticks += 1;
    let alias = items;
    push(alias, ticks);
    items[0] = ticks;
    let zero = 0;
    log(text(ticks / zero));
}

schedule update {
    gather,
}
"#;

#[test]
fn a_system_fault_returns_the_items_its_global_list_held() {
    let (hosts, messages) = hosts();
    let module = compile("retract.ama", RETRACT, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    let held = scripts.globals()[0].list();
    for _ in 0..2 {
        let trap = scripts
            .update(&mut world)
            .expect_err("the gather divides by zero");
        assert_eq!(trap.message(), "the int divides by zero");
        assert_eq!(
            scripts.globals()[0],
            Value::from_list(vec![Value::Int(7)]),
            "a fault returns the items its run pushed and wrote",
        );
        assert!(
            Rc::ptr_eq(&held, &scripts.globals()[0].list()),
            "a fault keeps the list its globals share",
        );
    }
    assert!(messages.borrow().is_empty());
}

const RECURSE: &str = r#"
fn recurse(depth: int) -> int {
    return recurse(depth + 1);
}

boot {
    log(text(recurse(0)));
}
"#;

#[test]
fn a_deep_call_returns_the_trap_the_call_stack_names() {
    let (hosts, messages) = hosts();
    let module = compile("recurse.ama", RECURSE, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    let at = fault_at(&scripts, "recurse", Op::Call);
    let trap = scripts
        .boot(&mut world)
        .expect_err("the call stack overflows");
    assert_eq!(trap.function(), Some("recurse"));
    assert_eq!(trap.instruction(), Some(at));
    assert_eq!(trap.message(), "the ambra call stack overflows");
    assert!(messages.borrow().is_empty());
}

const ORDER: &str = r#"
component Tag {
    value: int = 0,
}

boot {
    let held = spawn();
    add(held, Tag {});
}

system second(tag: write Tag) {
    if tag.value == 1 {
        tag.value = 12;
    }
}

system first(tag: write Tag) {
    tag.value = 1;
}

schedule update {
    first,
    second,
}
"#;

#[test]
fn a_schedule_runs_the_systems_it_lists_in_the_order_it_names_them() {
    let (hosts, _) = hosts();
    let module = compile("order.ama", ORDER, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    scripts.update(&mut world).expect("the script updates");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Tag"))
        .next()
        .expect("the boot spawns the entity its systems walk");
    assert_eq!(
        value(&world, &scripts, entity, "Tag", "value"),
        Value::Int(12),
        "the schedule runs first before second however the file declares them",
    );
}

const RESUMED: &str = r#"
component Mark {
    on: bool = true,
}

global boots: int = 0;

boot {
    boots += 1;
    let held = spawn();
    add(held, Mark {});
    if boots > 1 {
        let zero = 0;
        log(text(1 / zero));
    }
}
"#;

#[test]
fn a_boot_fault_keeps_the_components_the_boot_before_it_held() {
    let (hosts, messages) = hosts();
    let module = compile("resumed.ama", RESUMED, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    assert_eq!(world.dynamic().column(component(&scripts, "Mark")).len(), 1);
    let trap = scripts.boot(&mut world).expect_err("the divide faults");
    assert_eq!(trap.message(), "the int divides by zero");
    assert!(messages.borrow().is_empty());
    assert_eq!(
        world.dynamic().column(component(&scripts, "Mark")).len(),
        1,
        "a faulted boot keeps the components the boot before it held",
    );
    assert_eq!(world.len(), 1, "a faulted boot spawns no entity");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Mark"))
        .next()
        .expect("the boot before the fault keeps its entity");
    assert_eq!(
        value(&world, &scripts, entity, "Mark", "on"),
        Value::Bool(true),
        "a faulted boot rewrites no field the boot before it wrote",
    );
    assert_eq!(scripts.globals()[0], Value::Int(1));
}

const SPAWN: &str = r#"
boot {
    let first = spawn();
    let second = spawn();
}
"#;

#[test]
fn a_reset_reclaims_the_entities_its_scripts_spawned() {
    let (hosts, _messages) = hosts();
    let module = compile("spawn.ama", SPAWN, &hosts).expect("the spawning script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts
        .boot(&mut world)
        .expect("the boot spawns its entities");
    assert_eq!(world.len(), 2, "a boot spawns the entities it names");
    ambra::reset(&mut world);
    assert_eq!(
        world.len(),
        0,
        "a reset reclaims the entities its scripts spawned",
    );
    scripts
        .boot(&mut world)
        .expect("the boot spawns its entities again");
    assert_eq!(
        world.len(),
        2,
        "a boot after a reset spawns no stale entity"
    );
}

const COUNTED: &str = r#"
global ticks: int = 0;
global history: list<int> = [];

system count() {
    ticks += 1;
    push(history, ticks);
}

schedule update {
    count,
}
"#;

fn digest(world: &World) -> u64 {
    let mut state = StateHasher::new();
    world.feed_state(&mut state);
    state.finish()
}

#[test]
fn script_globals_reach_the_world_digest_and_state() {
    let (hosts, _) = hosts();
    let module = compile("counted.ama", COUNTED, &hosts).expect("the counted script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the counted script boots");
    let state = world
        .resource::<ScriptState>()
        .expect("a booted script publishes its state");
    assert_eq!(
        state.globals(),
        [
            (String::from("ticks"), ScriptValue::Int(0)),
            (String::from("history"), ScriptValue::List(Vec::new()),),
        ]
    );
    let before = digest(&world);
    scripts
        .update(&mut world)
        .expect("the counted script updates");
    let after = digest(&world);
    assert_ne!(before, after, "script globals reach the world digest");
    let state = world
        .resource::<ScriptState>()
        .expect("an updated script publishes its state");
    assert_eq!(state.globals()[0].1, ScriptValue::Int(1));
    assert_eq!(
        state.globals()[1].1,
        ScriptValue::List(vec![ScriptValue::Int(1)])
    );
}

fn reload_scripts(name: &str, old: &str, new: &str) -> (World, Scripts, Entity) {
    let (held, _) = hosts();
    let module = compile(name, old, &held).expect("the old script checks");
    let mut scripts = Scripts::new(module, held);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the old script boots");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Counter"))
        .next()
        .expect("the old boot spawns the counter");
    let (held, _) = hosts();
    let module = compile(name, new, &held).expect("the new script checks");
    let fresh = Scripts::new(module, held);
    scripts
        .replace(fresh, &mut world)
        .expect("the new script takes over the state it keeps");
    (world, scripts, entity)
}

const RELOAD_OLD: &str = r#"
component Counter {
    value: int = 0,
}

global ticks: int = 0;

boot {
    let first = spawn();
    add(first, Counter { value: 5 });
}

system bump(counter: write Counter) {
    ticks += 1;
    counter.value += 1;
}

schedule update {
    bump,
}
"#;

const RELOAD_NEW: &str = r#"
component Counter {
    bonus: float = 2.5,
    value: int = 0,
}

global ticks: int = 0;
global extra: int = 7;

system bump(counter: write Counter) {
    ticks += 1;
    counter.value += 10;
    counter.bonus += 1.0;
}

system note() {
    extra += 1;
}

schedule update {
    bump,
    note,
}
"#;

#[test]
fn a_reload_keeps_matching_components_and_globals_by_name() {
    let (mut world, mut scripts, entity) = reload_scripts("reload.ama", RELOAD_OLD, RELOAD_NEW);
    assert!(world.is_alive(entity), "a reload keeps the spawned entity");
    assert_eq!(world.len(), 1, "a reload reruns no boot");
    assert_eq!(scripts.globals()[0], Value::Int(0));
    assert_eq!(scripts.globals()[1], Value::Int(7));
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "value"),
        Value::Int(5)
    );
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "bonus"),
        Value::Float(2.5)
    );
    scripts.update(&mut world).expect("the new script updates");
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "value"),
        Value::Int(15)
    );
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "bonus"),
        Value::Float(3.5)
    );
    assert_eq!(scripts.globals()[0], Value::Int(1));
    assert_eq!(scripts.globals()[1], Value::Int(8));
}

#[test]
fn a_reload_keeps_globals_and_components_across_editing_systems() {
    let (held, _) = hosts();
    let module = compile("reload2.ama", RELOAD_OLD, &held).expect("the old script checks");
    let mut scripts = Scripts::new(module, held);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the old script boots");
    scripts.update(&mut world).expect("the old script updates");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Counter"))
        .next()
        .expect("the old boot spawns the counter");
    let (held, _) = hosts();
    let module = compile(
        "reload2.ama",
        &RELOAD_OLD.replace("value += 1", "value += 2"),
        &held,
    )
    .expect("the edited script checks");
    scripts
        .replace(Scripts::new(module, held), &mut world)
        .expect("the edited script takes over");
    assert_eq!(scripts.globals()[0], Value::Int(1));
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "value"),
        Value::Int(6)
    );
    scripts
        .update(&mut world)
        .expect("the edited script updates");
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "value"),
        Value::Int(8)
    );
}

#[test]
fn a_reload_without_a_default_for_a_new_field_keeps_the_old_script() {
    let (held, _) = hosts();
    let module = compile("reuse.ama", RELOAD_OLD, &held).expect("the old script checks");
    let mut scripts = Scripts::new(module, held);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the old script boots");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Counter"))
        .next()
        .expect("the old boot spawns the counter");
    let broken = "component Counter {\n    value: int = 0,\n    missing: int,\n}\n\nglobal ticks: int = 0;\n\nsystem bump(counter: write Counter) {\n    ticks += 1;\n    counter.value += 1;\n}\n\nschedule update {\n    bump,\n}\n";
    let (held, _) = hosts();
    let module = compile("reuse.ama", broken, &held).expect("the new script checks");
    let fresh = Scripts::new(module, held);
    let trap = scripts
        .replace(fresh, &mut world)
        .expect_err("a new required field holds no default");
    assert!(trap.message().contains("missing"), "{}", trap.message());
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "value"),
        Value::Int(5)
    );
    scripts
        .update(&mut world)
        .expect("the old script keeps running");
    assert_eq!(
        value(&world, &scripts, entity, "Counter", "value"),
        Value::Int(6)
    );
    assert_eq!(
        world.resource::<ScriptState>().unwrap().globals()[0].1,
        ScriptValue::Int(1)
    );
}

const VECTOR_FIELDS: &str = r#"
fn sum() -> float {
    let held = vec3(1.0, 2.0, 3.0);
    return held.x + held.y * 2.0 + held.z;
}

boot {
    log(text(sum()));
}
"#;

#[test]
fn a_script_reads_the_components_of_a_vec3() {
    let (held, messages) = hosts();
    let module = compile("vector.ama", VECTOR_FIELDS, &held).expect("the vector script checks");
    let mut scripts = Scripts::new(module, held);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the vector script boots");
    assert_eq!(messages.borrow().as_slice(), ["8"]);
    let (held, _) = hosts();
    let error = compile(
        "vector-set.ama",
        "boot {\n    let held = vec3(1.0, 2.0, 3.0);\n    held.x = 2.0;\n}\n",
        &held,
    )
    .expect_err("a vec3 field holds no place");
    assert!(
        error.message().contains("holds no place"),
        "{}",
        error.message()
    );
}

const EVENT_WITH_SYSTEM: &str = r#"
component Spawned {
    value: int = 0,
}

global hits: int = 0;

event update collision(first: entity, second: entity, phase: string, sensor: bool) {
    hits += 1;
    if phase == "begin" && !sensor {
        let born = spawn();
        add(born, Spawned { value: hits });
    }
}

system tick() {
    hits += 10;
}

schedule update {
    tick,
}
"#;

#[test]
fn event_handlers_subscribe_host_events_and_run_deterministically() {
    let (hosts, _messages) = hosts();
    let module = compile("events.ama", EVENT_WITH_SYSTEM, &hosts)
        .expect("the event handler binds a host event");
    assert_eq!(module.events.len(), 1);
    assert_eq!(module.events[0].name, "collision");
    assert_eq!(
        module.events[0].params,
        [Kind::Entity, Kind::Entity, Kind::Text, Kind::Bool]
    );
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    let first = world.spawn();
    let second = world.spawn();
    let events = world
        .resource::<ScriptEvents>()
        .expect("the boot installs events");
    assert!(events.is_empty());
    world.resource_mut::<ScriptEvents>().unwrap().push(
        "collision",
        vec![
            EventValue::Entity(first),
            EventValue::Entity(second),
            EventValue::Text("begin".into()),
            EventValue::Bool(false),
        ],
    );
    world.resource_mut::<ScriptEvents>().unwrap().push(
        "collision",
        vec![
            EventValue::Entity(second),
            EventValue::Entity(first),
            EventValue::Text("end".into()),
            EventValue::Bool(true),
        ],
    );
    scripts.update(&mut world).expect("the events dispatch");
    assert!(world.resource::<ScriptEvents>().unwrap().is_empty());
    assert_eq!(scripts.globals()[0], Value::Int(12));
    let spawned = world.dynamic().column(component(&scripts, "Spawned")).len();
    assert_eq!(spawned, 1);
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Spawned"))
        .next()
        .expect("the handler spawns its entity");
    assert_eq!(
        value(&world, &scripts, entity, "Spawned", "value"),
        Value::Int(1)
    );
    scripts.update(&mut world).expect("the next update runs");
    assert_eq!(scripts.globals()[0], Value::Int(22));
}

#[test]
fn event_handler_traps_roll_back_effects_globals_and_keep_the_event_queued() {
    let script = r#"
component Mark {
    value: int = 0,
}

global attempts: int = 0;

event update collision(first: entity, second: entity, phase: string, sensor: bool) {
    attempts += 1;
    let born = spawn();
    add(born, Mark { value: 9 });
    let zero = 0;
    let bad = 1 / zero;
}

schedule update {
}
"#;
    let (hosts, _messages) = hosts();
    let module = compile("rollback.ama", script, &hosts).expect("the fault script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    let holder = world.spawn();
    world.resource_mut::<ScriptEvents>().unwrap().push(
        "collision",
        vec![
            EventValue::Entity(holder),
            EventValue::Entity(holder),
            EventValue::Text("begin".into()),
            EventValue::Bool(false),
        ],
    );
    let trap = scripts
        .update(&mut world)
        .expect_err("the handler divides by zero");
    assert_eq!(trap.message(), "the int divides by zero");
    assert_eq!(scripts.globals()[0], Value::Int(0));
    assert_eq!(world.dynamic().column(component(&scripts, "Mark")).len(), 0);
    assert_eq!(
        world.len(),
        1,
        "the trap reclaims the entity its handler spawned"
    );
    assert_eq!(
        world.resource::<ScriptEvents>().unwrap().len(),
        1,
        "the faulted event stays queued"
    );
    let trap = scripts
        .update(&mut world)
        .expect_err("the queued event faults again");
    assert_eq!(trap.message(), "the int divides by zero");
    assert_eq!(
        world.resource::<ScriptEvents>().unwrap().len(),
        1,
        "the failed event never pops"
    );
}

#[test]
fn event_queue_keeps_order_in_the_world_digest() {
    let mut first = World::new();
    let entity = first.spawn();
    let mut second = World::new();
    let twin = second.spawn();
    for (world, id) in [(&mut first, entity), (&mut second, twin)] {
        let mut queue = ScriptEvents::default();
        queue.push(
            "collision",
            vec![
                EventValue::Entity(id),
                EventValue::Entity(id),
                EventValue::Text("begin".into()),
                EventValue::Bool(false),
            ],
        );
        queue.push("audio_ended", vec![EventValue::Entity(id)]);
        world.insert_resource(queue);
    }
    let mut reversed = World::new();
    let other = reversed.spawn();
    let mut queue = ScriptEvents::default();
    queue.push("audio_ended", vec![EventValue::Entity(other)]);
    queue.push(
        "collision",
        vec![
            EventValue::Entity(other),
            EventValue::Entity(other),
            EventValue::Text("begin".into()),
            EventValue::Bool(false),
        ],
    );
    reversed.insert_resource(queue);
    assert_eq!(digest(&first), digest(&second));
    assert_ne!(digest(&first), digest(&reversed));
}

#[test]
fn event_handlers_migrate_by_name_across_a_reload() {
    let old = r#"
global hits: int = 0;

event update collision(first: entity, second: entity, phase: string, sensor: bool) {
    hits += 1;
}

system tick() {
    hits += 1;
}

schedule update {
    tick,
}
"#;
    let new = r#"
global hits: int = 0;

event update collision(first: entity, second: entity, phase: string, sensor: bool) {
    hits += 10;
}

system tick() {
    hits += 2;
}

schedule update {
    tick,
}
"#;
    let (old_hosts, _) = hosts();
    let module = compile("reload-events.ama", old, &old_hosts).expect("the old script checks");
    let mut scripts = Scripts::new(module, old_hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the old script boots");
    let entity = world.spawn();
    world.resource_mut::<ScriptEvents>().unwrap().push(
        "collision",
        vec![
            EventValue::Entity(entity),
            EventValue::Entity(entity),
            EventValue::Text("begin".into()),
            EventValue::Bool(false),
        ],
    );
    scripts.update(&mut world).expect("the old handler runs");
    assert_eq!(scripts.globals()[0], Value::Int(2));
    let (fresh_hosts, _) = hosts();
    let module = compile("reload-events.ama", new, &fresh_hosts).expect("the new script checks");
    world.resource_mut::<ScriptEvents>().unwrap().push(
        "collision",
        vec![
            EventValue::Entity(entity),
            EventValue::Entity(entity),
            EventValue::Text("end".into()),
            EventValue::Bool(true),
        ],
    );
    scripts
        .replace(Scripts::new(module, fresh_hosts), &mut world)
        .expect("the new handlers take over");
    scripts.update(&mut world).expect("the new handler runs");
    assert_eq!(scripts.globals()[0], Value::Int(14));
    assert!(world.resource::<ScriptEvents>().unwrap().is_empty());
}

#[test]
fn event_handlers_subscribe_by_phase_and_filter_the_queue() {
    let script = r#"
global fixed_hits: int = 0;
global update_hits: int = 0;

event fixed collision(first: entity, second: entity, phase: string, sensor: bool) {
    fixed_hits += 1;
}

event update collision(first: entity, second: entity, phase: string, sensor: bool) {
    update_hits += 1;
}

schedule update {
}

schedule fixed {
}
"#;
    let (hosts, _messages) = hosts();
    let module = compile("phase.ama", script, &hosts).expect("the phased handlers check");
    assert_eq!(module.events[0].phase, ambra::Phase::Fixed);
    assert_eq!(module.events[1].phase, ambra::Phase::Update);
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    let entity = world.spawn();
    let collision = || {
        vec![
            EventValue::Entity(entity),
            EventValue::Entity(entity),
            EventValue::Text("begin".into()),
            EventValue::Bool(false),
        ]
    };
    let queue = world.resource_mut::<ScriptEvents>().unwrap();
    queue.push_in(ambra::Phase::Fixed, "collision", collision());
    queue.push_in(ambra::Phase::Update, "collision", collision());
    queue.push_in(
        ambra::Phase::Update,
        "audio_ended",
        vec![EventValue::Entity(entity)],
    );
    scripts.update(&mut world).expect("the update phase runs");
    assert_eq!(scripts.globals()[0], Value::Int(0));
    assert_eq!(scripts.globals()[1], Value::Int(1));
    assert_eq!(world.resource::<ScriptEvents>().unwrap().len(), 1);
    assert_eq!(
        world
            .resource::<ScriptEvents>()
            .unwrap()
            .front()
            .unwrap()
            .name,
        "collision"
    );
    scripts.fixed(&mut world).expect("the fixed phase runs");
    assert_eq!(scripts.globals()[0], Value::Int(1));
    assert_eq!(scripts.globals()[1], Value::Int(1));
    assert!(world.resource::<ScriptEvents>().unwrap().is_empty());
    let mut fixed_only = Hosts::new();
    fixed_only.event_with_phases("collision", &[ambra::Phase::Fixed], &[]);
    let error = compile("scope.ama", "event update collision() {\n}\n", &fixed_only)
        .expect_err("an update handler rejects a fixed event");
    assert!(
        error.message().contains("dispatches in fixed, not update"),
        "{}",
        error.message()
    );
}

#[test]
fn scripts_emit_host_events_in_their_phase_and_roll_back_on_fault() {
    let script = r#"
global pulses: int = 0;
global ticks: int = 0;

event update pulse(amount: int) {
    pulses += amount;
}

system send() {
    ticks += 1;
    if ticks == 1 {
        emit(pulse(3));
    }
}

schedule update {
    send,
}
"#;
    let (hosts, _messages) = hosts();
    let module = compile("emit.ama", script, &hosts).expect("the emitting script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    scripts.update(&mut world).expect("the system emits");
    assert_eq!(scripts.globals()[0], Value::Int(0));
    assert_eq!(
        world
            .resource::<ScriptEvents>()
            .unwrap()
            .len_in(ambra::Phase::Update),
        1
    );
    scripts.update(&mut world).expect("the event dispatches");
    assert_eq!(scripts.globals()[0], Value::Int(3));
    assert_eq!(scripts.globals()[1], Value::Int(2));
    assert!(world.resource::<ScriptEvents>().unwrap().is_empty());
    let faulty = r#"
event update pulse(amount: int) {
    emit(pulse(amount));
}
boot {
    emit(pulse(7));
    let zero = 0;
    let bad = 1 / zero;
}
schedule update {
}
"#;
    let (hosts, _) = self::hosts();
    let module = compile("emit-fault.ama", faulty, &hosts).expect("the fault script checks");
    let mut failing = Scripts::new(module, hosts);
    let mut world = World::new();
    assert!(failing.boot(&mut world).is_err());
    assert!(
        world.resource::<ScriptEvents>().unwrap().is_empty(),
        "a trapped boot drops the event it emitted"
    );
    let handler = r#"
event update pulse(amount: int) {
    let zero = 0;
    let bad = 1 / zero;
}
schedule update {
}
"#;
    let (hosts, _) = self::hosts();
    let module = compile("emit-handler.ama", handler, &hosts).expect("the handler checks");
    let mut failing = Scripts::new(module, hosts);
    let mut world = World::new();
    failing.boot(&mut world).expect("the handler script boots");
    world
        .resource_mut::<ScriptEvents>()
        .unwrap()
        .push("pulse", vec![EventValue::Int(2)]);
    assert!(failing.update(&mut world).is_err());
    assert_eq!(
        world
            .resource::<ScriptEvents>()
            .unwrap()
            .len_in(ambra::Phase::Update),
        1,
        "a faulted handler keeps its event queued"
    );
    let (check_hosts, _) = self::hosts();
    let error = compile(
        "emit-error.ama",
        "boot {\n    emit(pulse());\n}\n",
        &check_hosts,
    )
    .expect_err("emit checks its event arguments");
    assert!(
        error
            .message()
            .contains("passes 0 where its handler takes 1"),
        "{}",
        error.message()
    );
    let (check_hosts, _) = self::hosts();
    let error = compile(
        "emit-unknown.ama",
        "boot {\n    emit(missing());\n}\n",
        &check_hosts,
    )
    .expect_err("emit checks its event name");
    assert!(
        error.message().contains("declares no event missing"),
        "{}",
        error.message()
    );
}

#[test]
fn script_limits_trap_and_roll_back_a_runaway_system() {
    use ambra::{Limits, Phase};
    use std::time::Duration;

    let script = r#"
global ticks: int = 0;

system spin() {
    ticks += 1;
    while ticks > 0 {
        ticks += 1;
    }
}

schedule update {
    spin,
}
"#;
    let (hosts, _) = hosts();
    let module = compile("limit.ama", script, &hosts).expect("the spinning script checks");
    let limits = Limits::instructions(40);
    let mut scripts = Scripts::with_limits(module, hosts, limits);
    assert_eq!(scripts.limits(), limits);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    let trap = scripts
        .update(&mut world)
        .expect_err("the system runs past its instruction budget");
    assert!(
        trap.message().contains("40 instruction budget"),
        "{}",
        trap.message()
    );
    assert_eq!(scripts.globals()[0], Value::Int(0));
    assert!(world.resource::<ScriptEvents>().unwrap().is_empty());
    let (timeout_hosts, _) = self::hosts();
    let module = compile("timeout.ama", script, &timeout_hosts).expect("the timeout script checks");
    let mut scripts = Scripts::with_limits(
        module,
        timeout_hosts,
        Limits::default().with_timeout(Duration::ZERO),
    );
    let mut world = World::new();
    scripts.boot(&mut world).expect("the script boots");
    let trap = scripts
        .update(&mut world)
        .expect_err("the system runs past its timeout budget");
    assert!(
        trap.message().contains("timeout budget"),
        "{}",
        trap.message()
    );
    assert_eq!(scripts.globals()[0], Value::Int(0));
    let (phase_hosts, _) = self::hosts();
    let module = compile("phase-limit.ama", script, &phase_hosts).expect("the event script checks");
    let mut scripts = Scripts::with_limits(module, phase_hosts, Limits::instructions(40));
    scripts.set_limits(Limits::instructions(400));
    assert_eq!(scripts.limits().instructions, 400);
    assert_eq!(
        world
            .resource::<ScriptEvents>()
            .unwrap()
            .len_in(Phase::Fixed),
        0
    );
}

#[test]
fn event_handlers_require_a_host_signature() {
    let (hosts, _) = hosts();
    let error = compile(
        "unknown.ama",
        "event update missing() {\n}\n\nsystem tick() {\n}\n\nschedule update {\n    tick,\n}\n",
        &hosts,
    )
    .expect_err("an unknown event fails to check");
    assert!(
        error.message().contains("no event missing"),
        "{}",
        error.message()
    );
    let error = compile(
        "wrong.ama",
        "event update collision(first: entity) {\n}\n\nsystem tick() {\n}\n\nschedule update {\n    tick,\n}\n",
        &hosts,
    )
    .expect_err("a mismatched handler fails to check");
    assert!(
        error.message().contains("the event collision passes"),
        "{}",
        error.message()
    );
}

const TYPES: &str = r#"
struct Offset {
    x: float = 1.0,
    y: float = 2.0,
}

struct Pose {
    label: string,
    offset: Offset,
    scores: list<list<int>>,
    target: int?,
}

enum Mode {
    Idle,
    Moving,
}

global pose: Pose = Pose { label: "hero", offset: Offset {}, scores: [[1, 2], [3, 4]], target: 7 };
global mode: Mode = Mode.Idle;
global bonus: int? = none;

fn score(matrix: list<list<int>>, mode: Mode) -> int {
    let total = 0;
    for row in matrix {
        total += length(row);
    }
    if mode == Mode.Moving {
        total += 10;
    }
    return total;
}

fn maybe(flag: bool) -> int? {
    if flag {
        return 5;
    }
    return none;
}

boot {
    log(text(pose.label) + " " + text(pose.offset.y) + " " + text(score(pose.scores, mode)) + " " + text(unwrap(pose.target)));
    pose.offset.x = 4.5;
    pose.scores[0][1] = 9;
    push(pose.scores[1], 5);
    let opt: int? = 3;
    if opt != none {
        bonus = unwrap(opt) + 1;
    }
    let other: Mode = Mode.Moving;
    log(text(other) + " " + text(score([[1]], other)));
    log(text(score(pose.scores, Mode.Idle)) + " " + text(pose.offset.x));
    let missing = maybe(false);
    if missing == none {
        log("missing");
    }
}
"#;

#[test]
fn scripts_declare_structs_enums_optionals_and_nested_lists() {
    let (hosts, messages) = hosts();
    let module = compile("types.ama", TYPES, &hosts).expect("the typed script checks");
    assert_eq!(module.structs[0].name, "Offset");
    assert_eq!(module.structs[1].name, "Pose");
    assert_eq!(module.enums[0].name, "Mode");
    assert_eq!(module.enums[0].variants, ["Idle", "Moving"]);
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the typed script boots");
    assert_eq!(
        messages.borrow().as_slice(),
        ["hero 2 4 7", "Mode.Moving 11", "5 4.5", "missing"]
    );
    assert_eq!(
        scripts.globals()[2],
        Value::Optional(Some(Box::new(Value::Int(4))))
    );
    let state = world
        .resource::<ScriptState>()
        .expect("the typed script publishes its state");
    assert!(matches!(
        &state.globals()[0].1,
        ScriptValue::Struct { name, .. } if name.as_ref() == "Pose"
    ));
    assert_eq!(
        state.globals()[1].1,
        ScriptValue::Enum {
            domain: "Mode".into(),
            variant: "Idle".into(),
        }
    );
}

#[test]
fn a_fault_returns_the_struct_fields_its_run_wrote() {
    let script = r#"
struct Slot {
    value: int = 0,
}

global slot: Slot = Slot { value: 1 };

system modify() {
    slot.value = 5;
    let zero = 0;
    log(text(1 / zero));
}

schedule update {
    modify,
}
"#;
    let (hosts, _) = hosts();
    let module = compile("rollback-types.ama", script, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    assert!(scripts.boot(&mut world).is_ok());
    let trap = scripts
        .update(&mut world)
        .expect_err("the system divides by zero");
    assert_eq!(trap.message(), "the int divides by zero");
    let Value::Struct { name, fields } = &scripts.globals()[0] else {
        panic!("the global holds its struct");
    };
    assert_eq!(name.as_ref(), "Slot");
    assert_eq!(fields.borrow().as_slice(), [Value::Int(1)]);
}

#[test]
fn an_unwrap_trap_reports_the_optional_that_holds_nothing() {
    let script = "boot {\n    let value: int? = none;\n    log(text(unwrap(value)));\n}\n";
    let (hosts, messages) = hosts();
    let module = compile("unwrap.ama", script, &hosts).expect("the script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    let trap = scripts.boot(&mut world).expect_err("the unwrap faults");
    assert_eq!(trap.message(), "the optional holds no value");
    assert!(messages.borrow().is_empty());
}

const STRUCTURED_COMPONENT: &str = r#"
struct Pose {
    x: float = 1.0,
    speed: float = 0.0,
}

enum Mode {
    Idle,
    Moving,
}

component Actor {
    pose: Pose = Pose { x: 2.0, speed: 1.0 },
    mode: Mode = Mode.Idle,
    target: int? = none,
    rows: list<list<int>> = [[1, 2], [3]],
}

fn append(rows: list<list<int>>) {
    push(rows, [9, 10]);
}

boot {
    let actor = spawn();
    add(actor, Actor {});
}

system tick(actor: write Actor) {
    actor.pose.x += 0.5;
    actor.pose.speed = 3.0;
    actor.mode = Mode.Moving;
    actor.target = 7;
    actor.rows[0][1] = 4;
    push(actor.rows, [5, 6]);
    append(actor.rows);
}

system report(actor: read Actor) {
    let total = 0;
    for row in actor.rows {
        total += length(row);
    }
    log(text(actor.pose.x) + " " + text(actor.mode) + " " + text(unwrap(actor.target)) + " " + text(total));
}

schedule update {
    tick,
    report,
}
"#;

fn struct_value(name: &str, fields: Vec<Value>) -> Value {
    Value::Struct {
        name: name.into(),
        fields: Rc::new(RefCell::new(fields)),
    }
}

fn list_value(items: Vec<Value>) -> Value {
    Value::List(Rc::new(RefCell::new(items)))
}

#[test]
fn component_fields_hold_structs_enums_optionals_and_nested_lists() {
    let (hosts, messages) = hosts();
    let module = compile("structured.ama", STRUCTURED_COMPONENT, &hosts)
        .expect("the structured script checks");
    let actor_component = module
        .components
        .iter()
        .find(|component| component.name == "Actor")
        .expect("the module describes Actor");
    assert_eq!(
        actor_component.fields[0].ty,
        ambra_bytecode::ValueType::Struct(0)
    );
    assert_eq!(
        actor_component.fields[1].ty,
        ambra_bytecode::ValueType::Enum(0)
    );
    assert_eq!(
        actor_component.fields[2].ty,
        ambra_bytecode::ValueType::Optional(Box::new(ambra_bytecode::ValueType::Value(Kind::Int)))
    );
    assert_eq!(
        actor_component.fields[3].ty,
        ambra_bytecode::ValueType::List(Box::new(ambra_bytecode::ValueType::List(Box::new(
            ambra_bytecode::ValueType::Value(Kind::Int)
        ))))
    );
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts
        .boot(&mut world)
        .expect("the structured script boots");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Actor"))
        .next()
        .expect("the boot spawns an actor");
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "pose"),
        struct_value("Pose", vec![Value::Float(2.0), Value::Float(1.0)])
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "mode"),
        Value::Enum {
            domain: "Mode".into(),
            variant: "Idle".into(),
        }
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "target"),
        Value::Optional(None)
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "rows"),
        list_value(vec![
            list_value(vec![Value::Int(1), Value::Int(2)]),
            list_value(vec![Value::Int(3)]),
        ])
    );
    scripts
        .update(&mut world)
        .expect("the structured script updates");
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "pose"),
        struct_value("Pose", vec![Value::Float(2.5), Value::Float(3.0)])
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "mode"),
        Value::Enum {
            domain: "Mode".into(),
            variant: "Moving".into(),
        }
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "target"),
        Value::Optional(Some(Box::new(Value::Int(7))))
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "rows"),
        list_value(vec![
            list_value(vec![Value::Int(1), Value::Int(4)]),
            list_value(vec![Value::Int(3)]),
            list_value(vec![Value::Int(5), Value::Int(6)]),
            list_value(vec![Value::Int(9), Value::Int(10)]),
        ])
    );
    assert_eq!(messages.borrow().as_slice(), ["2.5 Mode.Moving 7 7"]);
}

#[test]
fn a_fault_returns_structured_component_fields_its_run_wrote() {
    let script = r#"
struct Pose {
    x: float = 1.0,
}

component Holder {
    pose: Pose = Pose {},
    rows: list<list<int>> = [[1]],
}

boot {
    let holder = spawn();
    add(holder, Holder {});
}

system touch(holder: write Holder) {
    holder.pose.x += 2.0;
    holder.rows[0][0] += 3;
    push(holder.rows, [8]);
    let zero = 0;
    let bad = 1 / zero;
}

schedule update {
    touch,
}
"#;
    let (hosts, _) = hosts();
    let module = compile("structured-fault.ama", script, &hosts).expect("the fault script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the fault script boots");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Holder"))
        .next()
        .expect("the boot spawns a holder");
    let trap = scripts
        .update(&mut world)
        .expect_err("the structured system divides by zero");
    assert_eq!(trap.message(), "the int divides by zero");
    assert_eq!(
        value(&world, &scripts, entity, "Holder", "pose"),
        struct_value("Pose", vec![Value::Float(1.0)])
    );
    assert_eq!(
        value(&world, &scripts, entity, "Holder", "rows"),
        list_value(vec![list_value(vec![Value::Int(1)])])
    );
}

#[test]
fn a_reload_migrates_structured_component_fields_by_name_and_type() {
    let old = r#"
struct Pose {
    x: float = 1.0,
}

enum Mode {
    Idle,
    Moving,
}

component Actor {
    pose: Pose = Pose {},
    mode: Mode = Mode.Idle,
    target: int? = none,
    rows: list<list<int>> = [[1]],
}

global ticks: int = 0;

boot {
    let actor = spawn();
    add(actor, Actor { pose: Pose { x: 4.0 }, target: 9, rows: [[1, 2], [3]] });
}

system bump(actor: write Actor) {
    actor.pose.x += 1.0;
    ticks += 1;
}

schedule update {
    bump,
}
"#;
    let new = r#"
struct Pose {
    x: float = 1.0,
}

enum Mode {
    Idle,
    Moving,
}

component Actor {
    bonus: float = 2.5,
    rows: list<list<int>> = [[1]],
    target: int? = none,
    mode: Mode = Mode.Idle,
    pose: Pose = Pose {},
}

global ticks: int = 0;

system bump(actor: write Actor) {
    actor.pose.x += 1.0;
    actor.target = 11;
    ticks += 1;
}

schedule update {
    bump,
}
"#;
    let (hosts, _) = hosts();
    let module = compile("structured-reload.ama", old, &hosts).expect("the old script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the old script boots");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Actor"))
        .next()
        .expect("the boot spawns the actor");
    let (hosts, _) = self::hosts();
    let module = compile("structured-reload.ama", new, &hosts).expect("the new script checks");
    scripts
        .replace(Scripts::new(module, hosts), &mut world)
        .expect("the new script migrates the structured fields");
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "pose"),
        struct_value("Pose", vec![Value::Float(4.0)])
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "target"),
        Value::Optional(Some(Box::new(Value::Int(9))))
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "rows"),
        list_value(vec![
            list_value(vec![Value::Int(1), Value::Int(2)]),
            list_value(vec![Value::Int(3)]),
        ])
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "mode"),
        Value::Enum {
            domain: "Mode".into(),
            variant: "Idle".into(),
        }
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "bonus"),
        Value::Float(2.5)
    );
    scripts
        .update(&mut world)
        .expect("the new structured system updates");
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "pose"),
        struct_value("Pose", vec![Value::Float(5.0)])
    );
    assert_eq!(
        value(&world, &scripts, entity, "Actor", "target"),
        Value::Optional(Some(Box::new(Value::Int(11))))
    );
}

#[test]
fn a_reload_that_changes_a_structured_field_type_needs_a_default() {
    let old = r#"
component Data {
    value: int = 0,
}

boot {
    let item = spawn();
    add(item, Data { value: 5 });
}

schedule update {
}
"#;
    let changed = r#"
component Data {
    value: float,
}

schedule update {
}
"#;
    let (hosts, _) = self::hosts();
    let module = compile("structured-change.ama", old, &hosts).expect("the old script checks");
    let mut scripts = Scripts::new(module, hosts);
    let mut world = World::new();
    scripts.boot(&mut world).expect("the old script boots");
    let entity = world
        .dynamic()
        .entities(component(&scripts, "Data"))
        .next()
        .expect("the boot spawns the data entity");
    let (hosts, _) = self::hosts();
    let module = compile("structured-change.ama", changed, &hosts).expect("the new script checks");
    let trap = scripts
        .replace(Scripts::new(module, hosts), &mut world)
        .expect_err("a changed field type holds no default");
    assert!(trap.message().contains("value"), "{}", trap.message());
    assert_eq!(
        value(&world, &scripts, entity, "Data", "value"),
        Value::Int(5)
    );
    let defaulted = r#"
component Data {
    value: float = 1.5,
}

schedule update {
}
"#;
    let (hosts, _) = self::hosts();
    let module =
        compile("structured-change.ama", defaulted, &hosts).expect("the defaulted script checks");
    scripts
        .replace(Scripts::new(module, hosts), &mut world)
        .expect("the defaulted script migrates the changed field");
    assert_eq!(
        value(&world, &scripts, entity, "Data", "value"),
        Value::Float(1.5)
    );
}

#[test]
fn type_declarations_reject_misshapen_values_and_types() {
    let (hosts, _) = hosts();
    let reject = |name: &str, source: &str, wanted: &str| {
        let error = compile(name, source, &hosts).expect_err("the script holds a type fault");
        assert!(
            error.message().contains(wanted),
            "{name}: {}",
            error.message()
        );
    };
    reject(
        "unknown-field.ama",
        "struct Point {\n    x: int,\n}\n\nboot {\n    let point = Point { y: 1 };\n}\n",
        "holds no field y",
    );
    reject(
        "missing-field.ama",
        "struct Point {\n    x: int,\n    y: int,\n}\n\nboot {\n    let point = Point { x: 1 };\n}\n",
        "builds no field y",
    );
    reject(
        "none-alone.ama",
        "boot {\n    let value = none;\n}\n",
        "none names its optional type",
    );
    reject(
        "none-wrong.ama",
        "boot {\n    let value: int = none;\n}\n",
        "none stands where int belongs",
    );
    reject(
        "bad-variant.ama",
        "enum Mode {\n    Idle,\n}\n\nboot {\n    let mode: Mode = Mode.Missing;\n}\n",
        "holds no variant Missing",
    );
    reject(
        "bad-nested.ama",
        "boot {\n    let rows: list<list<int>> = [[1], [\"a\"]];\n}\n",
        "the list holds int and string",
    );
    reject(
        "bad-optional.ama",
        "boot {\n    let value: int? = \"a\";\n}\n",
        "stands where an optional int belongs",
    );
    reject(
        "bad-unwrap.ama",
        "boot {\n    let value = unwrap(5);\n}\n",
        "holds no optional value",
    );
    reject(
        "recursive.ama",
        "struct Loop {\n    next: Loop,\n}\n",
        "holds itself by value",
    );
    reject(
        "component-missing.ama",
        "component Bad {\n    values: Missing,\n}\n",
        "holds no type Missing",
    );
    reject(
        "component-default.ama",
        "component Bad {\n    values: list<int> = [\"a\"],\n}\n",
        "constant",
    );
    reject(
        "component-readonly.ama",
        "struct Inner {\n    x: float = 0.0,\n}\n\ncomponent Holder {\n    inner: Inner = Inner {},\n}\n\nsystem touch(holder: read Holder) {\n    holder.inner.x = 1.0;\n}\n\nschedule update {\n    touch,\n}\n",
        "read only",
    );
    reject(
        "component-push-readonly.ama",
        "component Holder {\n    rows: list<int> = [],\n}\n\nsystem touch(holder: read Holder) {\n    push(holder.rows, 1);\n}\n\nschedule update {\n    touch,\n}\n",
        "read only",
    );
    reject(
        "bad-enum-name.ama",
        "enum Mode {\n    idle,\n}\n",
        "PascalCase",
    );
}

#[test]
fn pure_systems_batch_by_component_conflicts_and_shard_entities_deterministically() {
    let script = r#"
component Left {
    value: int = 0,
}

component Right {
    value: int = 0,
}

component Seen {
    value: int = 0,
}

system advance(left: write Left) {
    left.value += 1;
}

system mirror(right: write Right) {
    right.value += 2;
}

system count(left: read Left, seen: write Seen) {
    if left.value > 0 {
        seen.value = left.value;
    }
}

schedule update {
    advance,
    mirror,
    count,
}
"#;
    let (hosts, _) = hosts();
    let module = compile("parallel.ama", script, &hosts).expect("the parallel script checks");
    let mut scripts = Scripts::with_limits(module, hosts, ambra::Limits::instructions(1_000_000));
    let mut world = World::new();
    scripts.boot(&mut world).expect("the parallel script boots");
    let left = component(&scripts, "Left");
    let right = component(&scripts, "Right");
    let seen = component(&scripts, "Seen");
    let mut entities = Vec::new();
    for _ in 0..64 {
        let entity = world.spawn();
        world
            .dynamic_mut()
            .insert(entity, left, &[dome_ecs::Value::Int(0)]);
        world
            .dynamic_mut()
            .insert(entity, right, &[dome_ecs::Value::Int(0)]);
        world
            .dynamic_mut()
            .insert(entity, seen, &[dome_ecs::Value::Int(0)]);
        entities.push(entity);
    }
    scripts
        .update(&mut world)
        .expect("the parallel systems run");
    for entity in &entities {
        let left_value = world.dynamic().read_entity(*entity, left, 0).unwrap();
        let right_value = world.dynamic().read_entity(*entity, right, 0).unwrap();
        let seen_value = world.dynamic().read_entity(*entity, seen, 0).unwrap();
        assert_eq!(Value::from(left_value), Value::Int(1));
        assert_eq!(Value::from(right_value), Value::Int(2));
        assert_eq!(
            Value::from(seen_value),
            Value::Int(1),
            "the conflicting read sees the batch write before it"
        );
    }
    scripts
        .update(&mut world)
        .expect("the parallel systems run again");
    for entity in &entities {
        assert_eq!(
            Value::from(world.dynamic().read_entity(*entity, left, 0).unwrap()),
            Value::Int(2)
        );
        assert_eq!(
            Value::from(world.dynamic().read_entity(*entity, seen, 0).unwrap()),
            Value::Int(2)
        );
    }
}

#[test]
fn shared_system_budgets_trap_and_roll_back_parallel_entities() {
    let script = r#"
component Counter {
    value: int = 0,
}

system bump(counter: write Counter) {
    counter.value += 1;
}

schedule update {
    bump,
}
"#;
    let (hosts, _) = hosts();
    let module = compile("parallel-budget.ama", script, &hosts).expect("the budget script checks");
    let mut scripts = Scripts::with_limits(module, hosts, ambra::Limits::instructions(30));
    let mut world = World::new();
    scripts.boot(&mut world).expect("the budget script boots");
    let counter = component(&scripts, "Counter");
    let mut entities = Vec::new();
    for _ in 0..16 {
        let entity = world.spawn();
        world
            .dynamic_mut()
            .insert(entity, counter, &[dome_ecs::Value::Int(0)]);
        entities.push(entity);
    }
    let trap = scripts
        .update(&mut world)
        .expect_err("the system runs past its shared budget");
    assert!(
        trap.message().contains("30 instruction budget"),
        "{}",
        trap.message()
    );
    for entity in &entities {
        assert_eq!(
            Value::from(world.dynamic().read_entity(*entity, counter, 0).unwrap()),
            Value::Int(0),
            "a budget trap rolls back every entity the system wrote"
        );
    }
    let (hosts, _) = self::hosts();
    let module =
        compile("parallel-timeout.ama", script, &hosts).expect("the timeout script checks");
    let mut scripts = Scripts::with_limits(
        module,
        hosts,
        ambra::Limits::default().with_timeout(std::time::Duration::ZERO),
    );
    let mut world = World::new();
    scripts.boot(&mut world).expect("the timeout script boots");
    let counter = component(&scripts, "Counter");
    let entity = world.spawn();
    world
        .dynamic_mut()
        .insert(entity, counter, &[dome_ecs::Value::Int(0)]);
    let trap = scripts
        .update(&mut world)
        .expect_err("the pure system runs past its timeout");
    assert!(
        trap.message().contains("timeout budget"),
        "{}",
        trap.message()
    );
    assert_eq!(
        Value::from(world.dynamic().read_entity(entity, counter, 0).unwrap()),
        Value::Int(0)
    );
}

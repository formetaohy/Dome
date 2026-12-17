pub use ambra::Limits;
use ambra::{
    EventValue, Hosts, Intrinsic, Keyword, Kind, Module, ScriptEvents, Scripts, Trap, Type, Value,
};
use dome_app::{App, Exit, GameEvent, GameEvents, Pick, Time, pointer_source_name};
use dome_asset::Change;
use dome_ecs::{Entity, LocalTransform, Parent, World, children};
use dome_math::{Quat, Vec3};
use dome_scene::{FieldType, RuntimeAccess, Schema, Value as SceneValue};
use dome_schema::{
    AnimationLibrary, GraphLibrary, NodeMap, ObserveField, Registry, RuntimeNodes, SceneNode,
    SchemaFragment, instantiate_prefab as spawn_prefab, instantiate_template as spawn_template,
};
use dome_toml::Toml;
use dome_window::{FrameEdges, Input, button_code, key_code};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct Faults {
    state: Rc<RefCell<State>>,
}

#[derive(Default)]
struct State {
    reported: Option<String>,
    first: Option<String>,
}

impl Faults {
    pub fn take(&self) -> Option<String> {
        self.state.borrow_mut().first.take()
    }

    fn clear_reported(&self) {
        self.state.borrow_mut().reported = None;
    }

    fn report(&self, root: &Path, outcome: Result<(), Trap>) {
        let Err(trap) = outcome else {
            return;
        };
        let message = format!("[ambra {}] {trap}", root.display());
        let mut state = self.state.borrow_mut();
        if state.first.is_none() {
            state.first = Some(message.clone());
        }
        if state.reported.as_deref() == Some(message.as_str()) {
            return;
        }
        eprintln!("{message}");
        state.reported = Some(message);
    }
}

pub fn validate(root: &Path) -> Result<(), String> {
    ambra::compile_folder(root, &hosts())
        .map(|_| ())
        .map_err(|error| format!("the ambra scripts of {} check: {error}", root.display()))
}

pub fn install(app: &mut App, root: &Path) -> Result<Faults, String> {
    install_with_limits(app, root, ambra::Limits::default())
}

pub fn install_with_limits(
    app: &mut App,
    root: &Path,
    limits: ambra::Limits,
) -> Result<Faults, String> {
    let registry = app.registry();
    let scripts = Rc::new(RefCell::new(load_with_limits(
        root,
        hosts_with(&registry),
        limits,
    )?));
    let faults = Faults::default();
    let boot = Rc::clone(&scripts);
    let boot_faults = faults.clone();
    let boot_root = root.to_path_buf();
    app.add_startup(move |world: &mut World, _| {
        let outcome = boot.borrow_mut().boot(world);
        let failed = outcome.is_err();
        boot_faults.report(&boot_root, outcome);
        if failed {
            world.insert_resource(Exit);
        }
    });
    app.add_system(|world: &mut World| {
        ingest_events(world);
    });
    app.add_fixed(|world: &mut World| {
        ingest_events(world);
    });
    let update = Rc::clone(&scripts);
    let update_faults = faults.clone();
    let update_root = root.to_path_buf();
    app.add_system(move |world: &mut World| {
        update_faults.report(&update_root, update.borrow_mut().update(world));
    });
    let fixed = Rc::clone(&scripts);
    let fixed_faults = faults.clone();
    let fixed_root = root.to_path_buf();
    app.add_fixed(move |world: &mut World| {
        fixed_faults.report(&fixed_root, fixed.borrow_mut().fixed(world));
    });
    let observed = Rc::clone(&scripts);
    app.add_observe("scripts", move |_| observe_script(&observed.borrow()));
    let reload = Rc::clone(&scripts);
    let reload_faults = faults.clone();
    let folder = root.to_path_buf();
    let reload_registry = Arc::clone(&registry);
    app.add_reload(move |world: &mut World, change: Change| {
        if !change.script {
            return;
        }
        match Scripts::load_with_limits(&folder, hosts_with(&reload_registry), limits) {
            Ok(fresh) => {
                reload_faults.clear_reported();
                let outcome = reload.borrow_mut().replace(fresh, world);
                reload_faults.report(&folder, outcome);
            }
            Err(error) => eprintln!(
                "the ambra scripts of {} keep the version they checked: {error}",
                folder.display(),
            ),
        }
    });
    Ok(faults)
}

fn load_with_limits(root: &Path, hosts: Hosts, limits: ambra::Limits) -> Result<Scripts, String> {
    Scripts::load_with_limits(root, hosts, limits)
        .map_err(|error| format!("the ambra scripts of {} check: {error}", root.display()))
}

const COLLISION_PARAMS: &[Kind] = &[Kind::Entity, Kind::Entity, Kind::Text, Kind::Bool];
const PICK_PARAMS: &[Kind] = &[
    Kind::Text,
    Kind::Text,
    Kind::Int,
    Kind::Entity,
    Kind::Vector,
    Kind::Vector,
    Kind::Vector,
];
const PICK_MISS_PARAMS: &[Kind] = &[Kind::Text, Kind::Text, Kind::Int];
const AUDIO_ENDED_PARAMS: &[Kind] = &[Kind::Entity];

fn event_definitions() -> [(&'static str, &'static [ambra::Phase], &'static [Kind]); 4] {
    [
        ("collision", &[ambra::Phase::Fixed], COLLISION_PARAMS),
        ("pick", &[ambra::Phase::Update], PICK_PARAMS),
        ("pick_miss", &[ambra::Phase::Update], PICK_MISS_PARAMS),
        ("audio_ended", &[ambra::Phase::Update], AUDIO_ENDED_PARAMS),
    ]
}

fn ingest_events(world: &mut World) {
    let pending = world
        .resource_mut::<GameEvents>()
        .map(GameEvents::take)
        .unwrap_or_default();
    if pending.is_empty() {
        return;
    }
    let mut queue = world.remove_resource::<ScriptEvents>().unwrap_or_default();
    for event in pending {
        match event {
            GameEvent::Collision(held) => queue.push_in(
                ambra::Phase::Fixed,
                "collision",
                vec![
                    EventValue::Entity(held.first),
                    EventValue::Entity(held.second),
                    EventValue::Text(Arc::from(held.phase.name())),
                    EventValue::Bool(held.sensor),
                ],
            ),
            GameEvent::Pick(held) => {
                let source = Arc::from(pointer_source_name(held.source));
                let phase = Arc::from(held.phase.name());
                match held.pick {
                    Pick::Hit(hit) => queue.push_in(
                        ambra::Phase::Update,
                        "pick",
                        vec![
                            EventValue::Text(source),
                            EventValue::Text(phase),
                            EventValue::Int(held.view as i64),
                            EventValue::Entity(hit.entity),
                            EventValue::Vector(hit.position),
                            EventValue::Vector(hit.normal),
                            EventValue::Vector(Vec3::new(hit.uv.x, hit.uv.y, 0.0)),
                        ],
                    ),
                    Pick::Miss | Pick::Stale => queue.push_in(
                        ambra::Phase::Update,
                        "pick_miss",
                        vec![
                            EventValue::Text(source),
                            EventValue::Text(phase),
                            EventValue::Int(held.view as i64),
                        ],
                    ),
                }
            }
            GameEvent::AudioEnded(entity) => {
                queue.push_in(
                    ambra::Phase::Update,
                    "audio_ended",
                    vec![EventValue::Entity(entity)],
                );
            }
        }
    }
    world.insert_resource(queue);
}

fn observe_script(scripts: &Scripts) -> Toml {
    let module = scripts.module();
    let globals = module
        .globals
        .iter()
        .enumerate()
        .map(|(index, global)| {
            (
                global.name.as_str(),
                value_toml(&scripts.globals()[index], module),
            )
        })
        .collect::<Vec<_>>();
    let components = module
        .components
        .iter()
        .map(|component| {
            let fields = component
                .fields
                .iter()
                .map(|field| {
                    (
                        field.name.as_str(),
                        Toml::string(module.type_name(&field.ty)),
                    )
                })
                .collect::<Vec<_>>();
            let defaults = component
                .fields
                .iter()
                .filter_map(|field| {
                    field.default.as_ref().map(|default| {
                        (
                            field.name.as_str(),
                            value_toml(&Value::constant(default, module), module),
                        )
                    })
                })
                .collect::<Vec<_>>();
            (
                component.name.as_str(),
                Toml::object([
                    ("fields", Toml::object(fields)),
                    ("defaults", Toml::object(defaults)),
                ]),
            )
        })
        .collect::<Vec<_>>();
    let structs = module
        .structs
        .iter()
        .map(|structure| {
            let fields = structure
                .fields
                .iter()
                .map(|field| {
                    (
                        field.name.as_str(),
                        Toml::string(module.type_name(&field.ty)),
                    )
                })
                .collect::<Vec<_>>();
            let defaults = structure
                .fields
                .iter()
                .filter_map(|field| {
                    field.default.as_ref().map(|default| {
                        (
                            field.name.as_str(),
                            value_toml(&Value::constant(default, module), module),
                        )
                    })
                })
                .collect::<Vec<_>>();
            (
                structure.name.as_str(),
                Toml::object([
                    ("fields", Toml::object(fields)),
                    ("defaults", Toml::object(defaults)),
                ]),
            )
        })
        .collect::<Vec<_>>();
    let enums = module
        .enums
        .iter()
        .map(|enumeration| {
            (
                enumeration.name.as_str(),
                Toml::array(
                    enumeration
                        .variants
                        .iter()
                        .map(|variant| Toml::string(variant.as_str()))
                        .collect(),
                ),
            )
        })
        .collect::<Vec<_>>();
    Toml::array(vec![Toml::object([
        ("globals", Toml::object(globals)),
        ("components", Toml::object(components)),
        ("structs", Toml::object(structs)),
        ("enums", Toml::object(enums)),
    ])])
}

fn value_toml(value: &Value, module: &Module) -> Toml {
    match value {
        Value::Unit => Toml::string("()"),
        Value::Bool(held) => Toml::boolean(*held),
        Value::Int(held) => Toml::signed(*held),
        Value::Float(held) if held.is_finite() => Toml::real(*held),
        Value::Float(held) => Toml::string(held.to_string()),
        Value::Vector(held) => Toml::array(vec![
            Toml::from(held.x),
            Toml::from(held.y),
            Toml::from(held.z),
        ]),
        Value::Entity(held) => Toml::string(format!(
            "entity {} of generation {}",
            held.index(),
            held.generation()
        )),
        Value::Component(row) => Toml::string(format!("the component row {row}")),
        Value::Text(held) => Toml::string(held.as_ref()),
        Value::List(items) => Toml::array(
            items
                .borrow()
                .iter()
                .map(|item| value_toml(item, module))
                .collect::<Vec<_>>(),
        ),
        Value::Optional(None) => Toml::string("none"),
        Value::Optional(Some(held)) => Toml::object([("some", value_toml(held, module))]),
        Value::Struct { name, fields } => {
            let names = module
                .structs
                .iter()
                .find(|held| held.name == name.as_ref())
                .map(|held| {
                    held.fields
                        .iter()
                        .map(|field| field.name.as_str())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let fields = fields
                .borrow()
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    let field = names.get(index).copied().unwrap_or("field");
                    (field, value_toml(value, module))
                })
                .collect::<Vec<_>>();
            Toml::object(fields)
        }
        Value::Enum { domain, variant } => Toml::string(format!("{domain}.{variant}")),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PropertyKind {
    Number,
    Whole,
    Bool,
    Text,
    Vector,
    Union(&'static [FieldType]),
}

impl PropertyKind {
    fn accepts(self, wanted: FieldType) -> bool {
        match (self, wanted) {
            (Self::Number, FieldType::Number)
            | (Self::Whole, FieldType::Whole)
            | (Self::Bool, FieldType::Bool)
            | (Self::Text, FieldType::Text) => true,
            (Self::Vector, FieldType::Vector(_)) => true,
            (Self::Union(kinds), wanted) => {
                kinds.iter().any(|held| Self::of(*held).accepts(wanted))
            }
            _ => false,
        }
    }

    fn of(kind: FieldType) -> Self {
        match kind {
            FieldType::Number => Self::Number,
            FieldType::Whole => Self::Whole,
            FieldType::Bool => Self::Bool,
            FieldType::Text => Self::Text,
            FieldType::Vector(_) => Self::Vector,
            FieldType::Union(kinds) => Self::Union(kinds),
            _ => Self::Union(&[]),
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Number => "a float",
            Self::Whole => "a whole number",
            Self::Bool => "a bool",
            Self::Text => "a string",
            Self::Vector => "a vector",
            Self::Union(_) => "a union value",
        }
    }
}

fn property_kind(registry: &Registry, path: &str) -> Option<PropertyKind> {
    if let Some(rest) = path.strip_prefix("transform.") {
        let (field, axis) = dome_scene::field::split(rest);
        if !matches!(field, "translation" | "rotation" | "scale") {
            return None;
        }
        return Some(if axis.is_some() {
            PropertyKind::Number
        } else {
            PropertyKind::Vector
        });
    }
    let (component, rest) = path.split_once('.')?;
    let spec = registry.spec(component)?;
    let (runtime, axis) = match spec.runtime_field(rest) {
        Some(runtime) => (runtime, None),
        None => {
            let (field, axis) = dome_scene::field::split(rest);
            (spec.runtime_field(field)?, axis)
        }
    };
    if axis.is_some() {
        return matches!(runtime.kind, FieldType::Vector(_)).then_some(PropertyKind::Number);
    }
    Some(PropertyKind::of(runtime.kind))
}

fn node_id(world: &World, entity: Entity) -> Result<String, Trap> {
    world
        .get::<SceneNode>(entity)
        .map(|node| node.id.clone())
        .ok_or_else(|| {
            Trap::new(format!(
                "the ambra script reaches the engine properties of the entity {} that holds no scene node",
                entity.index(),
            ))
        })
}

fn read_property(
    registry: &Registry,
    world: &World,
    entity: Entity,
    path: &str,
    wanted: FieldType,
    function: &str,
) -> Result<(String, SceneValue), Trap> {
    let id = node_id(world, entity)?;
    let kind = property_kind(registry, path).ok_or_else(|| {
        Trap::new(format!(
            "the ambra function {function} names the missing property {path} of the node {id}",
        ))
    })?;
    if !kind.accepts(wanted) {
        return Err(Trap::new(format!(
            "the ambra function {function} reads {} from the property {path} of the node {id}, which holds {}",
            PropertyKind::of(wanted).describe(),
            kind.describe(),
        )));
    }
    let value =
        dome_schema::read_runtime_property(world, registry, &id, path).ok_or_else(|| {
            Trap::new(format!(
                "the ambra function {function} reads the missing property {path} of the node {id}",
            ))
        })?;
    Ok((id, value))
}

fn value_mismatch(function: &str, path: &str, id: &str, wanted: &str, found: &str) -> Trap {
    Trap::new(format!(
        "the ambra function {function} reads {wanted} from the property {path} of the node {id}, which holds {found}",
    ))
}

fn get_number(registry: &Registry, world: &World, entity: Entity, path: &str) -> Result<f64, Trap> {
    let (id, value) = read_property(
        registry,
        world,
        entity,
        path,
        FieldType::Number,
        "get_number",
    )?;
    match value {
        SceneValue::Number(held) => Ok(f64::from(held)),
        other => Err(value_mismatch(
            "get_number",
            path,
            &id,
            "a float",
            other.kind(),
        )),
    }
}

fn get_int(registry: &Registry, world: &World, entity: Entity, path: &str) -> Result<i64, Trap> {
    let (id, value) = read_property(registry, world, entity, path, FieldType::Whole, "get_int")?;
    match value {
        SceneValue::Number(held) if held.is_finite() && held.fract() == 0.0 && held >= 0.0 => {
            Ok(held as i64)
        }
        other => Err(value_mismatch(
            "get_int",
            path,
            &id,
            "a whole number",
            other.kind(),
        )),
    }
}

fn get_bool(registry: &Registry, world: &World, entity: Entity, path: &str) -> Result<bool, Trap> {
    let (id, value) = read_property(registry, world, entity, path, FieldType::Bool, "get_bool")?;
    match value {
        SceneValue::Bool(held) => Ok(held),
        other => Err(value_mismatch(
            "get_bool",
            path,
            &id,
            "a bool",
            other.kind(),
        )),
    }
}

fn get_text(
    registry: &Registry,
    world: &World,
    entity: Entity,
    path: &str,
) -> Result<String, Trap> {
    let (id, value) = read_property(registry, world, entity, path, FieldType::Text, "get_text")?;
    match value {
        SceneValue::Text(held) => Ok(held),
        other => Err(value_mismatch(
            "get_text",
            path,
            &id,
            "a string",
            other.kind(),
        )),
    }
}

fn get_vector(
    registry: &Registry,
    world: &World,
    entity: Entity,
    path: &str,
) -> Result<Vec3, Trap> {
    let (id, value) = read_property(
        registry,
        world,
        entity,
        path,
        FieldType::Vector(dome_scene::VectorSize::Three),
        "get_vector",
    )?;
    match value {
        SceneValue::Vector(held) => Ok(held),
        other => Err(value_mismatch(
            "get_vector",
            path,
            &id,
            "a vector",
            other.kind(),
        )),
    }
}

fn set_property(
    call: &mut ambra::Call<'_>,
    registry: &Arc<Registry>,
    entity: Entity,
    path: &str,
    value: SceneValue,
) -> Result<(), Trap> {
    let id = node_id(call.world(), entity)?;
    let previous = dome_schema::read_runtime_property(call.world(), registry, &id, path)
        .ok_or_else(|| {
            Trap::new(format!(
                "the ambra script sets the missing property {path} of the node {id}",
            ))
        })?;
    let undo_registry = Arc::clone(registry);
    let undo_path = String::from(path);
    call.update(
        move |world| {
            let node = node_id(world, entity)?;
            dome_schema::set_runtime_property(world, registry, &node, path, &value)
                .map_err(Trap::new)
        },
        move |world| {
            if let Some(id) = world.get::<SceneNode>(entity).map(|node| node.id.clone()) {
                let _ = dome_schema::set_runtime_property(
                    world,
                    &undo_registry,
                    &id,
                    &undo_path,
                    &previous,
                );
            }
        },
    )
}

fn check_settable(
    registry: &Registry,
    world: &World,
    entity: Entity,
    path: &str,
    wanted: FieldType,
    function: &str,
) -> Result<(), Trap> {
    let id = node_id(world, entity)?;
    let kind = property_kind(registry, path).ok_or_else(|| {
        Trap::new(format!(
            "the ambra function {function} names the missing property {path} of the node {id}",
        ))
    })?;
    if kind.accepts(wanted) {
        Ok(())
    } else {
        Err(Trap::new(format!(
            "the ambra function {function} writes {} into the property {path} of the node {id}, which holds {}",
            PropertyKind::of(wanted).describe(),
            kind.describe(),
        )))
    }
}

fn gather_edges(world: &World) -> Result<&FrameEdges, Trap> {
    world
        .resource::<FrameEdges>()
        .ok_or_else(|| Trap::new("the ambra script reads input before the application holds it"))
}

fn gather_input(world: &World) -> Result<&Input, Trap> {
    world
        .resource::<Input>()
        .ok_or_else(|| Trap::new("the ambra script reads input before the application holds it"))
}

fn gather_key(name: &str) -> Result<dome_window::KeyCode, Trap> {
    key_code(name).ok_or_else(|| Trap::new(format!("the ambra script names no key {name}")))
}

fn gather_button(name: &str) -> Result<dome_window::MouseButton, Trap> {
    button_code(name)
        .ok_or_else(|| Trap::new(format!("the ambra script names no mouse button {name}")))
}

pub fn schema(registry: &Arc<Registry>) -> SchemaFragment {
    let hosts = hosts_with(registry)
        .signatures()
        .into_iter()
        .map(|signature| {
            Toml::object([
                ("name", Toml::string(signature.name)),
                (
                    "params",
                    Toml::array(
                        signature
                            .params
                            .iter()
                            .map(|ty| Toml::string(type_name(ty)))
                            .collect::<Vec<_>>(),
                    ),
                ),
                ("result", Toml::string(type_name(&signature.result))),
            ])
        })
        .collect::<Vec<_>>();
    let keywords = Keyword::ALL
        .iter()
        .map(|keyword| Toml::string(keyword.name()))
        .collect::<Vec<_>>();
    let intrinsics = Intrinsic::ALL
        .iter()
        .map(|intrinsic| Toml::string(intrinsic.name()))
        .collect::<Vec<_>>();
    let events = event_definitions()
        .into_iter()
        .map(|(name, phases, params)| {
            Toml::object([
                ("name", Toml::string(name)),
                (
                    "phases",
                    Toml::array(
                        phases
                            .iter()
                            .map(|phase| {
                                Toml::string(match phase {
                                    ambra::Phase::Fixed => "fixed",
                                    ambra::Phase::Update => "update",
                                })
                            })
                            .collect(),
                    ),
                ),
                (
                    "params",
                    Toml::array(
                        params
                            .iter()
                            .map(|kind| Toml::string(kind.name()))
                            .collect(),
                    ),
                ),
            ])
        })
        .collect::<Vec<_>>();
    let mut writable = registry.runtime_paths(RuntimeAccess::Writable);
    writable.extend(
        [
            "transform.translation",
            "transform.rotation",
            "transform.scale",
        ]
        .into_iter()
        .map(String::from),
    );
    writable.sort();
    writable.dedup();
    let mut read_only = registry.runtime_paths(RuntimeAccess::ReadOnly);
    read_only.sort();
    read_only.dedup();
    let strings = |values: &[String]| {
        Toml::array(
            values
                .iter()
                .map(|value| Toml::string(value.as_str()))
                .collect::<Vec<_>>(),
        )
    };
    let value = Toml::object([
        (
            "types",
            Toml::array(
                [
                    "bool", "int", "float", "string", "vec3", "entity", "list", "optional",
                    "struct", "enum",
                ]
                .into_iter()
                .map(Toml::string)
                .collect::<Vec<_>>(),
            ),
        ),
        (
            "type_syntax",
            Toml::object([
                ("list", Toml::string("list<T>")),
                ("optional", Toml::string("T?")),
                ("struct", Toml::string("struct Name { field: T, }")),
                ("enum", Toml::string("enum Name { Variant, }")),
                (
                    "component",
                    Toml::string("component Name { field: T = value, }"),
                ),
            ]),
        ),
        ("keywords", Toml::array(keywords)),
        ("intrinsics", Toml::array(intrinsics)),
        ("hosts", Toml::array(hosts)),
        ("events", Toml::array(events)),
        ("runtime_writable", strings(&writable)),
        ("runtime_read_only", strings(&read_only)),
    ]);
    let script = dome_scene::described_object(
        "observe.script",
        &[
            dome_scene::FieldMetadata {
                name: "globals",
                kind: FieldType::Map(&[FieldType::Any]),
                range: None,
                domain: None,
                references: &[],
                allow_empty: false,
            },
            dome_scene::FieldMetadata {
                name: "components",
                kind: FieldType::Map(&[FieldType::Any]),
                range: None,
                domain: None,
                references: &[],
                allow_empty: false,
            },
            dome_scene::FieldMetadata {
                name: "structs",
                kind: FieldType::Map(&[FieldType::Any]),
                range: None,
                domain: None,
                references: &[],
                allow_empty: false,
            },
            dome_scene::FieldMetadata {
                name: "enums",
                kind: FieldType::Map(&[FieldType::Any]),
                range: None,
                domain: None,
                references: &[],
                allow_empty: false,
            },
        ],
        &["globals"],
        Toml::object(std::iter::empty::<(&str, Toml)>()),
    );
    SchemaFragment::new("ambra", value, vec![script]).with_observe([ObserveField::new(
        "scripts",
        FieldType::Objects(dome_scene::LengthRange::any()),
    )
    .with_default(Toml::array(Vec::new()))
    .with_object("observe.script")])
}

fn type_name(ty: &Type) -> String {
    match ty {
        Type::Void => String::from("void"),
        Type::Value(kind) => String::from(kind.name()),
        Type::List(element) => format!("list<{}>", type_name(element)),
        Type::Optional(inner) => format!("{}?", type_name(inner)),
        Type::Struct(_) | Type::Enum(_) => {
            panic!("a host function holds no declared type")
        }
        Type::Component(_) => panic!("a host function holds no component type"),
    }
}

pub fn hosts() -> Hosts {
    hosts_with(&Arc::new(Registry::default()))
}

pub fn hosts_with(registry: &Arc<Registry>) -> Hosts {
    let mut hosts = Hosts::new();
    hosts
        .function("log", &[Type::TEXT], Type::VOID, |arguments, _| {
            println!("[ambra] {}", arguments[0].text());
            Ok(Value::Unit)
        })
        .function("delta", &[], Type::FLOAT, |_, call| {
            Ok(Value::Float(seconds(call.world(), |time| time.delta())?))
        })
        .function("elapsed", &[], Type::FLOAT, |_, call| {
            Ok(Value::Float(seconds(call.world(), |time| {
                time.elapsed().as_secs_f32()
            })?))
        })
        .function("frame", &[], Type::INT, |_, call| {
            let time = call.world().resource::<Time>().ok_or_else(|| {
                Trap::new("the ambra script reads the frame before the application holds time")
            })?;
            Ok(Value::Int(time.frame() as i64))
        })
        .function("find", &[Type::TEXT], Type::ENTITY, |arguments, call| {
            let id = arguments[0].text();
            let entity = call
                .world()
                .resource::<NodeMap>()
                .and_then(|nodes| nodes.id(id))
                .or_else(|| {
                    call.world()
                        .resource::<RuntimeNodes>()
                        .and_then(|nodes| nodes.id(id))
                        .filter(|entity| call.world().is_alive(*entity))
                })
                .ok_or_else(|| Trap::new(format!("the ambra script finds no scene node {id}")))?;
            Ok(Value::Entity(entity))
        })
        .function("alive", &[Type::ENTITY], Type::BOOL, |arguments, call| {
            Ok(Value::Bool(call.world().is_alive(arguments[0].entity())))
        })
        .function(
            "position",
            &[Type::ENTITY],
            Type::VECTOR,
            |arguments, call| {
                Ok(Value::Vector(
                    transform(call.world(), arguments[0].entity())?
                        .0
                        .translation,
                ))
            },
        )
        .function(
            "set_position",
            &[Type::ENTITY, Type::VECTOR],
            Type::VOID,
            |arguments, call| {
                let translation = arguments[1].vector();
                if !finite(translation) {
                    return Err(Trap::new(format!(
                        "the ambra script sets the position {translation:?}"
                    )));
                }
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.translation = translation;
                })
                .map(|()| Value::Unit)
            },
        )
        .function(
            "rotation",
            &[Type::ENTITY],
            Type::VECTOR,
            |arguments, call| {
                Ok(Value::Vector(dome_scene::field::euler(
                    transform(call.world(), arguments[0].entity())?.0.rotation,
                )))
            },
        )
        .function(
            "set_rotation",
            &[Type::ENTITY, Type::VECTOR],
            Type::VOID,
            |arguments, call| {
                let angles = arguments[1].vector();
                if !finite(angles) {
                    return Err(Trap::new(format!(
                        "the ambra script sets the rotation {angles:?}"
                    )));
                }
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.rotation = Quat::from_yaw_pitch_roll(
                        angles.x.to_radians(),
                        angles.y.to_radians(),
                        angles.z.to_radians(),
                    );
                })
                .map(|()| Value::Unit)
            },
        )
        .function("scale", &[Type::ENTITY], Type::VECTOR, |arguments, call| {
            Ok(Value::Vector(
                transform(call.world(), arguments[0].entity())?.0.scale,
            ))
        })
        .function(
            "set_scale",
            &[Type::ENTITY, Type::VECTOR],
            Type::VOID,
            |arguments, call| {
                let scale = arguments[1].vector();
                if !finite(scale) || scale.x == 0.0 || scale.y == 0.0 || scale.z == 0.0 {
                    return Err(Trap::new(format!(
                        "the ambra script sets the scale {scale:?}"
                    )));
                }
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.scale = scale;
                })
                .map(|()| Value::Unit)
            },
        )
        .function(
            "rotate_y",
            &[Type::ENTITY, Type::FLOAT],
            Type::VOID,
            |arguments, call| {
                let angle = arguments[1].float();
                if !angle.is_finite() {
                    return Err(Trap::new(format!(
                        "the ambra script rotates by {angle} degrees"
                    )));
                }
                let rotation = Quat::from_rotation_y(angle as f32);
                call.edit::<LocalTransform>(arguments[0].entity(), |held| {
                    held.0.rotation = rotation * held.0.rotation;
                })
                .map(|()| Value::Unit)
            },
        )
        .function(
            "parent",
            &[Type::ENTITY],
            Type::list(Type::ENTITY),
            |arguments, call| {
                let parent = call.world().get::<Parent>(arguments[0].entity());
                Ok(Value::from_list(
                    parent
                        .map(|held| Value::Entity(held.entity()))
                        .into_iter()
                        .collect(),
                ))
            },
        )
        .function(
            "children",
            &[Type::ENTITY],
            Type::list(Type::ENTITY),
            |arguments, call| {
                let held = children(call.world(), arguments[0].entity())
                    .iter()
                    .map(|child| Value::Entity(*child))
                    .collect();
                Ok(Value::from_list(held))
            },
        );
    add_runtime_hosts(&mut hosts, registry);
    for (name, phases, params) in event_definitions() {
        hosts.event_with_phases(name, phases, params);
    }
    add_property_hosts(&mut hosts, registry);
    add_input_hosts(&mut hosts);
    hosts
}

enum Instantiation {
    Template(String),
    Prefab(String),
}

fn instantiate_nodes(
    call: &mut ambra::Call<'_>,
    registry: &Arc<Registry>,
    parent: Option<Entity>,
    source: Instantiation,
) -> Result<Entity, Trap> {
    let previous = call
        .world()
        .resource::<RuntimeNodes>()
        .cloned()
        .unwrap_or_default();
    let previous_nodes = call.world().resource::<NodeMap>().cloned();
    let previous_animations = call.world().resource::<AnimationLibrary>().cloned();
    let previous_graphs = call.world().resource::<GraphLibrary>().cloned();
    let log = Rc::new(RefCell::new(Vec::<Entity>::new()));
    let root = Rc::new(RefCell::new(None::<Entity>));
    let apply_log = Rc::clone(&log);
    let apply_root = Rc::clone(&root);
    let apply_registry = Arc::clone(registry);
    call.update(
        move |world| {
            let spawned = match &source {
                Instantiation::Template(template) => {
                    spawn_template(world, &apply_registry, template, parent)
                }
                Instantiation::Prefab(path) => spawn_prefab(world, &apply_registry, path, parent),
            }
            .map_err(Trap::new)?;
            *apply_root.borrow_mut() = Some(spawned.root);
            apply_log
                .borrow_mut()
                .extend(spawned.entities.iter().copied());
            for entity in spawned.entities {
                world.insert(entity, ambra::ScriptSpawned);
            }
            Ok(())
        },
        move |world| {
            for entity in log.borrow().iter().copied().rev() {
                world.despawn(entity);
            }
            world.insert_resource(previous);
            match previous_nodes {
                Some(held) => {
                    world.insert_resource(held);
                }
                None => {
                    world.remove_resource::<NodeMap>();
                }
            }
            match previous_animations {
                Some(held) => {
                    world.insert_resource(held);
                }
                None => {
                    world.remove_resource::<AnimationLibrary>();
                }
            }
            match previous_graphs {
                Some(held) => {
                    world.insert_resource(held);
                }
                None => {
                    world.remove_resource::<GraphLibrary>();
                }
            }
        },
    )?;
    root.borrow()
        .ok_or_else(|| Trap::new("the ambra instantiation completes without a root entity"))
}

fn add_runtime_hosts(hosts: &mut Hosts, registry: &Arc<Registry>) {
    let template_registry = Arc::clone(registry);
    hosts.function(
        "instantiate",
        &[Type::ENTITY],
        Type::ENTITY,
        move |arguments, call| {
            let id = node_id(call.world(), arguments[0].entity())?;
            let root =
                instantiate_nodes(call, &template_registry, None, Instantiation::Template(id))?;
            Ok(Value::Entity(root))
        },
    );
    let prefab_registry = Arc::clone(registry);
    hosts.function(
        "instantiate_prefab",
        &[Type::TEXT],
        Type::ENTITY,
        move |arguments, call| {
            let root = instantiate_nodes(
                call,
                &prefab_registry,
                None,
                Instantiation::Prefab(String::from(arguments[0].text())),
            )?;
            Ok(Value::Entity(root))
        },
    );
    hosts.function(
        "set_parent",
        &[Type::ENTITY, Type::ENTITY],
        Type::VOID,
        |arguments, call| {
            let child = arguments[0].entity();
            let parent = arguments[1].entity();
            let world = call.world();
            if !world.is_alive(child) || !world.is_alive(parent) {
                return Err(Trap::new(format!(
                    "the ambra script parents the entities {}, {}, where one is dead",
                    child.index(),
                    parent.index(),
                )));
            }
            if child == parent {
                return Err(Trap::new(format!(
                    "the ambra script parents the entity {} to itself",
                    child.index(),
                )));
            }
            if !world.contains::<LocalTransform>(child) || !world.contains::<LocalTransform>(parent)
            {
                return Err(Trap::new(format!(
                    "the ambra script parents the entity {} to {}, which holds no local transform",
                    child.index(),
                    parent.index(),
                )));
            }
            let mut at = Some(parent);
            while let Some(held) = at {
                if held == child {
                    return Err(Trap::new(format!(
                        "the ambra script closes the hierarchy of the entity {} into a cycle",
                        child.index(),
                    )));
                }
                at = world.get::<Parent>(held).map(Parent::entity);
            }
            let previous = world.get::<Parent>(child).map(Parent::entity);
            call.update(
                move |world| {
                    dome_ecs::set_parent(world, child, parent);
                    Ok(())
                },
                move |world| {
                    if !world.is_alive(child) {
                        return;
                    }
                    match previous {
                        Some(previous)
                            if world.is_alive(previous)
                                && world.contains::<LocalTransform>(previous) =>
                        {
                            dome_ecs::set_parent(world, child, previous);
                        }
                        _ => {
                            dome_ecs::clear_parent(world, child);
                        }
                    }
                },
            )?;
            Ok(Value::Unit)
        },
    );
    hosts.function(
        "clear_parent",
        &[Type::ENTITY],
        Type::VOID,
        |arguments, call| {
            let child = arguments[0].entity();
            let world = call.world();
            if !world.is_alive(child) {
                return Err(Trap::new(format!(
                    "the ambra script clears the parent of the dead entity {}",
                    child.index(),
                )));
            }
            let previous = world.get::<Parent>(child).map(Parent::entity);
            call.update(
                move |world| {
                    dome_ecs::clear_parent(world, child);
                    Ok(())
                },
                move |world| {
                    if let Some(previous) = previous
                        && world.is_alive(child)
                        && world.is_alive(previous)
                        && world.contains::<LocalTransform>(previous)
                    {
                        dome_ecs::set_parent(world, child, previous);
                    }
                },
            )?;
            Ok(Value::Unit)
        },
    );
}

fn add_property_hosts(hosts: &mut Hosts, registry: &Arc<Registry>) {
    let getter_registry = Arc::clone(registry);
    hosts.function(
        "get_number",
        &[Type::ENTITY, Type::TEXT],
        Type::FLOAT,
        move |arguments, call| {
            Ok(Value::Float(get_number(
                &getter_registry,
                call.world(),
                arguments[0].entity(),
                arguments[1].text(),
            )?))
        },
    );
    let getter_registry = Arc::clone(registry);
    hosts.function(
        "get_int",
        &[Type::ENTITY, Type::TEXT],
        Type::INT,
        move |arguments, call| {
            Ok(Value::Int(get_int(
                &getter_registry,
                call.world(),
                arguments[0].entity(),
                arguments[1].text(),
            )?))
        },
    );
    let getter_registry = Arc::clone(registry);
    hosts.function(
        "get_bool",
        &[Type::ENTITY, Type::TEXT],
        Type::BOOL,
        move |arguments, call| {
            Ok(Value::Bool(get_bool(
                &getter_registry,
                call.world(),
                arguments[0].entity(),
                arguments[1].text(),
            )?))
        },
    );
    let getter_registry = Arc::clone(registry);
    hosts.function(
        "get_text",
        &[Type::ENTITY, Type::TEXT],
        Type::TEXT,
        move |arguments, call| {
            let text = get_text(
                &getter_registry,
                call.world(),
                arguments[0].entity(),
                arguments[1].text(),
            )?;
            Ok(Value::Text(Arc::from(text.as_str())))
        },
    );
    let getter_registry = Arc::clone(registry);
    hosts.function(
        "get_vector",
        &[Type::ENTITY, Type::TEXT],
        Type::VECTOR,
        move |arguments, call| {
            Ok(Value::Vector(get_vector(
                &getter_registry,
                call.world(),
                arguments[0].entity(),
                arguments[1].text(),
            )?))
        },
    );
    let checker_registry = Arc::clone(registry);
    hosts.function(
        "has_property",
        &[Type::ENTITY, Type::TEXT],
        Type::BOOL,
        move |arguments, call| {
            let entity = arguments[0].entity();
            let path = arguments[1].text();
            let id = node_id(call.world(), entity)?;
            let held = property_kind(&checker_registry, path).is_some()
                && dome_schema::read_runtime_property(call.world(), &checker_registry, &id, path)
                    .is_some();
            Ok(Value::Bool(held))
        },
    );
    let setter_registry = Arc::clone(registry);
    hosts.function(
        "set_number",
        &[Type::ENTITY, Type::TEXT, Type::FLOAT],
        Type::VOID,
        move |arguments, call| {
            let entity = arguments[0].entity();
            let path = arguments[1].text();
            let raw = arguments[2].float();
            let number = raw as f32;
            if !raw.is_finite() || !number.is_finite() {
                return Err(Trap::new(format!(
                    "the ambra script sets the property {path} to {raw}, which spans no finite number",
                )));
            }
            check_settable(
                &setter_registry,
                call.world(),
                entity,
                path,
                FieldType::Number,
                "set_number",
            )?;
            set_property(
                call,
                &setter_registry,
                entity,
                path,
                SceneValue::Number(number),
            )?;
            Ok(Value::Unit)
        },
    );
    let setter_registry = Arc::clone(registry);
    hosts.function(
        "set_int",
        &[Type::ENTITY, Type::TEXT, Type::INT],
        Type::VOID,
        move |arguments, call| {
            let entity = arguments[0].entity();
            let path = arguments[1].text();
            let raw = arguments[2].integer();
            let number = raw as f32;
            if !number.is_finite() || number as i64 != raw {
                return Err(Trap::new(format!(
                    "the ambra script sets the property {path} to {raw}, which spans no finite whole number",
                )));
            }
            check_settable(
                &setter_registry,
                call.world(),
                entity,
                path,
                FieldType::Whole,
                "set_int",
            )?;
            set_property(
                call,
                &setter_registry,
                entity,
                path,
                SceneValue::Number(number),
            )?;
            Ok(Value::Unit)
        },
    );
    let setter_registry = Arc::clone(registry);
    hosts.function(
        "set_bool",
        &[Type::ENTITY, Type::TEXT, Type::BOOL],
        Type::VOID,
        move |arguments, call| {
            let entity = arguments[0].entity();
            let path = arguments[1].text();
            check_settable(
                &setter_registry,
                call.world(),
                entity,
                path,
                FieldType::Bool,
                "set_bool",
            )?;
            set_property(
                call,
                &setter_registry,
                entity,
                path,
                SceneValue::Bool(arguments[2].boolean()),
            )?;
            Ok(Value::Unit)
        },
    );
    let setter_registry = Arc::clone(registry);
    hosts.function(
        "set_text",
        &[Type::ENTITY, Type::TEXT, Type::TEXT],
        Type::VOID,
        move |arguments, call| {
            let entity = arguments[0].entity();
            let path = arguments[1].text();
            check_settable(
                &setter_registry,
                call.world(),
                entity,
                path,
                FieldType::Text,
                "set_text",
            )?;
            set_property(
                call,
                &setter_registry,
                entity,
                path,
                SceneValue::Text(String::from(arguments[2].text())),
            )?;
            Ok(Value::Unit)
        },
    );
    let setter_registry = Arc::clone(registry);
    hosts.function(
        "set_vector",
        &[Type::ENTITY, Type::TEXT, Type::VECTOR],
        Type::VOID,
        move |arguments, call| {
            let entity = arguments[0].entity();
            let path = arguments[1].text();
            let vector = arguments[2].vector();
            if !finite(vector) {
                return Err(Trap::new(format!(
                    "the ambra script sets the property {path} to {vector:?}",
                )));
            }
            check_settable(
                &setter_registry,
                call.world(),
                entity,
                path,
                FieldType::Vector(dome_scene::VectorSize::Three),
                "set_vector",
            )?;
            set_property(
                call,
                &setter_registry,
                entity,
                path,
                SceneValue::Vector(vector),
            )?;
            Ok(Value::Unit)
        },
    );
}

fn add_input_hosts(hosts: &mut Hosts) {
    hosts
        .function("key_down", &[Type::TEXT], Type::BOOL, |arguments, call| {
            let key = gather_key(arguments[0].text())?;
            Ok(Value::Bool(gather_input(call.world())?.key_down(key)))
        })
        .function(
            "key_pressed",
            &[Type::TEXT],
            Type::BOOL,
            |arguments, call| {
                let key = gather_key(arguments[0].text())?;
                Ok(Value::Bool(
                    gather_edges(call.world())?.keys_pressed.contains(&key),
                ))
            },
        )
        .function(
            "key_released",
            &[Type::TEXT],
            Type::BOOL,
            |arguments, call| {
                let key = gather_key(arguments[0].text())?;
                Ok(Value::Bool(
                    gather_edges(call.world())?.keys_released.contains(&key),
                ))
            },
        )
        .function(
            "button_down",
            &[Type::TEXT],
            Type::BOOL,
            |arguments, call| {
                let button = gather_button(arguments[0].text())?;
                Ok(Value::Bool(gather_input(call.world())?.button_down(button)))
            },
        )
        .function(
            "button_pressed",
            &[Type::TEXT],
            Type::BOOL,
            |arguments, call| {
                let button = gather_button(arguments[0].text())?;
                Ok(Value::Bool(
                    gather_edges(call.world())?
                        .buttons_pressed
                        .contains(&button),
                ))
            },
        )
        .function(
            "button_released",
            &[Type::TEXT],
            Type::BOOL,
            |arguments, call| {
                let button = gather_button(arguments[0].text())?;
                Ok(Value::Bool(
                    gather_edges(call.world())?
                        .buttons_released
                        .contains(&button),
                ))
            },
        )
        .function("cursor", &[], Type::VECTOR, |_, call| {
            let cursor = gather_input(call.world())?
                .cursor()
                .ok_or_else(|| Trap::new("the ambra script reads the cursor outside the window"))?;
            Ok(Value::Vector(Vec3::new(cursor[0], cursor[1], 0.0)))
        })
        .function("cursor_delta", &[], Type::VECTOR, |_, call| {
            let delta = gather_edges(call.world())?.cursor_delta;
            Ok(Value::Vector(Vec3::new(delta[0], delta[1], 0.0)))
        })
        .function("scroll", &[], Type::VECTOR, |_, call| {
            let scroll = gather_edges(call.world())?.scroll;
            Ok(Value::Vector(Vec3::new(scroll[0], scroll[1], 0.0)))
        })
        .function("text_input", &[], Type::TEXT, |_, call| {
            let text = gather_edges(call.world())?.text.as_str();
            Ok(Value::Text(Arc::from(text)))
        })
        .function("focused", &[], Type::BOOL, |_, call| {
            Ok(Value::Bool(gather_input(call.world())?.focused()))
        });
}

fn transform(world: &World, entity: Entity) -> Result<&LocalTransform, Trap> {
    world.get::<LocalTransform>(entity).ok_or_else(|| {
        Trap::new(format!(
            "the ambra script reads the entity {} that holds no local transform",
            entity.index(),
        ))
    })
}

fn seconds(world: &World, span: impl FnOnce(&Time) -> f32) -> Result<f64, Trap> {
    let time = world
        .resource::<Time>()
        .ok_or_else(|| Trap::new("the ambra script reads time before the application holds it"))?;
    Ok(f64::from(span(time)))
}

fn finite(vector: Vec3) -> bool {
    vector.x.is_finite() && vector.y.is_finite() && vector.z.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_scene::{Changed, Scene};
    use dome_schema::{Assets, Registry, SceneSync};
    use std::sync::Arc;

    struct NoAssets;

    impl Assets for NoAssets {
        fn mesh(&self, id: &str) -> dome_render::Mesh {
            panic!("the prefab scene holds no mesh {id}")
        }

        fn material(&self, id: &str) -> dome_render::Material {
            panic!("the prefab scene holds no material {id}")
        }

        fn skin(&self, id: &str, node: &str) -> dome_scene::SkinData {
            panic!("the prefab scene holds no skin {id} for {node}")
        }

        fn animation(
            &self,
            id: &str,
            _targets: &[dome_scene::NodeId],
        ) -> Arc<dome_animation::Clip> {
            panic!("the prefab scene holds no animation {id}")
        }
    }

    fn scene_world() -> (World, Entity) {
        let text = "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\n[[nodes]]\nid = \"cube\"\ntransform = { translation = [1.0, 2.0, 3.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\n";
        let scene = Arc::new(
            Scene::parse(text, ".", "the script scene", Arc::new(Registry::default()))
                .expect("the script scene parses"),
        );
        let mut world = World::new();
        let mut sync = SceneSync::new(Arc::new(Registry::default()));
        sync.sync(&scene, &mut world, &NoAssets, &Changed::none());
        let cube = sync.id("cube").expect("the cube node syncs");
        (world, cube)
    }

    fn light_world() -> (World, Entity, Arc<Registry>) {
        let registry = Arc::new(Registry::default());
        let text = "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\n[[nodes]]\nid = \"lamp\"\ntransform = { translation = [0.0, 1.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\npoint_light = { color = [1.0, 1.0, 1.0], intensity = 2.0, range = 8.0 }\n";
        let schema: Arc<dyn Schema> = registry.clone();
        let scene = Arc::new(
            Scene::parse(text, ".", "the light scene", schema).expect("the light scene parses"),
        );
        let mut world = World::new();
        let mut sync = SceneSync::new(Arc::clone(&registry));
        sync.sync(&scene, &mut world, &NoAssets, &Changed::none());
        let lamp = sync.id("lamp").expect("the lamp node syncs");
        (world, lamp, registry)
    }

    fn temp_scripts(name: &str, source: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("dome-ambra-engine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the scripts folder opens");
        std::fs::write(root.join("main.ama"), source).expect("the script writes");
        root
    }

    #[test]
    fn the_starter_script_checks_against_the_engine_hosts() {
        ambra::compile("main.ama", dome_project::STARTER_SCRIPT, &hosts())
            .expect("the starter script checks");
    }

    #[test]
    fn scripts_drive_engine_transforms_and_scene_queries() {
        let root = temp_scripts(
            "run",
            "component Spinner {\n    speed: float = 1.0,\n}\n\nboot {\n    let cube = find(\"cube\");\n    add(cube, Spinner { speed: 2.0 });\n    set_position(cube, vec3(4.0, 5.0, 6.0));\n    set_scale(cube, vec3(2.0, 2.0, 2.0));\n    set_rotation(cube, vec3(0.0, 90.0, 0.0));\n}\n\nsystem turn(spin: read Spinner) {\n    let angles = rotation(self);\n    set_rotation(self, angles);\n    let scaled = scale(self);\n    set_scale(self, scaled);\n    rotate_y(self, spin.speed);\n    let where = position(self);\n    set_position(self, where + vec3(0.0, 1.0, 0.0));\n    let roots = parent(self);\n    let kids = children(self);\n    if length(roots) > 0 || length(kids) > 0 {\n        set_position(self, vec3(0.0, 0.0, 0.0));\n    }\n}\n\nschedule update {\n    turn,\n}\n",
        );
        let mut scripts = Scripts::load(&root, hosts()).expect("the script loads");
        let (mut world, cube) = scene_world();
        scripts.boot(&mut world).expect("the script boots");
        let booted = world
            .get::<LocalTransform>(cube)
            .expect("the cube transforms")
            .0;
        assert_eq!(booted.translation, Vec3::new(4.0, 5.0, 6.0));
        assert_eq!(booted.scale, Vec3::new(2.0, 2.0, 2.0));
        let before = booted.rotation;
        scripts.update(&mut world).expect("the script updates");
        let moved = world
            .get::<LocalTransform>(cube)
            .expect("the cube transforms")
            .0;
        assert_eq!(moved.translation, Vec3::new(4.0, 6.0, 6.0));
        assert_ne!(moved.rotation, before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scripts_read_and_write_scene_properties_and_restore_on_fault() {
        let root = temp_scripts(
            "properties-run",
            "boot {\n    let lamp = find(\"lamp\");\n    let values = get_number(lamp, \"point_light.intensity\");\n    set_number(lamp, \"point_light.intensity\", 5.0);\n    set_vector(lamp, \"point_light.color\", vec3(0.5, 0.25, 1.0));\n    log(text(values) + \" \" + text(get_number(lamp, \"point_light.intensity\")));\n}\n",
        );
        let (mut world, lamp, registry) = light_world();
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&root, &hosts).expect("the script checks");
        let mut scripts = Scripts::new(module, hosts);
        scripts.boot(&mut world).expect("the script boots");
        assert_eq!(
            get_number(&registry, &world, lamp, "point_light.intensity").unwrap(),
            5.0
        );
        assert_eq!(
            get_vector(&registry, &world, lamp, "point_light.color").unwrap(),
            Vec3::new(0.5, 0.25, 1.0)
        );
        let fault = temp_scripts(
            "properties-fault",
            "boot {\n    let lamp = find(\"lamp\");\n    set_number(lamp, \"point_light.intensity\", 5.0);\n    let zero = 0;\n    let value = 1 / zero;\n}\n",
        );
        let (mut world, lamp, registry) = light_world();
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&fault, &hosts).expect("the fault script checks");
        let mut failing = Scripts::new(module, hosts);
        assert!(failing.boot(&mut world).is_err());
        assert_eq!(
            get_number(&registry, &world, lamp, "point_light.intensity").unwrap(),
            2.0,
            "a trapped boot restores the property it wrote"
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&fault);
    }

    #[test]
    fn scripts_read_engine_input_and_name_errors_fail() {
        let root = temp_scripts(
            "input",
            "system poll() {\n    if key_pressed(\"KeyW\") && key_down(\"KeyW\") {\n        let at = cursor();\n        log(text(at.x) + \",\" + text(at.y) + \" \" + text_input());\n    }\n}\n\nschedule update {\n    poll,\n}\n",
        );
        let registry = Arc::new(Registry::default());
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&root, &hosts).expect("the input script checks");
        let mut scripts = Scripts::new(module, hosts);
        let mut world = World::new();
        world.insert_resource(Time::new(
            dome_time::Step::from_hz(60.0),
            std::num::NonZeroU32::new(8).expect("a fixed budget"),
        ));
        world.insert_resource(Input::default());
        world.insert_resource(FrameEdges::default());
        let mut input = Input::default();
        input.handle(dome_window::Event::Key {
            code: Some(dome_window::KeyCode::KeyW),
            pressed: true,
            repeat: false,
            synthetic: false,
            text: Some(String::from("w")),
        });
        input.handle(dome_window::Event::CursorMoved { x: 3.0, y: 4.0 });
        world.insert_resource(input);
        world.insert_resource(FrameEdges {
            keys_pressed: vec![dome_window::KeyCode::KeyW],
            text: String::from("w"),
            ..FrameEdges::default()
        });
        scripts.boot(&mut world).expect("the input script boots");
        scripts.update(&mut world).expect("the input script polls");
        let _ = std::fs::remove_dir_all(&root);
        let fault = temp_scripts(
            "input-fault",
            "boot {\n    log(text(key_down(\"KeyMissing\")));\n}\n",
        );
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&fault, &hosts).expect("the fault script checks");
        let mut failing = Scripts::new(module, hosts);
        let trap = failing.boot(&mut world).expect_err("an unknown key fails");
        assert!(trap.message().contains("KeyMissing"), "{}", trap.message());
        let _ = std::fs::remove_dir_all(&fault);
    }

    #[test]
    fn game_events_bridge_into_script_event_handlers() {
        let root = temp_scripts(
            "events",
            "global collisions: int = 0;\nglobal misses: int = 0;\nglobal ended: int = 0;\n\nevent fixed collision(first: entity, second: entity, phase: string, sensor: bool) {\n    collisions += 1;\n}\n\nevent update pick_miss(source: string, phase: string, view: int) {\n    misses += 1;\n}\n\nevent update audio_ended(who: entity) {\n    ended += 1;\n}\n\nschedule update {\n}\n",
        );
        let registry = Arc::new(Registry::default());
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&root, &hosts).expect("the event script checks");
        let mut scripts = Scripts::new(module, hosts);
        let mut world = World::new();
        scripts.boot(&mut world).expect("the event script boots");
        let first = world.spawn();
        let second = world.spawn();
        world.insert_resource(GameEvents::default());
        world
            .resource_mut::<GameEvents>()
            .unwrap()
            .push(GameEvent::Collision(dome_physics::CollisionEvent {
                first,
                second,
                phase: dome_physics::CollisionPhase::Begin,
                sensor: false,
            }));
        world
            .resource_mut::<GameEvents>()
            .unwrap()
            .push(GameEvent::Pick(dome_app::PickEvent {
                pick: Pick::Miss,
                phase: dome_app::PickPhase::Hover,
                source: dome_window::PointerSource::Touch(3),
                view: 1,
                position: [4.0, 5.0],
            }));
        world
            .resource_mut::<GameEvents>()
            .unwrap()
            .push(GameEvent::AudioEnded(second));
        ingest_events(&mut world);
        let events = world
            .resource::<ScriptEvents>()
            .expect("ingest queues events");
        assert_eq!(events.len(), 3);
        assert_eq!(events.front().unwrap().name, "collision");
        let queued = events.front().unwrap().args.clone();
        assert_eq!(queued[0], EventValue::Entity(first));
        assert_eq!(queued[1], EventValue::Entity(second));
        assert_eq!(queued[2], EventValue::Text("begin".into()));
        assert_eq!(queued[3], EventValue::Bool(false));
        assert!(world.resource::<GameEvents>().unwrap().is_empty());
        scripts.fixed(&mut world).expect("the fixed handler runs");
        assert_eq!(scripts.globals()[0], Value::Int(1));
        assert_eq!(scripts.globals()[1], Value::Int(0));
        assert_eq!(scripts.globals()[2], Value::Int(0));
        assert_eq!(world.resource::<ScriptEvents>().unwrap().len(), 2);
        scripts.update(&mut world).expect("the update handlers run");
        assert_eq!(scripts.globals()[0], Value::Int(1));
        assert_eq!(scripts.globals()[1], Value::Int(1));
        assert_eq!(scripts.globals()[2], Value::Int(1));
        assert!(world.resource::<ScriptEvents>().unwrap().is_empty());
        let registry = Arc::new(Registry::default());
        let schema = schema(&registry);
        let fields = schema
            .value
            .clone()
            .object_fields("the ambra schema")
            .expect("an object");
        let events = fields
            .iter()
            .find(|(name, _)| name == "events")
            .expect("events")
            .1
            .clone()
            .array_items("events")
            .expect("an event list");
        for expected in ["collision", "pick", "pick_miss", "audio_ended"] {
            assert!(events.iter().any(|event| {
                event.clone().object_fields("an event").is_ok_and(|fields| {
                    fields.iter().any(|(name, value)| {
                        name == "name"
                            && value.clone().string_value("name").ok().as_deref() == Some(expected)
                    })
                })
            }));
        }
        let collision = events
            .iter()
            .find_map(|event| {
                let fields = event.clone().object_fields("an event").ok()?;
                let name = fields
                    .iter()
                    .find(|(name, _)| name == "name")
                    .and_then(|(_, value)| value.clone().string_value("name").ok())?;
                (name == "collision").then_some(fields)
            })
            .expect("the schema lists collision");
        let phases = collision
            .iter()
            .find(|(name, _)| name == "phases")
            .expect("collision declares its phases")
            .1
            .clone()
            .array_items("phases")
            .expect("phases list");
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].clone().string_value("phase").unwrap(), "fixed");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn runtime_project(name: &str) -> (std::path::PathBuf, World, Entity) {
        let root =
            std::env::temp_dir().join(format!("dome-ambra-runtime-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("scenes")).expect("the scenes folder opens");
        std::fs::create_dir_all(root.join("prefabs")).expect("the prefabs folder opens");
        std::fs::write(
            root.join("prefabs/unit.prefab.toml"),
            "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\n[[nodes]]\nid = \"unit\"\ntransform = { translation = [3.0, 0.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\n[[nodes]]\nid = \"gun\"\nparent = \"unit\"\ntransform = { translation = [0.0, 1.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\n",
        )
        .expect("the prefab writes");
        let text = "format = \"dome_scene\"\nmodels = []\nimages = []\nmeshes = []\nmaterials = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\n[[nodes]]\nid = \"camera\"\ntransform = { translation = [0.0, 0.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\ncamera = { vertical_fov = 60.0, near = 0.1, far = 100.0 }\n[[nodes]]\nid = \"template\"\ntransform = { translation = [1.0, 0.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\n[[nodes]]\nid = \"part\"\nparent = \"template\"\ntransform = { translation = [0.0, 2.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\n[[nodes]]\nid = \"slot\"\ntransform = { translation = [5.0, 0.0, 0.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }\n";
        let path = root.join("scenes/main.scene.toml");
        std::fs::write(&path, text).expect("the scene writes");
        let registry = Arc::new(Registry::default());
        let schema: Arc<dyn Schema> = registry.clone();
        let scene = Arc::new(Scene::load(&path, &root, schema).expect("the scene parses"));
        let mut world = World::new();
        let mut sync = SceneSync::new(Arc::clone(&registry));
        sync.sync(&scene, &mut world, &NoAssets, &Changed::none());
        let slot = sync.id("slot").expect("the slot node syncs");
        (root, world, slot)
    }

    #[test]
    fn scripts_instantiate_node_templates_into_parented_hierarchies() {
        let (root, mut world, _slot) = runtime_project("templates");
        let script_root = temp_scripts(
            "runtime-templates",
            "component Spawned {\n    count: int = 0,\n}\n\nglobal spawned: int = 0;\n\nboot {\n    let template = find(\"template\");\n    let first = instantiate(template);\n    set_position(first, vec3(1.0, 2.0, 3.0));\n    let second = instantiate(template);\n    set_parent(second, first);\n    add(first, Spawned { count: 2 });\n    spawned += 1;\n}\n\nsystem tick(held: write Spawned) {\n    held.count += 1;\n}\n\nschedule update {\n    tick,\n}\n",
        );
        let registry = Arc::new(Registry::default());
        let hosts = hosts_with(&registry);
        let module =
            ambra::compile_folder(&script_root, &hosts).expect("the runtime script checks");
        let mut scripts = Scripts::new(module, hosts);
        scripts.boot(&mut world).expect("the runtime script boots");
        let runtime = world
            .resource::<RuntimeNodes>()
            .expect("the runtime nodes register");
        assert_eq!(runtime.len(), 4);
        let first = runtime
            .id("template_1_template")
            .expect("the first template root spawns");
        let first_part = runtime
            .id("template_1_part")
            .expect("the first template child spawns");
        let second = runtime
            .id("template_2_template")
            .expect("the second template root spawns");
        let second_part = runtime
            .id("template_2_part")
            .expect("the second template child spawns");
        let node_map = world
            .resource::<NodeMap>()
            .expect("the world maps its scene nodes");
        assert_eq!(node_map.id("template_1_template"), Some(first));
        assert_eq!(node_map.id("template_1_part"), Some(first_part));
        assert_eq!(node_map.id("template_2_part"), Some(second_part));
        assert_eq!(
            world
                .get::<LocalTransform>(first)
                .expect("the first root holds a transform")
                .0
                .translation,
            Vec3::new(1.0, 2.0, 3.0)
        );
        assert_eq!(
            world
                .get::<Parent>(second)
                .expect("the second root parents to the first")
                .entity(),
            first
        );
        assert_eq!(
            world
                .get::<Parent>(first_part)
                .expect("the first child parents")
                .entity(),
            first
        );
        assert_eq!(
            world
                .get::<Parent>(second_part)
                .expect("the second child parents")
                .entity(),
            second
        );
        assert!(world.get::<Parent>(first).is_none());
        let attached = children(&world, first);
        assert_eq!(attached.len(), 2);
        assert!(attached.contains(&second));
        assert!(attached.contains(&first_part));
        scripts.update(&mut world).expect("the spawned system runs");
        let spawned_component = scripts
            .module()
            .components
            .iter()
            .position(|component| component.name == "Spawned")
            .expect("the script holds Spawned") as u16;
        let count = world
            .dynamic()
            .read_entity(first, spawned_component, 0)
            .expect("the first root holds the script component");
        assert_eq!(Value::from(count), Value::Int(3));
        let fresh = temp_scripts(
            "runtime-templates-reload",
            "component Spawned {\n    bonus: float = 1.5,\n    count: int = 0,\n}\n\nglobal spawned: int = 0;\n\nsystem tick(held: write Spawned) {\n    held.count += 2;\n    held.bonus += 1.0;\n}\n\nschedule update {\n    tick,\n}\n",
        );
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&fresh, &hosts).expect("the fresh script checks");
        scripts
            .replace(Scripts::new(module, hosts), &mut world)
            .expect("the fresh script migrates the runtime nodes");
        assert!(world.is_alive(first));
        assert!(world.is_alive(first_part));
        scripts.update(&mut world).expect("the fresh system runs");
        let spawned_component = scripts
            .module()
            .components
            .iter()
            .find(|component| component.name == "Spawned")
            .expect("the fresh script holds Spawned");
        let component_index = scripts
            .module()
            .components
            .iter()
            .position(|component| component.name == "Spawned")
            .expect("the fresh script holds Spawned") as u16;
        let field_index = |name: &str| {
            spawned_component
                .fields
                .iter()
                .position(|field| field.name == name)
                .unwrap_or_else(|| panic!("the fresh component holds {name}")) as u16
        };
        let count = world
            .dynamic()
            .read_entity(first, component_index, field_index("count"))
            .expect("the migrated count exists");
        let bonus = world
            .dynamic()
            .read_entity(first, component_index, field_index("bonus"))
            .expect("the migrated bonus exists");
        assert_eq!(Value::from(count), Value::Int(5));
        assert_eq!(Value::from(bonus), Value::Float(2.5));
        assert_eq!(scripts.globals()[0], Value::Int(1));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&script_root);
        let _ = std::fs::remove_dir_all(&fresh);
    }

    #[test]
    fn scripts_instantiate_prefabs_and_roll_back_faulted_instances() {
        let (root, mut world, slot) = runtime_project("prefabs");
        let script_root = temp_scripts(
            "runtime-prefab",
            "boot {\n    let unit = instantiate_prefab(\"prefabs/unit.prefab.toml\");\n    set_parent(unit, find(\"slot\"));\n}\n\nschedule update {\n}\n",
        );
        let registry = Arc::new(Registry::default());
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&script_root, &hosts).expect("the prefab script checks");
        let mut scripts = Scripts::new(module, hosts);
        scripts.boot(&mut world).expect("the prefab script boots");
        let runtime = world
            .resource::<RuntimeNodes>()
            .expect("the runtime nodes register");
        let unit_root = runtime
            .id("unit_prefab_1")
            .expect("the prefab container spawns");
        let unit = runtime
            .id("unit_prefab_1_unit")
            .expect("the prefab node spawns");
        let gun = runtime
            .id("unit_prefab_1_gun")
            .expect("the prefab child spawns");
        assert_eq!(
            world
                .get::<Parent>(unit_root)
                .expect("the prefab container parents to the slot")
                .entity(),
            slot
        );
        assert_eq!(
            world
                .get::<Parent>(unit)
                .expect("the prefab node parents to its container")
                .entity(),
            unit_root
        );
        assert_eq!(
            world
                .get::<Parent>(gun)
                .expect("the prefab child parents to its node")
                .entity(),
            unit
        );
        assert_eq!(
            world
                .get::<LocalTransform>(unit)
                .expect("the prefab node holds its transform")
                .0
                .translation,
            Vec3::new(3.0, 0.0, 0.0)
        );
        let fault = temp_scripts(
            "runtime-prefab-fault",
            "boot {\n    let unit = instantiate_prefab(\"prefabs/unit.prefab.toml\");\n    let zero = 0;\n    let bad = 1 / zero;\n}\n\nschedule update {\n}\n",
        );
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&fault, &hosts).expect("the fault script checks");
        let mut failing = Scripts::new(module, hosts);
        let before = world.len();
        let entries = world.resource::<RuntimeNodes>().unwrap().len();
        let trap = failing.boot(&mut world).expect_err("the boot faults");
        assert_eq!(trap.message(), "the int divides by zero");
        assert_eq!(
            world.len(),
            before,
            "the rollback despawns the instantiated nodes"
        );
        assert_eq!(
            world.resource::<RuntimeNodes>().unwrap().len(),
            entries,
            "the rollback restores the runtime node registry"
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&script_root);
        let _ = std::fs::remove_dir_all(&fault);
    }

    #[test]
    fn reset_reclaims_runtime_nodes_and_their_node_map_entries() {
        let (root, mut world, _slot) = runtime_project("reset-runtime");
        let script_root = temp_scripts(
            "reset-runtime-script",
            "boot {\n    let template = find(\"template\");\n    instantiate(template);\n}\n\nschedule update {\n}\n",
        );
        let registry = Arc::new(Registry::default());
        let hosts = hosts_with(&registry);
        let module = ambra::compile_folder(&script_root, &hosts).expect("the reset script checks");
        let mut scripts = Scripts::new(module, hosts);
        scripts.boot(&mut world).expect("the reset script boots");
        let spawned = world
            .resource::<RuntimeNodes>()
            .expect("the runtime nodes register")
            .len();
        assert_eq!(spawned, 2);
        let first = world
            .resource::<NodeMap>()
            .unwrap()
            .id("template_1_template")
            .expect("the runtime root joins the node map");
        let part = world
            .resource::<NodeMap>()
            .unwrap()
            .id("template_1_part")
            .expect("the runtime child joins the node map");
        ambra::reset(&mut world);
        assert!(!world.is_alive(first));
        assert!(!world.is_alive(part));
        assert!(
            world
                .resource::<RuntimeNodes>()
                .expect("the runtime nodes stay registered")
                .is_empty()
        );
        let node_map = world.resource::<NodeMap>().unwrap();
        assert!(node_map.id("template_1_template").is_none());
        assert!(node_map.id("template_1_part").is_none());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&script_root);
    }

    #[test]
    fn validation_reports_broken_script_files() {
        let root = temp_scripts("validate", "component Bad_Name {\n    speed: float,\n}\n");
        let error = validate(&root).expect_err("the broken script fails validation");
        assert!(
            error.contains("PascalCase") || error.contains("snake_case"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn observed_scripts_report_their_globals_and_schema_lists_hosts() {
        let root = temp_scripts(
            "observe",
            "global ticks: int = 2;\n\nsystem count() {\n    ticks += 1;\n}\n\nschedule update {\n    count,\n}\n",
        );
        let mut app = App::new();
        install(&mut app, &root).expect("the scripts install");
        let observed = app.observe();
        let fields = observed
            .clone()
            .object_fields("the observation")
            .expect("an object");
        let scripts = fields
            .iter()
            .find(|(name, _)| name == "scripts")
            .expect("the observation holds scripts")
            .1
            .clone();
        let entries = scripts.array_items("scripts").expect("scripts list");
        assert_eq!(entries.len(), 1);
        let globals = entries[0]
            .clone()
            .object_fields("a script")
            .expect("a script object")
            .into_iter()
            .find(|(name, _)| name == "globals")
            .expect("globals")
            .1
            .object_fields("globals")
            .expect("a globals object");
        assert_eq!(
            globals
                .iter()
                .find(|(name, _)| name == "ticks")
                .expect("ticks")
                .1
                .clone()
                .u64_value("ticks")
                .expect("a whole number"),
            2
        );
        let registry = Arc::new(Registry::default());
        let schema = schema(&registry);
        assert_eq!(schema.name, "ambra");
        let fields = schema
            .value
            .clone()
            .object_fields("the ambra schema")
            .expect("an object");
        let hosts = fields
            .iter()
            .find(|(name, _)| name == "hosts")
            .expect("hosts")
            .1
            .clone()
            .array_items("hosts")
            .expect("a host list");
        for expected in ["get_number", "set_vector", "key_down", "text_input"] {
            assert!(
                hosts.iter().any(|host| {
                    host.clone().object_fields("a host").is_ok_and(|fields| {
                        fields.iter().any(|(name, value)| {
                            name == "name"
                                && value.clone().string_value("name").ok().as_deref()
                                    == Some(expected)
                        })
                    })
                }),
                "{expected}"
            );
        }
        let kinds = fields
            .iter()
            .find(|(name, _)| name == "types")
            .expect("types")
            .1
            .clone()
            .array_items("types")
            .expect("a type list");
        for expected in ["list", "optional", "struct", "enum"] {
            assert!(
                kinds
                    .iter()
                    .any(|kind| { kind.clone().string_value("type").as_deref() == Ok(expected) })
            );
        }
        let syntax = fields
            .iter()
            .find(|(name, _)| name == "type_syntax")
            .expect("type syntax")
            .1
            .clone()
            .object_fields("type syntax")
            .expect("an object");
        for expected in ["list", "optional", "struct", "enum", "component"] {
            assert!(
                syntax.iter().any(|(name, _)| name == expected),
                "{expected}"
            );
        }
        let keywords = fields
            .iter()
            .find(|(name, _)| name == "keywords")
            .expect("keywords")
            .1
            .clone()
            .array_items("keywords")
            .expect("a keyword list");
        for expected in ["struct", "enum", "none"] {
            assert!(
                keywords.iter().any(|word| {
                    word.clone().string_value("keyword").as_deref() == Ok(expected)
                })
            );
        }
        let intrinsics = fields
            .iter()
            .find(|(name, _)| name == "intrinsics")
            .expect("intrinsics")
            .1
            .clone()
            .array_items("intrinsics")
            .expect("an intrinsic list");
        assert!(
            intrinsics
                .iter()
                .any(|word| { word.clone().string_value("intrinsic").as_deref() == Ok("unwrap") })
        );
        let full = registry.schema_with([schema]);
        dome_schema::validate_observation(&full, &observed)
            .expect("the observed scripts validate against the combined schema");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn observed_typed_script_globals_validate_against_the_schema() {
        let root = temp_scripts(
            "observe-types",
            "struct Point {\n    x: float = 1.0,\n    y: float = 2.0,\n}\n\nenum Mode {\n    Idle,\n    Moving,\n}\n\nglobal point: Point = Point {};\nglobal mode: Mode = Mode.Idle;\nglobal target: int? = none;\nglobal history: list<list<int>> = [[1]];\n\nsystem tick() {\n    target = 3;\n}\n\nschedule update {\n    tick,\n}\n",
        );
        let mut app = App::new();
        install(&mut app, &root).expect("the typed scripts install");
        let observed = app.observe();
        let registry = Arc::new(Registry::default());
        let full = registry.schema_with([schema(&registry)]);
        dome_schema::validate_observation(&full, &observed)
            .expect("the typed observed globals validate");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn observed_structured_component_fields_describe_their_types() {
        let root = temp_scripts(
            "observe-components",
            "struct Point {\n    x: float = 1.0,\n    y: float = 2.0,\n}\n\nenum Mode {\n    Idle,\n    Moving,\n}\n\ncomponent Actor {\n    point: Point = Point {},\n    mode: Mode = Mode.Idle,\n    target: int? = none,\n    rows: list<list<int>> = [[1]],\n}\n\nboot {\n    let actor = spawn();\n    add(actor, Actor {});\n}\n\nsystem tick(actor: write Actor) {\n    actor.point.x += 1.0;\n}\n\nschedule update {\n    tick,\n}\n",
        );
        let mut app = App::new();
        install(&mut app, &root).expect("the component scripts install");
        let observed = app.observe();
        let scripts = observed
            .clone()
            .object_fields("the observation")
            .expect("an observation object")
            .into_iter()
            .find(|(name, _)| name == "scripts")
            .expect("the observation holds scripts")
            .1
            .array_items("scripts")
            .expect("a script list");
        let entry = scripts[0]
            .clone()
            .object_fields("a script")
            .expect("a script object");
        let components = entry
            .iter()
            .find(|(name, _)| name == "components")
            .expect("the script describes its components")
            .1
            .clone()
            .object_fields("components")
            .expect("a component map");
        let actor = components
            .iter()
            .find(|(name, _)| name == "Actor")
            .expect("the script describes Actor")
            .1
            .clone()
            .object_fields("Actor")
            .expect("an actor component");
        let fields = actor
            .iter()
            .find(|(name, _)| name == "fields")
            .expect("the actor lists its field types")
            .1
            .clone()
            .object_fields("fields")
            .expect("a field map");
        let ty = |name: &str| {
            fields
                .iter()
                .find(|(field, _)| field == name)
                .unwrap_or_else(|| panic!("Actor holds {name}"))
                .1
                .clone()
                .string_value(name)
                .expect("a type name")
        };
        assert_eq!(ty("point"), "Point");
        assert_eq!(ty("mode"), "Mode");
        assert_eq!(ty("target"), "int?");
        assert_eq!(ty("rows"), "list<list<int>>");
        let structs = entry
            .iter()
            .find(|(name, _)| name == "structs")
            .expect("the script describes its structs")
            .1
            .clone()
            .object_fields("structs")
            .expect("a struct map");
        let point = structs
            .iter()
            .find(|(name, _)| name == "Point")
            .expect("the script describes Point")
            .1
            .clone()
            .object_fields("Point")
            .expect("a Point struct")
            .into_iter()
            .find(|(name, _)| name == "fields")
            .expect("Point lists its field types")
            .1
            .clone()
            .object_fields("fields")
            .expect("a field map");
        assert!(point.iter().any(|(name, value)| name == "x"
            && value.clone().string_value("x").as_deref() == Ok("float")));
        let registry = Arc::new(Registry::default());
        let full = registry.schema_with([schema(&registry)]);
        dome_schema::validate_observation(&full, &observed)
            .expect("the observed structured component fields validate");
        let _ = std::fs::remove_dir_all(&root);
    }
}

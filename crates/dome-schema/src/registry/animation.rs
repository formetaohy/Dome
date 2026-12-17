use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use crate::graph_library::GraphLibrary;
use crate::node::AnimationRef;
use dome_animation::{AnimationMachine, Parameter, apply};
use dome_ecs::{AuthoredTransform, Entity, LocalTransform, World, propagate_step};
use dome_scene::Changed;
use dome_scene::GraphId;
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, number};
use dome_scene::{
    ComponentField, ComponentSpec, FieldMetadata, FieldRange, FieldType, ObjectFields, Reach,
    ReferenceKind, RuntimeField,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static PARAMETER_KINDS: &[FieldType] = &[FieldType::Number, FieldType::Bool];
static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_text("state"),
    RuntimeField::writable_number("time", FieldRange::non_negative()),
    RuntimeField::writable_boolean("playing"),
    RuntimeField::writable_union("parameter.*", PARAMETER_KINDS),
];
static OBSERVED_FIELDS: &[&str] = &["state", "time", "playing", "parameters"];
static OBSERVED_DERIVED: &[FieldMetadata<'static>] = &[FieldMetadata {
    name: "parameters",
    kind: FieldType::Map(PARAMETER_KINDS),
    range: None,
    domain: None,
    references: &[],
    allow_empty: false,
}];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "animation",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("graph")
            .text()
            .reference(ReferenceKind::Graph),
        ComponentField::required("playing").boolean(),
        ComponentField::required("fade").number(FieldRange::non_negative()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: OBSERVED_DERIVED,
    observed_conditions: &[],
    reach: Reach::None,
};

component_access!(
    AnimationRef;
    "graph": |held: &AnimationRef| Some(Value::Text(String::from(held.graph.as_str()))) => Some(|held: &mut AnimationRef, axis, value| {
        held.graph = GraphId::write(&held.graph, axis, value, "the graph of the component")?;
        Ok(Effect::Structure)
    }),
    "playing": |held: &AnimationRef| Some(Value::Bool(held.playing)) => Some(|held: &mut AnimationRef, axis, value| {
        no_axis(axis, "the animation playback")?;
        held.playing = value.boolean()?;
        Ok(Effect::Value)
    }),
    "fade": |held: &AnimationRef| Some(Value::Number(held.fade)) => Some(|held: &mut AnimationRef, axis, value| {
        no_axis(axis, "the animation fade")?;
        held.fade = number(value, "the animation fade")?;
        Ok(Effect::Value)
    }),
    "state": |held: &AnimationRef| Some(Value::Text(String::from(held.state()))) => None,
    "time": |held: &AnimationRef| Some(Value::Number(held.time())) => None,
    "parameters": |_held: &AnimationRef| None => None,
);

impl SceneComponent for AnimationRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access
            .write_world()
            .declare_component_write::<AnimationMachine>()
            .declare_component_write::<LocalTransform>()
            .declare_component_write::<dome_ecs::WorldTransform>()
            .declare_component_write::<dome_ecs::EffectiveHidden>()
            .declare_component_write::<dome_ecs::PreviousTransform>()
            .read_component::<AuthoredTransform>()
            .read_component::<dome_ecs::Parent>()
            .read_component::<dome_ecs::Hidden>()
            .read_resource::<GraphLibrary>()
    }

    fn dynamic_read(&self, field: &str) -> Option<Value> {
        let name = field.strip_prefix("parameter.")?;
        self.parameters().get(name).map(|value| value_of(*value))
    }

    fn derived(&self, field: &str) -> Option<Toml> {
        (field == "parameters").then(|| {
            Toml::object(
                self.parameters()
                    .iter()
                    .map(|(name, value)| (name.as_str(), toml(*value))),
            )
        })
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        let (graph, origin) = {
            let library = world
                .resource::<GraphLibrary>()
                .expect("a scene installs the animation graphs its players read");
            (
                library.source(self.graph.as_str()),
                String::from(
                    library
                        .origin(self.graph.as_str())
                        .expect("an animation graph keeps the id it names"),
                ),
            )
        };
        let mut machine = match world
            .get::<AnimationMachine>(entity)
            .filter(|held| held.graph().name() == origin)
        {
            Some(held) => {
                let mut held = held.clone();
                held.rebase(graph);
                held
            }
            None => AnimationMachine::new(graph, self.playing, self.fade),
        };
        machine.set_playing(self.playing);
        machine.set_fade(self.fade);
        world.insert(entity, machine);
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        self.graph
            .validate(scene, &format!("the animation of node {node}"))
    }

    fn create(scene: &Scene) -> Result<Self, String> {
        let graph = scene
            .graphs()
            .first()
            .ok_or_else(|| String::from("the scene holds no animation graph to play"))?;
        Ok(Self::new(
            graph.id.as_str(),
            true,
            AnimationRef::DEFAULT_FADE,
        ))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let graph = GraphId::new(fields.take_reference("graph")?);
        let playing = fields.take_bool("playing")?;
        let fade = fields.take_number("fade")?;
        fields.done()?;
        Ok(Self::new(graph, playing, fade))
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        let machine = world.get::<AnimationMachine>(entity)?;
        Some(
            Self::new(machine.graph().name(), machine.playing(), machine.fade()).with_runtime(
                machine.state().id(),
                machine.time(),
                machine
                    .parameters()
                    .map(|(name, value)| (String::from(name), value))
                    .collect(),
            ),
        )
    }

    fn remove(world: &mut World, entity: Entity) {
        let Some(machine) = world.remove::<AnimationMachine>(entity) else {
            return;
        };
        for target in machine.posed() {
            let Some(authored) = world.get::<AuthoredTransform>(*target) else {
                continue;
            };
            let held = LocalTransform(authored.0);
            if world.get::<LocalTransform>(*target) != Some(&held) {
                world.insert(*target, held);
            }
        }
        propagate_step(world);
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        kind == ReferenceKind::Graph && self.graph.as_str() == id
    }

    fn binds<'a>(&'a self, scene: &'a Scene) -> Vec<&'a str> {
        let Some(graph) = scene.graph(self.graph.as_str()) else {
            return Vec::new();
        };
        let mut held = Vec::new();
        for state in graph.asset.states() {
            if let Some(animation) = scene.animation(state.clip().as_str()) {
                held.extend(
                    animation
                        .asset
                        .targets()
                        .iter()
                        .map(|target| target.as_str()),
                );
            }
        }
        held
    }

    fn stale(&self, changed: &Changed) -> bool {
        changed.holds(ReferenceKind::Graph) || changed.holds(ReferenceKind::Animation)
    }

    fn refresh(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        let (graph, origin) = {
            let library = world
                .resource::<GraphLibrary>()
                .expect("a scene installs the animation graphs its players read");
            (
                library.source(self.graph.as_str()),
                String::from(
                    library
                        .origin(self.graph.as_str())
                        .expect("an animation graph keeps the id it names"),
                ),
            )
        };
        match world
            .get::<AnimationMachine>(entity)
            .filter(|held| held.graph().name() == origin)
        {
            Some(held) => {
                let mut machine = held.clone();
                machine.rebase(graph);
                world.insert(entity, machine);
            }
            None => self.install(scene, node, world, entity, assets),
        }
    }

    fn remap(&mut self, prefix: &str) {
        self.graph = GraphId::new(format!("{prefix}{}", self.graph.as_str()));
    }

    fn remap_runtime(&mut self, prefix: &str, _nodes: &std::collections::BTreeSet<String>) {
        self.graph = GraphId::new(format!("{prefix}{}", self.graph.as_str()));
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut machine = world
            .get::<AnimationMachine>(entity)
            .cloned()
            .ok_or_else(|| format!("the runtime node {} plays no animation", entity.index()))?;
        let mut seek = false;
        if let Some(name) = field.strip_prefix("parameter.") {
            no_axis(axis, "the animation parameter")?;
            machine.set_parameter(
                name,
                parameter(value, &format!("the animation parameter {name}"))?,
            )?;
        } else {
            match field {
                "state" => {
                    no_axis(axis, "the animation state")?;
                    let state = value.text()?;
                    machine.set_state(state)?;
                    seek = true;
                }
                "time" => {
                    no_axis(axis, "the animation time")?;
                    machine.set_time(number(value, "the animation time")?);
                    seek = true;
                }
                "playing" => {
                    no_axis(axis, "the animation playback")?;
                    machine.set_playing(value.boolean()?);
                }
                _ => return Err(format!("the runtime animation holds no property {field}")),
            }
        }
        if seek {
            apply(world, &mut machine);
            propagate_step(world);
        }
        world.insert(entity, machine);
        Ok(())
    }
}

fn parameter(value: &Value, what: &str) -> Result<Parameter, String> {
    match value {
        Value::Number(value) => Ok(Parameter::Number(*value)),
        Value::Bool(value) => Ok(Parameter::Boolean(*value)),
        other => Err(format!("{what} reads a value from a {}", other.kind())),
    }
}

fn value_of(value: Parameter) -> Value {
    match value {
        Parameter::Number(value) => Value::Number(value),
        Parameter::Boolean(value) => Value::Bool(value),
    }
}

fn toml(value: Parameter) -> Toml {
    match value {
        Parameter::Number(value) => Toml::from(value),
        Parameter::Boolean(value) => Toml::boolean(value),
    }
}

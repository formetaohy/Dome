use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_audio::AudioBus as Held;
use dome_ecs::{Entity, World};
use dome_scene::AudioBusId;
use dome_scene::FieldDefault;
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, number};
use dome_scene::{
    ComponentField, ComponentSpec, FieldRange, ObjectFields, Reach, ReferenceKind, RuntimeField,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_number("gain_db", FieldRange::between(-60.0, 12.0)),
    RuntimeField::writable_boolean("mute"),
    RuntimeField::writable_number("send_db", FieldRange::between(-60.0, 0.0)),
];
static OBSERVED_FIELDS: &[&str] = &["parent", "send", "gain_db", "mute", "send_db"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "audio_bus",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::default("parent", FieldDefault::Text(""))
            .text()
            .reference(ReferenceKind::AudioBus)
            .allow_empty(),
        ComponentField::default("send", FieldDefault::Text(""))
            .text()
            .reference(ReferenceKind::AudioBus)
            .allow_empty(),
        ComponentField::required("gain_db").number(FieldRange::between(-60.0, 12.0)),
        ComponentField::required("mute").boolean(),
        ComponentField::required("send_db").number(FieldRange::between(-60.0, 0.0)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::None,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioBusRef {
    pub parent: Option<AudioBusId>,
    pub send: Option<AudioBusId>,
    pub gain_db: f32,
    pub mute: bool,
    pub send_db: f32,
}

impl AudioBusRef {
    fn of(bus: &Held) -> Self {
        Self {
            parent: bus.parent().map(AudioBusId::new),
            send: bus.send().map(AudioBusId::new),
            gain_db: bus.gain_db(),
            mute: bus.mute(),
            send_db: bus.send_db(),
        }
    }
}

component_access!(
    AudioBusRef;
    "parent": |held: &AudioBusRef| Some(Value::Text(held.parent.as_ref().map_or(String::new(), |parent| parent.as_str().to_owned()))) => Some(|held: &mut AudioBusRef, axis, value| {
        no_axis(axis, "the audio bus parent")?;
        let id = value.text()?;
        held.parent = optional(id, "the audio bus parent")?;
        Ok(Effect::Structure)
    }),
    "send": |held: &AudioBusRef| Some(Value::Text(held.send.as_ref().map_or(String::new(), |send| send.as_str().to_owned()))) => Some(|held: &mut AudioBusRef, axis, value| {
        no_axis(axis, "the audio bus send")?;
        let id = value.text()?;
        held.send = optional(id, "the audio bus send")?;
        Ok(Effect::Structure)
    }),
    "gain_db": |held: &AudioBusRef| Some(Value::Number(held.gain_db)) => Some(|held: &mut AudioBusRef, axis, value| {
        no_axis(axis, "the audio bus gain")?;
        held.gain_db = number(value, "the audio bus gain")?;
        Ok(Effect::Value)
    }),
    "mute": |held: &AudioBusRef| Some(Value::Bool(held.mute)) => Some(|held: &mut AudioBusRef, axis, value| {
        no_axis(axis, "the audio bus mute")?;
        held.mute = value.boolean()?;
        Ok(Effect::Value)
    }),
    "send_db": |held: &AudioBusRef| Some(Value::Number(held.send_db)) => Some(|held: &mut AudioBusRef, axis, value| {
        no_axis(axis, "the audio bus send")?;
        held.send_db = number(value, "the audio bus send")?;
        Ok(Effect::Value)
    }),
);

impl SceneComponent for AudioBusRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<Held>()
    }

    fn install(
        &self,
        _scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        world.insert(
            entity,
            Held::new(
                node,
                self.parent
                    .as_ref()
                    .map(|parent| parent.as_str().to_owned()),
                self.send.as_ref().map(|send| send.as_str().to_owned()),
                self.gain_db,
                self.mute,
                self.send_db,
            ),
        );
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        for (kind, held) in [("parent", &self.parent), ("send", &self.send)] {
            let Some(held) = held else {
                continue;
            };
            held.validate(scene, &format!("the {kind} of audio bus {node}"))?;
            if held.as_str() == node {
                return Err(format!("the audio bus {node} {kind}s to itself"));
            }
        }
        Ok(())
    }

    fn create(scene: &Scene) -> Result<Self, String> {
        Ok(Self {
            parent: scene
                .asset_ids(ReferenceKind::AudioBus)
                .first()
                .map(|bus| AudioBusId::new(*bus)),
            ..Self::default()
        })
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let parent = fields
            .take_optional_reference("parent")?
            .map(AudioBusId::new);
        let send = fields.take_optional_reference("send")?.map(AudioBusId::new);
        let gain_db = fields.take_number("gain_db")?;
        let mute = fields.take_bool("mute")?;
        let send_db = fields.take_number("send_db")?;
        fields.done()?;
        Ok(Self {
            parent,
            send,
            gain_db,
            mute,
            send_db,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Held>(entity).map(Self::of)
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Held>(entity);
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        kind == ReferenceKind::AudioBus
            && [self.parent.as_ref(), self.send.as_ref()]
                .into_iter()
                .flatten()
                .any(|held| held.as_str() == id)
    }

    fn remap(&mut self, prefix: &str) {
        self.parent = self
            .parent
            .as_ref()
            .map(|parent| AudioBusId::new(format!("{prefix}{parent}")));
        self.send = self
            .send
            .as_ref()
            .map(|send| AudioBusId::new(format!("{prefix}{send}")));
    }

    fn remap_runtime(&mut self, prefix: &str, nodes: &std::collections::BTreeSet<String>) {
        if let Some(parent) = &self.parent
            && nodes.contains(parent.as_str())
        {
            self.parent = Some(AudioBusId::new(format!("{prefix}{parent}")));
        }
        if let Some(send) = &self.send
            && nodes.contains(send.as_str())
        {
            self.send = Some(AudioBusId::new(format!("{prefix}{send}")));
        }
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut bus = world
            .get::<Held>(entity)
            .cloned()
            .ok_or_else(|| format!("the runtime node {} holds no audio bus", entity.index(),))?;
        match field {
            "gain_db" => {
                no_axis(axis, "the audio bus gain")?;
                bus.set_gain_db(number(value, "the audio bus gain")?);
            }
            "mute" => {
                no_axis(axis, "the audio bus mute")?;
                bus.set_mute(value.boolean()?);
            }
            "send_db" => {
                no_axis(axis, "the audio bus send")?;
                bus.set_send_db(number(value, "the audio bus send")?);
            }
            _ => {
                return Err(format!("the runtime audio bus holds no property {field}",));
            }
        }
        world.insert(entity, bus);
        Ok(())
    }
}

pub(super) fn require_bus(scene: &Scene, node: &str, what: &str) -> Result<(), String> {
    let index = scene
        .node_index(node)
        .ok_or_else(|| format!("the scene holds no node {node}"))?;
    if !scene.nodes()[index].has_component(SPEC.name) {
        return Err(format!(
            "the {what} of node {node} sits on a node of no audio bus",
        ));
    }
    Ok(())
}

fn optional(id: &str, what: &str) -> Result<Option<AudioBusId>, String> {
    if id.is_empty() {
        return Ok(None);
    }
    if !dome_scene::valid_id(id) {
        return Err(format!("{what} holds the id {id}"));
    }
    Ok(Some(AudioBusId::new(id)))
}

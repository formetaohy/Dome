use super::audio_bus::require_bus;
use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_audio::{AudioFilter as Held, FilterKind};
use dome_ecs::{Entity, World};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number};
use dome_scene::{
    ComponentField, ComponentSpec, EnumDomain, FieldRange, ObjectFields, Reach, RuntimeField,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_boolean("enabled"),
    RuntimeField::writable_text("kind").domain("audio_filter_kind"),
    RuntimeField::writable_number("frequency", FieldRange::between(20.0, 20_000.0)),
    RuntimeField::writable_number("q", FieldRange::between(0.1, 10.0)),
    RuntimeField::writable_number("gain_db", FieldRange::between(-24.0, 24.0)),
];
static OBSERVED_FIELDS: &[&str] = &["enabled", "kind", "frequency", "q", "gain_db"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "audio_filter",
    required: false,
    objects: &[],
    domains: &[EnumDomain {
        name: "audio_filter_kind",
        values: dome_audio::FilterKind::NAMES,
    }],
    fields: &[
        ComponentField::required("enabled").boolean(),
        ComponentField::required("kind")
            .text()
            .domain("audio_filter_kind"),
        ComponentField::required("frequency").number(FieldRange::between(20.0, 20_000.0)),
        ComponentField::required("q").number(FieldRange::between(0.1, 10.0)),
        ComponentField::required("gain_db").number(FieldRange::between(-24.0, 24.0)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::None,
};

#[derive(Clone, Debug, PartialEq)]
pub struct AudioFilterRef {
    pub enabled: bool,
    pub kind: FilterKind,
    pub frequency: f32,
    pub q: f32,
    pub gain_db: f32,
}

impl Default for AudioFilterRef {
    fn default() -> Self {
        let filter = Held::default();
        Self {
            enabled: filter.enabled(),
            kind: filter.kind(),
            frequency: filter.frequency(),
            q: filter.q(),
            gain_db: filter.gain_db(),
        }
    }
}

impl AudioFilterRef {
    fn of(filter: &Held) -> Self {
        Self {
            enabled: filter.enabled(),
            kind: filter.kind(),
            frequency: filter.frequency(),
            q: filter.q(),
            gain_db: filter.gain_db(),
        }
    }
}

component_access!(
    AudioFilterRef;
    "enabled": |held: &AudioFilterRef| Some(Value::Bool(held.enabled)) => Some(|held: &mut AudioFilterRef, axis, value| {
        no_axis(axis, "the audio filter enabled")?;
        held.enabled = value.boolean()?;
        Ok(Effect::Value)
    }),
    "kind": |held: &AudioFilterRef| Some(Value::Text(String::from(held.kind.name()))) => Some(|held: &mut AudioFilterRef, axis, value| {
        no_axis(axis, "the audio filter kind")?;
        let name = value.text()?;
        held.kind = FilterKind::of(name).ok_or_else(|| format!("the audio filter holds {name}"))?;
        Ok(Effect::Value)
    }),
    "frequency": |held: &AudioFilterRef| Some(Value::Number(held.frequency)) => Some(|held: &mut AudioFilterRef, axis, value| {
        no_axis(axis, "the audio filter frequency")?;
        held.frequency = number(value, "the audio filter frequency")?;
        Ok(Effect::Value)
    }),
    "q": |held: &AudioFilterRef| Some(Value::Number(held.q)) => Some(|held: &mut AudioFilterRef, axis, value| {
        no_axis(axis, "the audio filter q")?;
        held.q = number(value, "the audio filter q")?;
        Ok(Effect::Value)
    }),
    "gain_db": |held: &AudioFilterRef| Some(Value::Number(held.gain_db)) => Some(|held: &mut AudioFilterRef, axis, value| {
        no_axis(axis, "the audio filter gain")?;
        held.gain_db = number(value, "the audio filter gain")?;
        Ok(Effect::Value)
    }),
);

impl SceneComponent for AudioFilterRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<Held>()
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        world.insert(
            entity,
            Held::new(
                self.enabled,
                self.kind,
                self.frequency,
                self.q,
                self.gain_db,
            ),
        );
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        require_bus(scene, node, "audio filter")
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::default())
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let enabled = fields.take_bool("enabled")?;
        let kind = fields.take_enum("kind", FilterKind::of)?;
        let frequency = fields.take_number("frequency")?;
        let q = fields.take_number("q")?;
        let gain_db = fields.take_number("gain_db")?;
        fields.done()?;
        Ok(Self {
            enabled,
            kind,
            frequency,
            q,
            gain_db,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Held>(entity).map(Self::of)
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Held>(entity);
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut filter = world
            .get::<Held>(entity)
            .copied()
            .ok_or_else(|| format!("the runtime node {} holds no audio filter", entity.index(),))?;
        match field {
            "enabled" => {
                no_axis(axis, "the audio filter enabled")?;
                filter.set_enabled(value.boolean()?);
            }
            "kind" => {
                no_axis(axis, "the audio filter kind")?;
                let name = value.text()?;
                filter.set_kind(
                    FilterKind::of(name).ok_or_else(|| format!("the audio filter holds {name}"))?,
                );
            }
            "frequency" => {
                no_axis(axis, "the audio filter frequency")?;
                filter.set_frequency(number(value, "the audio filter frequency")?);
            }
            "q" => {
                no_axis(axis, "the audio filter q")?;
                filter.set_q(number(value, "the audio filter q")?);
            }
            "gain_db" => {
                no_axis(axis, "the audio filter gain")?;
                filter.set_gain_db(number(value, "the audio filter gain")?);
            }
            _ => {
                return Err(format!(
                    "the runtime audio filter holds no property {field}",
                ));
            }
        }
        world.insert(entity, filter);
        Ok(())
    }
}

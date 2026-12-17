use super::audio_bus::require_bus;
use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_audio::AudioCompressor as Held;
use dome_ecs::{Entity, World};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number};
use dome_scene::{ComponentField, ComponentSpec, FieldRange, ObjectFields, Reach, RuntimeField};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_boolean("enabled"),
    RuntimeField::writable_number("threshold_db", FieldRange::between(-60.0, 0.0)),
    RuntimeField::writable_number("ratio", FieldRange::between(1.0, 20.0)),
    RuntimeField::writable_number("attack_ms", FieldRange::between(0.1, 1_000.0)),
    RuntimeField::writable_number("release_ms", FieldRange::between(1.0, 5_000.0)),
    RuntimeField::writable_number("makeup_db", FieldRange::between(0.0, 24.0)),
];
static OBSERVED_FIELDS: &[&str] = &[
    "enabled",
    "threshold_db",
    "ratio",
    "attack_ms",
    "release_ms",
    "makeup_db",
];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "audio_compressor",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("enabled").boolean(),
        ComponentField::required("threshold_db").number(FieldRange::between(-60.0, 0.0)),
        ComponentField::required("ratio").number(FieldRange::between(1.0, 20.0)),
        ComponentField::required("attack_ms").number(FieldRange::between(0.1, 1_000.0)),
        ComponentField::required("release_ms").number(FieldRange::between(1.0, 5_000.0)),
        ComponentField::required("makeup_db").number(FieldRange::between(0.0, 24.0)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::None,
};

#[derive(Clone, Debug, PartialEq)]
pub struct AudioCompressorRef {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

impl Default for AudioCompressorRef {
    fn default() -> Self {
        let compressor = Held::default();
        Self::of(&compressor)
    }
}

impl AudioCompressorRef {
    fn of(compressor: &Held) -> Self {
        Self {
            enabled: compressor.enabled(),
            threshold_db: compressor.threshold_db(),
            ratio: compressor.ratio(),
            attack_ms: compressor.attack_ms(),
            release_ms: compressor.release_ms(),
            makeup_db: compressor.makeup_db(),
        }
    }
}

component_access!(
    AudioCompressorRef;
    "enabled": |held: &AudioCompressorRef| Some(Value::Bool(held.enabled)) => Some(|held: &mut AudioCompressorRef, axis, value| {
        no_axis(axis, "the audio compressor enabled")?;
        held.enabled = value.boolean()?;
        Ok(Effect::Value)
    }),
    "threshold_db": |held: &AudioCompressorRef| Some(Value::Number(held.threshold_db)) => Some(|held: &mut AudioCompressorRef, axis, value| {
        no_axis(axis, "the audio compressor threshold")?;
        held.threshold_db = number(value, "the audio compressor threshold")?;
        Ok(Effect::Value)
    }),
    "ratio": |held: &AudioCompressorRef| Some(Value::Number(held.ratio)) => Some(|held: &mut AudioCompressorRef, axis, value| {
        no_axis(axis, "the audio compressor ratio")?;
        held.ratio = number(value, "the audio compressor ratio")?;
        Ok(Effect::Value)
    }),
    "attack_ms": |held: &AudioCompressorRef| Some(Value::Number(held.attack_ms)) => Some(|held: &mut AudioCompressorRef, axis, value| {
        no_axis(axis, "the audio compressor attack")?;
        held.attack_ms = number(value, "the audio compressor attack")?;
        Ok(Effect::Value)
    }),
    "release_ms": |held: &AudioCompressorRef| Some(Value::Number(held.release_ms)) => Some(|held: &mut AudioCompressorRef, axis, value| {
        no_axis(axis, "the audio compressor release")?;
        held.release_ms = number(value, "the audio compressor release")?;
        Ok(Effect::Value)
    }),
    "makeup_db": |held: &AudioCompressorRef| Some(Value::Number(held.makeup_db)) => Some(|held: &mut AudioCompressorRef, axis, value| {
        no_axis(axis, "the audio compressor makeup")?;
        held.makeup_db = number(value, "the audio compressor makeup")?;
        Ok(Effect::Value)
    }),
);

impl SceneComponent for AudioCompressorRef {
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
                self.threshold_db,
                self.ratio,
                self.attack_ms,
                self.release_ms,
                self.makeup_db,
            ),
        );
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        require_bus(scene, node, "audio compressor")
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::default())
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let enabled = fields.take_bool("enabled")?;
        let threshold_db = fields.take_number("threshold_db")?;
        let ratio = fields.take_number("ratio")?;
        let attack_ms = fields.take_number("attack_ms")?;
        let release_ms = fields.take_number("release_ms")?;
        let makeup_db = fields.take_number("makeup_db")?;
        fields.done()?;
        Ok(Self {
            enabled,
            threshold_db,
            ratio,
            attack_ms,
            release_ms,
            makeup_db,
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
        let mut compressor = world.get::<Held>(entity).copied().ok_or_else(|| {
            format!(
                "the runtime node {} holds no audio compressor",
                entity.index(),
            )
        })?;
        match field {
            "enabled" => {
                no_axis(axis, "the audio compressor enabled")?;
                compressor.set_enabled(value.boolean()?);
            }
            "threshold_db" => {
                no_axis(axis, "the audio compressor threshold")?;
                compressor.set_threshold_db(number(value, "the audio compressor threshold")?);
            }
            "ratio" => {
                no_axis(axis, "the audio compressor ratio")?;
                compressor.set_ratio(number(value, "the audio compressor ratio")?);
            }
            "attack_ms" => {
                no_axis(axis, "the audio compressor attack")?;
                compressor.set_attack_ms(number(value, "the audio compressor attack")?);
            }
            "release_ms" => {
                no_axis(axis, "the audio compressor release")?;
                compressor.set_release_ms(number(value, "the audio compressor release")?);
            }
            "makeup_db" => {
                no_axis(axis, "the audio compressor makeup")?;
                compressor.set_makeup_db(number(value, "the audio compressor makeup")?);
            }
            _ => {
                return Err(format!(
                    "the runtime audio compressor holds no property {field}",
                ));
            }
        }
        world.insert(entity, compressor);
        Ok(())
    }
}

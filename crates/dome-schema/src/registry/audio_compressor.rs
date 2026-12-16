use super::audio_bus::require_bus;
use crate::assets::Assets;
use crate::component::SceneComponent;
use dome_audio::AudioCompressor as Held;
use dome_ecs::{Entity, World};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number};
use dome_scene::{ComponentField, ComponentFields, ComponentSpec, FieldRange, Reach, RuntimeField};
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

impl SceneComponent for AudioCompressorRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "enabled" => Value::Bool(self.enabled),
            "threshold_db" => Value::Number(self.threshold_db),
            "ratio" => Value::Number(self.ratio),
            "attack_ms" => Value::Number(self.attack_ms),
            "release_ms" => Value::Number(self.release_ms),
            "makeup_db" => Value::Number(self.makeup_db),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        match field {
            "enabled" => {
                no_axis(axis, "the audio compressor enabled")?;
                self.enabled = value.boolean()?;
            }
            "threshold_db" => {
                no_axis(axis, "the audio compressor threshold")?;
                self.threshold_db = number(value, "the audio compressor threshold")?;
            }
            "ratio" => {
                no_axis(axis, "the audio compressor ratio")?;
                self.ratio = number(value, "the audio compressor ratio")?;
            }
            "attack_ms" => {
                no_axis(axis, "the audio compressor attack")?;
                self.attack_ms = number(value, "the audio compressor attack")?;
            }
            "release_ms" => {
                no_axis(axis, "the audio compressor release")?;
                self.release_ms = number(value, "the audio compressor release")?;
            }
            "makeup_db" => {
                no_axis(axis, "the audio compressor makeup")?;
                self.makeup_db = number(value, "the audio compressor makeup")?;
            }
            _ => return Err(format!("the audio compressor holds no property {field}")),
        }
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("enabled", Toml::boolean(self.enabled)),
            ("threshold_db", Toml::from(self.threshold_db)),
            ("ratio", Toml::from(self.ratio)),
            ("attack_ms", Toml::from(self.attack_ms)),
            ("release_ms", Toml::from(self.release_ms)),
            ("makeup_db", Toml::from(self.makeup_db)),
        ])
    }

    fn observed(&self) -> Toml {
        self.authored()
    }

    fn runtime(&self) -> Toml {
        self.authored()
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
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let enabled = fields
            .take("enabled")?
            .boolean_value(&format!("the enabled state of {what}"))?;
        let threshold_db = fields
            .take("threshold_db")?
            .f32_value(&format!("the threshold of {what}"))?;
        let ratio = fields
            .take("ratio")?
            .f32_value(&format!("the ratio of {what}"))?;
        let attack_ms = fields
            .take("attack_ms")?
            .f32_value(&format!("the attack of {what}"))?;
        let release_ms = fields
            .take("release_ms")?
            .f32_value(&format!("the release of {what}"))?;
        let makeup_db = fields
            .take("makeup_db")?
            .f32_value(&format!("the makeup of {what}"))?;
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

use crate::assets::Assets;
use crate::component::SceneComponent;
use crate::environment::EnvironmentRef;
use dome_ecs::{Entity, World};
use dome_render::Environment;
use dome_scene::EnvironmentId;
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, number, vector_toml, with_axis};
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldDefault, FieldRange, Reach, ReferenceKind,
    RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_number("intensity", FieldRange::positive()),
    RuntimeField::writable_boolean("sky"),
    RuntimeField::writable_boolean("local"),
    RuntimeField::writable_number("blend", FieldRange::positive()),
    RuntimeField::writable_number("fog_density", FieldRange::non_negative()),
    RuntimeField::writable_number("fog_height", FieldRange::finite()),
    RuntimeField::writable_number("fog_scale", FieldRange::positive()),
    RuntimeField::writable_vector("fog_color", FieldRange::non_negative(), VectorSize::Three),
    RuntimeField::writable_number("fog_volume", FieldRange::non_negative()),
];
static OBSERVED_FIELDS: &[&str] = &[
    "environment",
    "intensity",
    "sky",
    "local",
    "blend",
    "fog_density",
    "fog_height",
    "fog_scale",
    "fog_color",
    "fog_volume",
];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "environment",
    required: false,
    fields: &[
        ComponentField::required("environment")
            .text()
            .reference(ReferenceKind::Environment),
        ComponentField::required("intensity").number(FieldRange::positive()),
        ComponentField::required("sky").boolean(),
        ComponentField::required("local").boolean(),
        ComponentField::required("blend").number(FieldRange::positive()),
        ComponentField::default("fog_density", FieldDefault::Number(0.0))
            .number(FieldRange::non_negative()),
        ComponentField::default("fog_height", FieldDefault::Number(0.0))
            .number(FieldRange::finite()),
        ComponentField::default("fog_scale", FieldDefault::Number(4.0))
            .number(FieldRange::positive()),
        ComponentField::default("fog_color", FieldDefault::Numbers(&[0.45, 0.5, 0.55]))
            .vector(FieldRange::non_negative(), VectorSize::Three),
        ComponentField::default("fog_volume", FieldDefault::Number(0.0))
            .number(FieldRange::non_negative()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: &[],
    reach: Reach::World,
};

impl SceneComponent for EnvironmentRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "environment" => Value::Text(String::from(self.environment.as_str())),
            "intensity" => Value::Number(self.intensity),
            "sky" => Value::Bool(self.sky),
            "local" => Value::Bool(self.local),
            "blend" => Value::Number(self.blend),
            "fog_density" => Value::Number(self.fog_density),
            "fog_height" => Value::Number(self.fog_height),
            "fog_scale" => Value::Number(self.fog_scale),
            "fog_color" => Value::Vector(self.fog_color),
            "fog_volume" => Value::Number(self.fog_volume),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        let what = "the environment";
        match field {
            "environment" => {
                self.environment =
                    EnvironmentId::write(&self.environment, axis, value, "the environment")?;
                Ok(Effect::Structure)
            }
            "intensity" => {
                no_axis(axis, "the environment intensity")?;
                let intensity = value.number()?;
                SPEC.check_number("intensity", intensity, what)?;
                self.intensity = intensity;
                Ok(Effect::Value)
            }
            "sky" => {
                no_axis(axis, "the environment sky")?;
                self.sky = value.boolean()?;
                Ok(Effect::Value)
            }
            "local" => {
                no_axis(axis, "the environment local")?;
                self.local = value.boolean()?;
                Ok(Effect::Value)
            }
            "blend" => {
                no_axis(axis, "the environment blend")?;
                let blend = value.number()?;
                SPEC.check_number("blend", blend, what)?;
                self.blend = blend;
                Ok(Effect::Value)
            }
            "fog_density" => {
                no_axis(axis, "the environment fog density")?;
                let density = number(value, "the environment fog density")?;
                SPEC.check_number("fog_density", density, what)?;
                self.fog_density = density;
                Ok(Effect::Value)
            }
            "fog_height" => {
                no_axis(axis, "the environment fog height")?;
                let height = number(value, "the environment fog height")?;
                SPEC.check_number("fog_height", height, what)?;
                self.fog_height = height;
                Ok(Effect::Value)
            }
            "fog_scale" => {
                no_axis(axis, "the environment fog scale")?;
                let scale = number(value, "the environment fog scale")?;
                SPEC.check_number("fog_scale", scale, what)?;
                self.fog_scale = scale;
                Ok(Effect::Value)
            }
            "fog_color" => {
                let color = with_axis(self.fog_color, axis, value, "the environment fog color")?;
                SPEC.check_vector("fog_color", color, what)?;
                self.fog_color = color;
                Ok(Effect::Value)
            }
            "fog_volume" => {
                no_axis(axis, "the environment volumetric fog density")?;
                let density = number(value, "the environment volumetric fog density")?;
                SPEC.check_number("fog_volume", density, what)?;
                self.fog_volume = density;
                Ok(Effect::Value)
            }
            _ => Err(format!("the environment holds no property {field}")),
        }
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("environment", Toml::string(self.environment.as_str())),
            ("intensity", Toml::from(self.intensity)),
            ("sky", Toml::boolean(self.sky)),
            ("local", Toml::boolean(self.local)),
            ("blend", Toml::from(self.blend)),
            ("fog_density", Toml::from(self.fog_density)),
            ("fog_height", Toml::from(self.fog_height)),
            ("fog_scale", Toml::from(self.fog_scale)),
            ("fog_color", vector_toml(self.fog_color.to_array())),
            ("fog_volume", Toml::from(self.fog_volume)),
        ])
    }

    fn observed(&self) -> Toml {
        self.authored()
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        let environment = assets.environment(self.environment.as_str());
        let intensity = environment.intensity * self.intensity;
        let environment = environment.lit(intensity, self.sky).fog(
            self.fog_density,
            self.fog_height,
            self.fog_scale,
            self.fog_color,
            self.fog_volume,
        );
        world.insert(entity, environment);
        if let Some(probe) = assets.capture(self.environment.as_str()) {
            world.insert(entity, probe);
        }
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        let what = format!("the environment of node {node}");
        self.environment.validate(scene, &what)?;
        if self.local {
            return Err(format!(
                "the environment of node {node} is local, but local probes are replaced by the probe grid"
            ));
        }
        for (field, value) in [
            ("intensity", self.intensity),
            ("blend", self.blend),
            ("fog_density", self.fog_density),
            ("fog_height", self.fog_height),
            ("fog_scale", self.fog_scale),
            ("fog_volume", self.fog_volume),
        ] {
            SPEC.check_number(field, value, &what)?;
        }
        SPEC.check_vector("fog_color", self.fog_color, &what)?;
        Ok(())
    }

    fn create(scene: &Scene) -> Result<Self, String> {
        let environment = EnvironmentId::new(
            scene
                .environments()
                .first()
                .ok_or_else(|| String::from("the scene holds no environment to light with"))?
                .id
                .as_str(),
        );
        Ok(Self::new(environment))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let environment = EnvironmentId::parse(
            fields.take("environment")?,
            &format!("the environment of {what}"),
        )?;
        let intensity = fields
            .take("intensity")?
            .f32_value(&format!("the intensity of {what}"))?;
        let sky = fields
            .take("sky")?
            .boolean_value(&format!("the sky of {what}"))?;
        let local = fields
            .take("local")?
            .boolean_value(&format!("the local of {what}"))?;
        let blend = fields
            .take("blend")?
            .f32_value(&format!("the blend of {what}"))?;
        let fog_density = fields
            .take("fog_density")?
            .f32_value(&format!("the fog density of {what}"))?;
        let fog_height = fields
            .take("fog_height")?
            .f32_value(&format!("the fog height of {what}"))?;
        let fog_scale = fields
            .take("fog_scale")?
            .f32_value(&format!("the fog scale of {what}"))?;
        let fog_color = dome_math::Vec3::from_array(dome_toml::floats::<3>(
            fields.take("fog_color")?,
            &format!("the fog color of {what}"),
        )?);
        let fog_volume = fields
            .take("fog_volume")?
            .f32_value(&format!("the volumetric fog density of {what}"))?;
        fields.done()?;
        Ok(Self {
            environment,
            intensity,
            sky,
            local,
            blend,
            fog_density,
            fog_height,
            fog_scale,
            fog_color,
            fog_volume,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        let held = world.get::<Environment>(entity)?;
        Some(Self {
            environment: EnvironmentId::default(),
            intensity: held.intensity,
            sky: held.background,
            local: held.local,
            blend: held.blend,
            fog_density: held.fog_density,
            fog_height: held.fog_height,
            fog_scale: held.fog_scale,
            fog_color: held.fog_color,
            fog_volume: held.fog_volume,
        })
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Environment>(entity);
        world.remove::<dome_render::CaptureProbe>(entity);
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        kind == ReferenceKind::Environment && self.environment.as_str() == id
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let environment = world
            .get::<Environment>(entity)
            .cloned()
            .ok_or_else(|| format!("the runtime node {} holds no environment", entity.index()))?;
        let mut component = EnvironmentRef {
            environment: EnvironmentId::default(),
            intensity: environment.intensity,
            sky: environment.background,
            local: environment.local,
            blend: environment.blend,
            fog_density: environment.fog_density,
            fog_height: environment.fog_height,
            fog_scale: environment.fog_scale,
            fog_color: environment.fog_color,
            fog_volume: environment.fog_volume,
        };
        component.write(field, axis, value)?;
        let mut environment = environment.lit(component.intensity, component.sky).fog(
            component.fog_density,
            component.fog_height,
            component.fog_scale,
            component.fog_color,
            component.fog_volume,
        );
        environment.local = component.local;
        environment.blend = component.blend;
        world.insert(entity, environment);
        Ok(())
    }
}

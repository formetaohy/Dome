use crate::assets::Assets;
use crate::component::SceneComponent;
use crate::environment::EnvironmentRef;
use dome_ecs::{Entity, World};
use dome_render::Environment;
use dome_scene::EnvironmentId;
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, non_negative, number, positive, vector_toml, with_axis};
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldDefault, Reach, ReferenceKind,
    RuntimeField,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable("intensity"),
    RuntimeField::writable("sky"),
    RuntimeField::writable("local"),
    RuntimeField::writable("blend"),
    RuntimeField::writable("fog_density"),
    RuntimeField::writable("fog_height"),
    RuntimeField::writable("fog_scale"),
    RuntimeField::writable("fog_color"),
    RuntimeField::writable("fog_volume"),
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
        ComponentField::required("environment"),
        ComponentField::required("intensity"),
        ComponentField::required("sky"),
        ComponentField::required("local"),
        ComponentField::required("blend"),
        ComponentField::default("fog_density", FieldDefault::Number(0.0)),
        ComponentField::default("fog_height", FieldDefault::Number(0.0)),
        ComponentField::default("fog_scale", FieldDefault::Number(4.0)),
        ComponentField::default("fog_color", FieldDefault::Numbers(&[0.45, 0.5, 0.55])),
        ComponentField::default("fog_volume", FieldDefault::Number(0.0)),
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
        match field {
            "environment" => {
                self.environment =
                    EnvironmentId::write(&self.environment, axis, value, "the environment")?;
                Ok(Effect::Structure)
            }
            "intensity" => {
                no_axis(axis, "the environment intensity")?;
                self.intensity = positive(value.number()?, "the environment intensity")?;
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
                self.blend = positive(value.number()?, "the environment blend")?;
                Ok(Effect::Value)
            }
            "fog_density" => {
                no_axis(axis, "the environment fog density")?;
                let density = value.number()?;
                if !density.is_finite() || density < 0.0 {
                    return Err(format!(
                        "the environment fog density {density} lies outside its range"
                    ));
                }
                self.fog_density = density;
                Ok(Effect::Value)
            }
            "fog_height" => {
                no_axis(axis, "the environment fog height")?;
                let height = value.number()?;
                if !height.is_finite() {
                    return Err(format!(
                        "the environment fog height {height} lies outside its range"
                    ));
                }
                self.fog_height = height;
                Ok(Effect::Value)
            }
            "fog_scale" => {
                no_axis(axis, "the environment fog scale")?;
                let scale = value.number()?;
                if !scale.is_finite() || scale <= 0.0 {
                    return Err(format!(
                        "the environment fog scale {scale} lies outside its range"
                    ));
                }
                self.fog_scale = scale;
                Ok(Effect::Value)
            }
            "fog_color" => {
                let color = with_axis(self.fog_color, axis, value, "the environment fog color")?;
                non_negative(color, "the environment fog color")?;
                self.fog_color = color;
                Ok(Effect::Value)
            }
            "fog_volume" => {
                no_axis(axis, "the environment volumetric fog density")?;
                let density = value.number()?;
                if !density.is_finite() || density < 0.0 {
                    return Err(format!(
                        "the environment volumetric fog density {density} lies outside its range"
                    ));
                }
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
        self.environment
            .validate(scene, &format!("the environment of node {node}"))?;
        if self.local {
            return Err(format!(
                "the environment of node {node} is local, but local probes are replaced by the probe grid"
            ));
        }
        positive(self.intensity, &format!("the environment of node {node}"))?;
        positive(self.blend, &format!("the environment blend of node {node}"))?;
        if !self.fog_density.is_finite()
            || self.fog_density < 0.0
            || !self.fog_height.is_finite()
            || !self.fog_scale.is_finite()
            || self.fog_scale <= 0.0
            || !self.fog_volume.is_finite()
            || self.fog_volume < 0.0
            || !self.fog_color.x.is_finite()
            || !self.fog_color.y.is_finite()
            || !self.fog_color.z.is_finite()
            || self.fog_color.x < 0.0
            || self.fog_color.y < 0.0
            || self.fog_color.z < 0.0
        {
            return Err(format!(
                "the environment of node {node} holds fog of density {} at height {} over scale {} in color {:?}",
                self.fog_density, self.fog_height, self.fog_scale, self.fog_color,
            ));
        }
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
        let mut environment = world
            .get::<Environment>(entity)
            .cloned()
            .ok_or_else(|| format!("the runtime node {} holds no environment", entity.index()))?;
        match field {
            "intensity" => {
                no_axis(axis, "the environment intensity")?;
                let intensity = positive(value.number()?, "the environment intensity")?;
                let sky = environment.background;
                environment = environment.lit(intensity, sky);
            }
            "sky" => {
                no_axis(axis, "the environment sky")?;
                let sky = value.boolean()?;
                let intensity = environment.intensity;
                environment = environment.lit(intensity, sky);
            }
            "local" => {
                no_axis(axis, "the environment local")?;
                environment.local = value.boolean()?;
            }
            "blend" => {
                no_axis(axis, "the environment blend")?;
                environment.blend = positive(value.number()?, "the environment blend")?;
            }
            "fog_density" => {
                no_axis(axis, "the environment fog density")?;
                let density = number(value, "the environment fog density")?;
                if !density.is_finite() || density < 0.0 {
                    return Err(format!(
                        "the environment fog density {density} lies outside its range",
                    ));
                }
                environment.fog_density = density;
            }
            "fog_height" => {
                no_axis(axis, "the environment fog height")?;
                let height = number(value, "the environment fog height")?;
                if !height.is_finite() {
                    return Err(format!(
                        "the environment fog height {height} lies outside its range",
                    ));
                }
                environment.fog_height = height;
            }
            "fog_scale" => {
                no_axis(axis, "the environment fog scale")?;
                let scale = number(value, "the environment fog scale")?;
                if !scale.is_finite() || scale <= 0.0 {
                    return Err(format!(
                        "the environment fog scale {scale} lies outside its range",
                    ));
                }
                environment.fog_scale = scale;
            }
            "fog_color" => {
                let color = with_axis(
                    environment.fog_color,
                    axis,
                    value,
                    "the environment fog color",
                )?;
                non_negative(color, "the environment fog color")?;
                environment.fog_color = color;
            }
            "fog_volume" => {
                no_axis(axis, "the environment volumetric fog density")?;
                let density = number(value, "the environment volumetric fog density")?;
                if !density.is_finite() || density < 0.0 {
                    return Err(format!(
                        "the environment volumetric fog density {density} lies outside its range",
                    ));
                }
                environment.fog_volume = density;
            }
            _ => return Err(format!("the runtime environment holds no property {field}")),
        }
        world.insert(entity, environment);
        Ok(())
    }
}

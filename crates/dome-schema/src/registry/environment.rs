use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use crate::environment::EnvironmentRef;
use dome_ecs::{Entity, World};
use dome_render::Environment;
use dome_scene::EnvironmentId;
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, number, with_axis};
use dome_scene::{
    ComponentField, ComponentSpec, FieldDefault, FieldRange, ObjectFields, Reach, ReferenceKind,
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
    objects: &[],
    domains: &[],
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
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::World,
};

component_access!(
    EnvironmentRef;
    "environment": |held: &EnvironmentRef| Some(Value::Text(String::from(held.environment.as_str()))) => Some(|held: &mut EnvironmentRef, axis, value| {
        held.environment = EnvironmentId::write(&held.environment, axis, value, "the environment")?;
        Ok(Effect::Structure)
    }),
    "intensity": |held: &EnvironmentRef| Some(Value::Number(held.intensity)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment intensity")?;
        held.intensity = value.number()?;
        Ok(Effect::Value)
    }),
    "sky": |held: &EnvironmentRef| Some(Value::Bool(held.sky)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment sky")?;
        held.sky = value.boolean()?;
        Ok(Effect::Value)
    }),
    "local": |held: &EnvironmentRef| Some(Value::Bool(held.local)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment local")?;
        held.local = value.boolean()?;
        Ok(Effect::Value)
    }),
    "blend": |held: &EnvironmentRef| Some(Value::Number(held.blend)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment blend")?;
        held.blend = value.number()?;
        Ok(Effect::Value)
    }),
    "fog_density": |held: &EnvironmentRef| Some(Value::Number(held.fog_density)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment fog density")?;
        held.fog_density = number(value, "the environment fog density")?;
        Ok(Effect::Value)
    }),
    "fog_height": |held: &EnvironmentRef| Some(Value::Number(held.fog_height)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment fog height")?;
        held.fog_height = number(value, "the environment fog height")?;
        Ok(Effect::Value)
    }),
    "fog_scale": |held: &EnvironmentRef| Some(Value::Number(held.fog_scale)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment fog scale")?;
        held.fog_scale = number(value, "the environment fog scale")?;
        Ok(Effect::Value)
    }),
    "fog_color": |held: &EnvironmentRef| Some(Value::Vector(held.fog_color)) => Some(|held: &mut EnvironmentRef, axis, value| {
        held.fog_color = with_axis(held.fog_color, axis, value, "the environment fog color")?;
        Ok(Effect::Value)
    }),
    "fog_volume": |held: &EnvironmentRef| Some(Value::Number(held.fog_volume)) => Some(|held: &mut EnvironmentRef, axis, value| {
        no_axis(axis, "the environment volumetric fog density")?;
        held.fog_volume = number(value, "the environment volumetric fog density")?;
        Ok(Effect::Value)
    }),
);

impl SceneComponent for EnvironmentRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access
            .write_world()
            .declare_component_write::<Environment>()
            .declare_component_write::<dome_render::CaptureProbe>()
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
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let environment = EnvironmentId::new(fields.take_reference("environment")?);
        let intensity = fields.take_number("intensity")?;
        let sky = fields.take_bool("sky")?;
        let local = fields.take_bool("local")?;
        let blend = fields.take_number("blend")?;
        let fog_density = fields.take_number("fog_density")?;
        let fog_height = fields.take_number("fog_height")?;
        let fog_scale = fields.take_number("fog_scale")?;
        let fog_color = dome_math::Vec3::from_array(fields.take_vector::<3>("fog_color")?);
        let fog_volume = fields.take_number("fog_volume")?;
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

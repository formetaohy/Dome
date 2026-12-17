use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_render::{PointLight, effective_radiance, effective_range};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number, with_axis};
use dome_scene::{
    ComponentField, ComponentSpec, FieldRange, ObjectFields, Reach, RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_vector("color", FieldRange::unit(), VectorSize::Three),
    RuntimeField::writable_number("intensity", FieldRange::positive()),
    RuntimeField::writable_number("range", FieldRange::positive()),
];
static OBSERVED_FIELDS: &[&str] = &["color", "intensity", "range"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "point_light",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("color").vector(FieldRange::unit(), VectorSize::Three),
        ComponentField::required("intensity").number(FieldRange::positive()),
        ComponentField::required("range").number(FieldRange::positive()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::World,
};

component_access!(
    PointLight;
    "color": |held: &PointLight| Some(Value::Vector(held.color)) => Some(|held: &mut PointLight, axis, value| {
        let color = with_axis(held.color, axis, value, "the light color")?;
        *held = PointLight::new(color, held.intensity, held.range);
        Ok(Effect::Value)
    }),
    "intensity": |held: &PointLight| Some(Value::Number(held.intensity)) => Some(|held: &mut PointLight, axis, value| {
        no_axis(axis, "the light intensity")?;
        let intensity = number(value, "the point light intensity")?;
        *held = PointLight::new(held.color, intensity, held.range);
        Ok(Effect::Value)
    }),
    "range": |held: &PointLight| Some(Value::Number(held.range)) => Some(|held: &mut PointLight, axis, value| {
        no_axis(axis, "the light range")?;
        let range = number(value, "the point light range")?;
        *held = PointLight::new(held.color, held.intensity, range);
        Ok(Effect::Value)
    }),
);

impl SceneComponent for PointLight {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<PointLight>()
    }

    fn install(
        &self,
        _scene: &dome_scene::Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        world.insert(entity, *self);
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new(Vec3::ONE, 20.0, 10.0))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let color = Vec3::from_array(fields.take_vector::<3>("color")?);
        let intensity = fields.take_number("intensity")?;
        let range = fields.take_number("range")?;
        fields.done()?;
        Ok(Self::new(color, intensity, range))
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        let light = *world.get::<Self>(entity)?;
        let (color, intensity) = effective_radiance(world, entity, light.color, light.intensity);
        let range = effective_range(world, entity, light.range);
        Some(Self {
            color,
            intensity,
            range,
        })
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Self>(entity);
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut light = *world
            .get::<Self>(entity)
            .ok_or_else(|| format!("the runtime node {} holds no point light", entity.index()))?;
        light.write(field, axis, value)?;
        world.insert(entity, light);
        Ok(())
    }
}

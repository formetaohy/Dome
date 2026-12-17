use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_render::{SpotLight, effective_radiance, effective_range, effective_spot_cone};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number, with_axis};
use dome_scene::{
    ComponentField, ComponentSpec, FieldRange, ObjectFields, Reach, RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;
use std::f32::consts::FRAC_PI_2;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_vector("color", FieldRange::unit(), VectorSize::Three),
    RuntimeField::writable_number("intensity", FieldRange::positive()),
    RuntimeField::writable_number("range", FieldRange::positive()),
    RuntimeField::writable_number("inner", FieldRange::between(0.0, FRAC_PI_2)),
    RuntimeField::writable_number("outer", FieldRange::positive().with_max(FRAC_PI_2)),
];
static OBSERVED_FIELDS: &[&str] = &["color", "intensity", "range", "inner", "outer"];

fn check(inner: f32, outer: f32, what: &str) -> Result<(), String> {
    if inner > outer {
        return Err(format!("the outer cone angle of {what} is {outer}"));
    }
    Ok(())
}

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "spot_light",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("color").vector(FieldRange::unit(), VectorSize::Three),
        ComponentField::required("intensity").number(FieldRange::positive()),
        ComponentField::required("range").number(FieldRange::positive()),
        ComponentField::required("inner").number(FieldRange::between(0.0, FRAC_PI_2)),
        ComponentField::required("outer").number(FieldRange::positive().with_max(FRAC_PI_2)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::World,
};

component_access!(
    SpotLight;
    "color": |held: &SpotLight| Some(Value::Vector(held.color)) => Some(|held: &mut SpotLight, axis, value| {
        let color = with_axis(held.color, axis, value, "the light color")?;
        *held = SpotLight::new(color, held.intensity, held.range, held.inner, held.outer);
        Ok(Effect::Value)
    }),
    "intensity": |held: &SpotLight| Some(Value::Number(held.intensity)) => Some(|held: &mut SpotLight, axis, value| {
        no_axis(axis, "the light intensity")?;
        let intensity = number(value, "the spot light intensity")?;
        *held = SpotLight::new(held.color, intensity, held.range, held.inner, held.outer);
        Ok(Effect::Value)
    }),
    "range": |held: &SpotLight| Some(Value::Number(held.range)) => Some(|held: &mut SpotLight, axis, value| {
        no_axis(axis, "the light range")?;
        let range = number(value, "the spot light range")?;
        *held = SpotLight::new(held.color, held.intensity, range, held.inner, held.outer);
        Ok(Effect::Value)
    }),
    "inner": |held: &SpotLight| Some(Value::Number(held.inner)) => Some(|held: &mut SpotLight, axis, value| {
        no_axis(axis, "the inner cone angle")?;
        let inner = number(value, "the spot light inner cone angle")?;
        check(inner, held.outer, "the spot light")?;
        *held = SpotLight::new(held.color, held.intensity, held.range, inner, held.outer);
        Ok(Effect::Value)
    }),
    "outer": |held: &SpotLight| Some(Value::Number(held.outer)) => Some(|held: &mut SpotLight, axis, value| {
        no_axis(axis, "the outer cone angle")?;
        let outer = number(value, "the spot light outer cone angle")?;
        check(held.inner, outer, "the spot light")?;
        *held = SpotLight::new(held.color, held.intensity, held.range, held.inner, outer);
        Ok(Effect::Value)
    }),
);

impl SceneComponent for SpotLight {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<SpotLight>()
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        world.insert(entity, *self);
    }

    fn validate(&self, _scene: &Scene, node: &str) -> Result<(), String> {
        check(
            self.inner,
            self.outer,
            &format!("the spot light of node {node}"),
        )
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new(Vec3::ONE, 20.0, 10.0, 0.3, 0.6))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let color = Vec3::from_array(fields.take_vector::<3>("color")?);
        let intensity = fields.take_number("intensity")?;
        let range = fields.take_number("range")?;
        let inner = fields.take_number("inner")?;
        let outer = fields.take_number("outer")?;
        fields.done()?;
        check(inner, outer, what)?;
        Ok(Self::new(color, intensity, range, inner, outer))
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        let light = *world.get::<Self>(entity)?;
        let (color, intensity) = effective_radiance(world, entity, light.color, light.intensity);
        let range = effective_range(world, entity, light.range);
        let (inner, outer) = effective_spot_cone(world, entity, light.inner, light.outer);
        Some(Self {
            color,
            intensity,
            range,
            inner,
            outer,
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
            .ok_or_else(|| format!("the runtime node {} holds no spot light", entity.index()))?;
        light.write(field, axis, value)?;
        world.insert(entity, light);
        Ok(())
    }
}

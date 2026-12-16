use crate::assets::Assets;
use crate::component::SceneComponent;
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_render::{SpotLight, effective_radiance, effective_range, effective_spot_cone};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, vector_toml, with_axis};
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldRange, Reach, RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::{Toml, floats};
use std::f32::consts::FRAC_PI_2;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_vector("color", FieldRange::unit(), VectorSize::Three),
    RuntimeField::writable_number("intensity", FieldRange::positive()),
    RuntimeField::writable_number("range", FieldRange::positive()),
    RuntimeField::writable_number("inner", FieldRange::between(0.0, FRAC_PI_2)),
    RuntimeField::writable_number("outer", FieldRange::positive().with_max(FRAC_PI_2)),
];
static OBSERVED_FIELDS: &[&str] = &["color", "intensity", "range", "inner", "outer"];

fn check(
    color: Vec3,
    intensity: f32,
    range: f32,
    inner: f32,
    outer: f32,
    what: &str,
) -> Result<(), String> {
    SPEC.check_vector("color", color, what)?;
    SPEC.check_number("intensity", intensity, what)?;
    SPEC.check_number("range", range, what)?;
    SPEC.check_number("inner", inner, what)?;
    SPEC.check_number("outer", outer, what)?;
    if inner > outer {
        return Err(format!("the outer cone angle of {what} is {outer}"));
    }
    Ok(())
}

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "spot_light",
    required: false,
    fields: &[
        ComponentField::required("color").vector(FieldRange::unit(), VectorSize::Three),
        ComponentField::required("intensity").number(FieldRange::positive()),
        ComponentField::required("range").number(FieldRange::positive()),
        ComponentField::required("inner").number(FieldRange::between(0.0, FRAC_PI_2)),
        ComponentField::required("outer").number(FieldRange::positive().with_max(FRAC_PI_2)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: &[],
    reach: Reach::World,
};

impl SceneComponent for SpotLight {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "color" => Value::Vector(self.color),
            "intensity" => Value::Number(self.intensity),
            "range" => Value::Number(self.range),
            "inner" => Value::Number(self.inner),
            "outer" => Value::Number(self.outer),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        let mut color = self.color;
        let mut intensity = self.intensity;
        let mut range = self.range;
        let mut inner = self.inner;
        let mut outer = self.outer;
        match field {
            "color" => {
                color = with_axis(color, axis, value, "the light color")?;
            }
            "intensity" => {
                no_axis(axis, "the light intensity")?;
                intensity = value.number()?;
            }
            "range" => {
                no_axis(axis, "the light range")?;
                range = value.number()?;
            }
            "inner" => {
                no_axis(axis, "the inner cone angle")?;
                inner = value.number()?;
            }
            "outer" => {
                no_axis(axis, "the outer cone angle")?;
                outer = value.number()?;
            }
            _ => return Err(format!("the spot light holds no property {field}")),
        }
        check(color, intensity, range, inner, outer, "the spot light")?;
        *self = Self::new(color, intensity, range, inner, outer);
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("color", vector_toml(self.color.to_array())),
            ("intensity", Toml::from(self.intensity)),
            ("range", Toml::from(self.range)),
            ("inner", Toml::from(self.inner)),
            ("outer", Toml::from(self.outer)),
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
        _assets: &dyn Assets,
    ) {
        world.insert(entity, *self);
    }

    fn validate(&self, _scene: &Scene, node: &str) -> Result<(), String> {
        check(
            self.color,
            self.intensity,
            self.range,
            self.inner,
            self.outer,
            &format!("the spot light of node {node}"),
        )
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new(Vec3::ONE, 20.0, 10.0, 0.3, 0.6))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let color = Vec3::from_array(floats::<3>(
            fields.take("color")?,
            &format!("the color of {what}"),
        )?);
        let intensity = fields
            .take("intensity")?
            .f32_value(&format!("the intensity of {what}"))?;
        let range = fields
            .take("range")?
            .f32_value(&format!("the range of {what}"))?;
        let inner = fields
            .take("inner")?
            .f32_value(&format!("the inner cone angle of {what}"))?;
        let outer = fields
            .take("outer")?
            .f32_value(&format!("the outer cone angle of {what}"))?;
        fields.done()?;
        check(color, intensity, range, inner, outer, what)?;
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

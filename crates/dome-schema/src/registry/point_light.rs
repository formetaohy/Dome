use crate::assets::Assets;
use crate::component::SceneComponent;
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_render::{PointLight, effective_radiance, effective_range};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number, vector_toml, with_axis};
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldRange, Reach, RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::{Toml, floats};

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_vector("color", FieldRange::unit(), VectorSize::Three),
    RuntimeField::writable_number("intensity", FieldRange::positive()),
    RuntimeField::writable_number("range", FieldRange::positive()),
];
static OBSERVED_FIELDS: &[&str] = &["color", "intensity", "range"];

fn check(color: Vec3, intensity: f32, range: f32, what: &str) -> Result<(), String> {
    SPEC.check_vector("color", color, what)?;
    SPEC.check_number("intensity", intensity, what)?;
    SPEC.check_number("range", range, what)?;
    Ok(())
}

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "point_light",
    required: false,
    fields: &[
        ComponentField::required("color").vector(FieldRange::unit(), VectorSize::Three),
        ComponentField::required("intensity").number(FieldRange::positive()),
        ComponentField::required("range").number(FieldRange::positive()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: &[],
    reach: Reach::World,
};

impl SceneComponent for PointLight {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "color" => Value::Vector(self.color),
            "intensity" => Value::Number(self.intensity),
            "range" => Value::Number(self.range),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        let mut color = self.color;
        let mut intensity = self.intensity;
        let mut range = self.range;
        match field {
            "color" => {
                color = with_axis(color, axis, value, "the light color")?;
                SPEC.check_vector("color", color, "the point light")?;
            }
            "intensity" => {
                no_axis(axis, "the light intensity")?;
                intensity = number(value, "the point light intensity")?;
                SPEC.check_number("intensity", intensity, "the point light")?;
            }
            "range" => {
                no_axis(axis, "the light range")?;
                range = number(value, "the point light range")?;
                SPEC.check_number("range", range, "the point light")?;
            }
            _ => return Err(format!("the point light holds no property {field}")),
        }
        *self = Self::new(color, intensity, range);
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("color", vector_toml(self.color.to_array())),
            ("intensity", Toml::from(self.intensity)),
            ("range", Toml::from(self.range)),
        ])
    }

    fn observed(&self) -> Toml {
        self.authored()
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

    fn validate(&self, _scene: &Scene, node: &str) -> Result<(), String> {
        check(
            self.color,
            self.intensity,
            self.range,
            &format!("the point light of node {node}"),
        )
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new(Vec3::ONE, 20.0, 10.0))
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
        fields.done()?;
        check(color, intensity, range, what)?;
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

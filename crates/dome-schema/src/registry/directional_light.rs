use crate::assets::Assets;
use crate::component::SceneComponent;
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_render::{DirectionalLight, effective_radiance};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, positive, unit, vector_toml, with_axis};
use dome_scene::{ComponentField, ComponentFields, ComponentSpec, Reach, RuntimeField};
use dome_scene::{Effect, Value};
use dome_toml::{Toml, floats};

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable("color"),
    RuntimeField::writable("intensity"),
    RuntimeField::writable("shadow_distance"),
];
static OBSERVED_FIELDS: &[&str] = &["color", "intensity", "shadow_distance"];

fn check(color: Vec3, intensity: f32, shadow_distance: f32, what: &str) -> Result<(), String> {
    unit(color, &format!("the color of {what}"))?;
    positive(intensity, &format!("the intensity of {what}"))?;
    positive(shadow_distance, &format!("the shadow distance of {what}"))?;
    Ok(())
}

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "directional_light",
    required: false,
    fields: &[
        ComponentField::required("color"),
        ComponentField::required("intensity"),
        ComponentField::required("shadow_distance"),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: &[],
    reach: Reach::World,
};

impl SceneComponent for DirectionalLight {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "color" => Value::Vector(self.color),
            "intensity" => Value::Number(self.intensity),
            "shadow_distance" => Value::Number(self.shadow_distance),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        let mut color = self.color;
        let mut intensity = self.intensity;
        let mut shadow_distance = self.shadow_distance;
        match field {
            "color" => {
                color = with_axis(color, axis, value, "the light color")?;
                unit(color, "the light color")?;
            }
            "intensity" => {
                no_axis(axis, "the light intensity")?;
                intensity = positive(value.number()?, "the light intensity")?;
            }
            "shadow_distance" => {
                no_axis(axis, "the shadow distance")?;
                shadow_distance = positive(value.number()?, "the shadow distance")?;
            }
            _ => return Err(format!("the directional light holds no property {field}")),
        }
        *self = Self::new(color, intensity, shadow_distance);
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("color", vector_toml(self.color.to_array())),
            ("intensity", Toml::from(self.intensity)),
            ("shadow_distance", Toml::from(self.shadow_distance)),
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
            self.shadow_distance,
            &format!("the directional light of node {node}"),
        )
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new(Vec3::ONE, std::f32::consts::PI, 100.0))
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
        let shadow_distance = fields
            .take("shadow_distance")?
            .f32_value(&format!("the shadow distance of {what}"))?;
        fields.done()?;
        check(color, intensity, shadow_distance, what)?;
        Ok(Self::new(color, intensity, shadow_distance))
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        let light = *world.get::<Self>(entity)?;
        let (color, intensity) = effective_radiance(world, entity, light.color, light.intensity);
        Some(Self {
            color,
            intensity,
            shadow_distance: light.shadow_distance,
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
        let mut light = *world.get::<Self>(entity).ok_or_else(|| {
            format!(
                "the runtime node {} holds no directional light",
                entity.index()
            )
        })?;
        light.write(field, axis, value)?;
        world.insert(entity, light);
        Ok(())
    }
}

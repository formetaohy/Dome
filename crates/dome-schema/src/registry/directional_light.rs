use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_render::{DirectionalLight, effective_radiance};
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
    RuntimeField::writable_number("shadow_distance", FieldRange::positive()),
];
static OBSERVED_FIELDS: &[&str] = &["color", "intensity", "shadow_distance"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "directional_light",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("color").vector(FieldRange::unit(), VectorSize::Three),
        ComponentField::required("intensity").number(FieldRange::positive()),
        ComponentField::required("shadow_distance").number(FieldRange::positive()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::World,
};

component_access!(
    DirectionalLight;
    "color": |held: &DirectionalLight| Some(Value::Vector(held.color)) => Some(|held: &mut DirectionalLight, axis, value| {
        let color = with_axis(held.color, axis, value, "the light color")?;
        *held = DirectionalLight::new(color, held.intensity, held.shadow_distance);
        Ok(Effect::Value)
    }),
    "intensity": |held: &DirectionalLight| Some(Value::Number(held.intensity)) => Some(|held: &mut DirectionalLight, axis, value| {
        no_axis(axis, "the light intensity")?;
        let intensity = number(value, "the directional light intensity")?;
        *held = DirectionalLight::new(held.color, intensity, held.shadow_distance);
        Ok(Effect::Value)
    }),
    "shadow_distance": |held: &DirectionalLight| Some(Value::Number(held.shadow_distance)) => Some(|held: &mut DirectionalLight, axis, value| {
        no_axis(axis, "the shadow distance")?;
        let shadow_distance = number(value, "the directional light shadow distance")?;
        *held = DirectionalLight::new(held.color, held.intensity, shadow_distance);
        Ok(Effect::Value)
    }),
);

impl SceneComponent for DirectionalLight {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access
            .write_world()
            .declare_component_write::<DirectionalLight>()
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
        Ok(Self::new(Vec3::ONE, std::f32::consts::PI, 100.0))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let color = Vec3::from_array(fields.take_vector::<3>("color")?);
        let intensity = fields.take_number("intensity")?;
        let shadow_distance = fields.take_number("shadow_distance")?;
        fields.done()?;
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

use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_ecs::{Entity, World};
use dome_render::Camera;
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis};
use dome_scene::{ComponentField, ComponentSpec, FieldRange, ObjectFields, Reach, RuntimeField};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_number("vertical_fov", FieldRange::between(1.0, 179.0)),
    RuntimeField::writable_number(
        "near",
        FieldRange::at_least(dome_render::abi::MIN_NEAR_PLANE),
    ),
    RuntimeField::writable_number(
        "far",
        FieldRange::greater_than(dome_render::abi::MIN_NEAR_PLANE),
    ),
];
static OBSERVED_FIELDS: &[&str] = &["vertical_fov", "near", "far"];

fn check(near: f32, far: f32, what: &str) -> Result<(), String> {
    if far <= near {
        return Err(format!("{what} holds the near {near} and far {far}"));
    }
    Ok(())
}

pub const CAMERA: &str = "camera";

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "camera",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("vertical_fov").number(FieldRange::between(1.0, 179.0)),
        ComponentField::required("near")
            .number(FieldRange::at_least(dome_render::abi::MIN_NEAR_PLANE)),
        ComponentField::required("far")
            .number(FieldRange::greater_than(dome_render::abi::MIN_NEAR_PLANE)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::None,
};

component_access!(
    Camera;
    "vertical_fov": |camera: &Camera| Some(Value::Number(camera.vertical_fov.to_degrees())) => Some(|camera: &mut Camera, axis, value| {
        no_axis(axis, "the camera vertical_fov")?;
        let fov = value.number()?;
        check(camera.near, camera.far, "the camera")?;
        *camera = Camera::new(fov.to_radians(), camera.near, camera.far);
        Ok(Effect::Value)
    }),
    "near": |camera: &Camera| Some(Value::Number(camera.near)) => Some(|camera: &mut Camera, axis, value| {
        no_axis(axis, "the camera near")?;
        let near = value.number()?;
        check(near, camera.far, "the camera")?;
        *camera = Camera::new(camera.vertical_fov, near, camera.far);
        Ok(Effect::Value)
    }),
    "far": |camera: &Camera| Some(Value::Number(camera.far)) => Some(|camera: &mut Camera, axis, value| {
        no_axis(axis, "the camera far")?;
        let far = value.number()?;
        check(camera.near, far, "the camera")?;
        *camera = Camera::new(camera.vertical_fov, camera.near, far);
        Ok(Effect::Value)
    }),
);

impl SceneComponent for Camera {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<Camera>()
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
        check(self.near, self.far, &format!("the camera of node {node}"))
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new(1.0, 0.1, 1000.0))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let vertical_fov = fields.take_number("vertical_fov")?;
        let near = fields.take_number("near")?;
        let far = fields.take_number("far")?;
        fields.done()?;
        check(near, far, what)?;
        Ok(Self::new(vertical_fov.to_radians(), near, far))
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Camera>(entity).copied()
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Camera>(entity);
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut camera = *world
            .get::<Camera>(entity)
            .ok_or_else(|| format!("the runtime node {} holds no camera", entity.index()))?;
        camera.write(field, axis, value)?;
        world.insert(entity, camera);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_plane_floor_is_enforced() {
        let minimum = dome_render::abi::MIN_NEAR_PLANE;
        let near = SPEC.field("near").expect("the camera spec holds its near");
        assert!(
            crate::validate::check_field(
                &near.metadata(),
                SPEC.domains,
                &Value::Number(minimum),
                None,
                "the camera near",
            )
            .is_ok()
        );
        assert!(
            crate::validate::check_field(
                &near.metadata(),
                SPEC.domains,
                &Value::Number(minimum * 0.5),
                None,
                "the camera near",
            )
            .is_err()
        );
        assert!(check(minimum, 100.0, "the camera").is_ok());
        assert!(check(100.0, 100.0, "the camera").is_err());
    }
}

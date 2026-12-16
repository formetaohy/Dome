use crate::assets::Assets;
use crate::component::SceneComponent;
use dome_ecs::{Entity, World};
use dome_render::Camera;
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis};
use dome_scene::{ComponentField, ComponentFields, ComponentSpec, FieldRange, Reach, RuntimeField};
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

fn check(fov: f32, near: f32, far: f32, what: &str) -> Result<(), String> {
    SPEC.check_number("vertical_fov", fov, what)?;
    SPEC.check_number("near", near, what)?;
    SPEC.check_number("far", far, what)?;
    if far <= near {
        return Err(format!("{what} holds the near {near} and far {far}"));
    }
    Ok(())
}

pub const CAMERA: &str = "camera";

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "camera",
    required: false,
    fields: &[
        ComponentField::required("vertical_fov").number(FieldRange::between(1.0, 179.0)),
        ComponentField::required("near")
            .number(FieldRange::at_least(dome_render::abi::MIN_NEAR_PLANE)),
        ComponentField::required("far")
            .number(FieldRange::greater_than(dome_render::abi::MIN_NEAR_PLANE)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: &[],
    reach: Reach::None,
};

impl SceneComponent for Camera {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(Value::Number(match field {
            "vertical_fov" => self.vertical_fov.to_degrees(),
            "near" => self.near,
            "far" => self.far,
            _ => return None,
        }))
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        no_axis(axis, &format!("the camera {field}"))?;
        let number = value.number()?;
        let mut fov = self.vertical_fov.to_degrees();
        let mut near = self.near;
        let mut far = self.far;
        match field {
            "vertical_fov" => fov = number,
            "near" => near = number,
            "far" => far = number,
            _ => return Err(format!("the camera holds no property {field}")),
        }
        check(fov, near, far, "the camera")?;
        *self = Camera::new(fov.to_radians(), near, far);
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("vertical_fov", Toml::from(self.vertical_fov.to_degrees())),
            ("near", Toml::from(self.near)),
            ("far", Toml::from(self.far)),
        ])
    }

    fn observed(&self) -> Toml {
        Toml::object([
            ("vertical_fov", Toml::from(self.vertical_fov.to_degrees())),
            ("near", Toml::from(self.near)),
            ("far", Toml::from(self.far)),
        ])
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
            self.vertical_fov.to_degrees(),
            self.near,
            self.far,
            &format!("the camera of node {node}"),
        )
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new(1.0, 0.1, 1000.0))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let vertical_fov = fields
            .take("vertical_fov")?
            .f32_value(&format!("the vertical fov of {what}"))?;
        let near = fields
            .take("near")?
            .f32_value(&format!("the near of {what}"))?;
        let far = fields
            .take("far")?
            .f32_value(&format!("the far of {what}"))?;
        fields.done()?;
        check(vertical_fov, near, far, what)?;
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
        assert!(check(60.0, minimum, 100.0, "the camera").is_ok());
        assert!(check(60.0, minimum * 0.5, 100.0, "the camera").is_err());
    }

    #[test]
    fn runtime_near_write_respects_the_floor() {
        let mut camera = Camera::new(1.0, 0.1, 100.0);
        assert!(
            camera
                .write("near", None, &Value::Number(0.000_005))
                .is_err()
        );
        assert_eq!(camera.near, 0.1);
        assert!(
            camera
                .write(
                    "near",
                    None,
                    &Value::Number(dome_render::abi::MIN_NEAR_PLANE),
                )
                .is_ok()
        );
        assert_eq!(camera.near, dome_render::abi::MIN_NEAR_PLANE);
    }
}

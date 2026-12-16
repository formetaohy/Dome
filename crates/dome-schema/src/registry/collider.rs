use crate::assets::Assets;
use crate::body::BodyRef;
use crate::collider::{ColliderRef, ShapeKind};
use crate::component::NodeComponents;
use crate::component::SceneComponent;
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_physics::{ALL_LAYERS, BodyKind, Collider, DEFAULT_ROLLING_FRICTION, LAYER_COUNT};
use dome_scene::MeshId;
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number, vector_toml, with_axis};
use dome_scene::valid_id;
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldDefault, FieldRange, ObservedBranch,
    ObservedCondition, Reach, ReferenceKind, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::{Toml, floats};

static OBSERVED_FIELDS: &[&str] = &[
    "shape",
    "center",
    "friction",
    "rolling_friction",
    "restitution",
    "sensor",
    "layer",
    "mask",
];
static OBSERVED_BRANCHES: &[ObservedBranch] = &[
    ObservedBranch {
        value: "sphere",
        fields: &["radius"],
    },
    ObservedBranch {
        value: "cuboid",
        fields: &["half_extents"],
    },
    ObservedBranch {
        value: "capsule",
        fields: &["radius", "half_height"],
    },
    ObservedBranch {
        value: "mesh",
        fields: &[],
    },
];
static OBSERVED_CONDITIONS: &[ObservedCondition] = &[ObservedCondition {
    field: "shape",
    branches: OBSERVED_BRANCHES,
}];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "collider",
    required: false,
    fields: &[
        ComponentField::required("shape")
            .text()
            .domain("collider_shape"),
        ComponentField::default("mesh", FieldDefault::Text(""))
            .text()
            .reference(ReferenceKind::Mesh),
        ComponentField::required("radius").number(FieldRange::positive()),
        ComponentField::required("half_extents").vector(FieldRange::positive(), VectorSize::Three),
        ComponentField::required("half_height").number(FieldRange::non_negative()),
        ComponentField::required("center").vector(FieldRange::finite(), VectorSize::Three),
        ComponentField::required("friction").number(FieldRange::unit()),
        ComponentField::default(
            "rolling_friction",
            FieldDefault::Number(DEFAULT_ROLLING_FRICTION),
        )
        .number(FieldRange::unit()),
        ComponentField::required("restitution").number(FieldRange::unit()),
        ComponentField::required("sensor").boolean(),
        ComponentField::required("layer").whole(FieldRange::between(0.0, (LAYER_COUNT - 1) as f32)),
        ComponentField::required("mask").whole(FieldRange::between(0.0, ALL_LAYERS as f32)),
    ],
    runtime_fields: &[],
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: OBSERVED_CONDITIONS,
    reach: Reach::None,
};

impl SceneComponent for ColliderRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "shape" => Value::Text(String::from(self.shape.name())),
            "mesh" => Value::Text(
                self.mesh
                    .as_ref()
                    .map_or(String::new(), |mesh| mesh.as_str().to_owned()),
            ),
            "radius" => Value::Number(self.radius),
            "half_extents" => Value::Vector(self.half_extents),
            "half_height" => Value::Number(self.half_height),
            "center" => Value::Vector(self.center),
            "friction" => Value::Number(self.friction),
            "rolling_friction" => Value::Number(self.rolling_friction),
            "restitution" => Value::Number(self.restitution),
            "sensor" => Value::Bool(self.sensor),
            "layer" => Value::Number(f32::from(self.layer)),
            "mask" => Value::Number(f32::from(self.mask)),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        match field {
            "shape" => {
                no_axis(axis, "the collider shape")?;
                let name = value.text()?;
                self.shape = ShapeKind::of(name)
                    .ok_or_else(|| format!("the collider holds the shape {name}"))?;
                return Ok(if self.shape == ShapeKind::Mesh {
                    Effect::Structure
                } else {
                    Effect::Value
                });
            }
            "mesh" => {
                no_axis(axis, "the collider mesh")?;
                let id = value.text()?;
                self.mesh = if id.is_empty() {
                    None
                } else {
                    if !valid_id(id) {
                        return Err(format!("the collider mesh holds the id {id}"));
                    }
                    Some(MeshId::new(id))
                };
                return Ok(if self.shape == ShapeKind::Mesh {
                    Effect::Structure
                } else {
                    Effect::Value
                });
            }
            "radius" => {
                no_axis(axis, "the collider radius")?;
                let radius = number(value, "the collider radius")?;
                SPEC.check_number("radius", radius, "the collider")?;
                self.radius = radius;
            }
            "half_extents" => {
                let half_extents =
                    with_axis(self.half_extents, axis, value, "the collider half extents")?;
                SPEC.check_vector("half_extents", half_extents, "the collider")?;
                self.half_extents = half_extents;
            }
            "half_height" => {
                no_axis(axis, "the collider half height")?;
                let half_height = number(value, "the collider half height")?;
                SPEC.check_number("half_height", half_height, "the collider")?;
                self.half_height = half_height;
            }
            "center" => {
                let center = with_axis(self.center, axis, value, "the collider center")?;
                SPEC.check_vector("center", center, "the collider")?;
                self.center = center;
            }
            "friction" => {
                no_axis(axis, "the collider friction")?;
                let friction = number(value, "the collider friction")?;
                SPEC.check_number("friction", friction, "the collider")?;
                self.friction = friction;
            }
            "rolling_friction" => {
                no_axis(axis, "the collider rolling friction")?;
                let rolling = number(value, "the collider rolling friction")?;
                SPEC.check_number("rolling_friction", rolling, "the collider")?;
                self.rolling_friction = rolling;
            }
            "restitution" => {
                no_axis(axis, "the collider restitution")?;
                let restitution = number(value, "the collider restitution")?;
                SPEC.check_number("restitution", restitution, "the collider")?;
                self.restitution = restitution;
            }
            "sensor" => {
                no_axis(axis, "the collider sensor")?;
                self.sensor = value.boolean()?;
            }
            "layer" => {
                no_axis(axis, "the collider layer")?;
                self.layer = SPEC.whole("layer", value, "the collider")?;
            }
            "mask" => {
                no_axis(axis, "the collider mask")?;
                self.mask = SPEC.whole("mask", value, "the collider")?;
            }
            _ => return Err(format!("the collider holds no property {field}")),
        }
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("shape", Toml::string(self.shape.name())),
            (
                "mesh",
                Toml::string(self.mesh.as_ref().map_or("", |mesh| mesh.as_str())),
            ),
            ("radius", Toml::from(self.radius)),
            ("half_extents", vector_toml(self.half_extents.to_array())),
            ("half_height", Toml::from(self.half_height)),
            ("center", vector_toml(self.center.to_array())),
            ("friction", Toml::from(self.friction)),
            ("rolling_friction", Toml::from(self.rolling_friction)),
            ("restitution", Toml::from(self.restitution)),
            ("sensor", Toml::boolean(self.sensor)),
            ("layer", Toml::whole(u64::from(self.layer))),
            ("mask", Toml::whole(u64::from(self.mask))),
        ])
    }

    fn observed(&self) -> Toml {
        self.authored()
    }

    fn runtime(&self) -> Toml {
        let mut fields = vec![
            ("shape", Toml::string(self.shape.name())),
            ("center", vector_toml(self.center.to_array())),
            ("friction", Toml::from(self.friction)),
            ("rolling_friction", Toml::from(self.rolling_friction)),
            ("restitution", Toml::from(self.restitution)),
            ("sensor", Toml::boolean(self.sensor)),
            ("layer", Toml::whole(u64::from(self.layer))),
            ("mask", Toml::whole(u64::from(self.mask))),
        ];
        match self.shape {
            ShapeKind::Sphere => fields.push(("radius", Toml::from(self.radius))),
            ShapeKind::Cuboid => {
                fields.push(("half_extents", vector_toml(self.half_extents.to_array())))
            }
            ShapeKind::Capsule => {
                fields.push(("radius", Toml::from(self.radius)));
                fields.push(("half_height", Toml::from(self.half_height)));
            }
            ShapeKind::Mesh => {}
        }
        Toml::object(fields)
    }

    fn install(
        &self,
        _scene: &dome_scene::Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        world.insert(entity, self.collider(assets));
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        let index = scene
            .node_index(node)
            .ok_or_else(|| format!("the scene holds no node {node}"))?;
        let scale = scene.transform(index).scale;
        let tolerance = 1e-4 * scale.x.abs().max(scale.y.abs()).max(scale.z.abs());
        if !(scale.x > 0.0
            && (scale.x - scale.y).abs() <= tolerance
            && (scale.x - scale.z).abs() <= tolerance)
        {
            return Err(format!(
                "the collider of node {node} holds the scale {scale:?}",
            ));
        }
        let matrix = scene.world_matrix(index);
        if matrix.uniform_scale().is_none() {
            let scale = Vec3::new(
                matrix.col(0).truncate().length(),
                matrix.col(1).truncate().length(),
                matrix.col(2).truncate().length(),
            );
            return Err(format!(
                "the collider of node {node} holds the scale {scale:?}",
            ));
        }
        if scene.nodes()[index].has_component("animation")
            || scene.ancestors_hold(index, "animation")
        {
            return Err(format!(
                "the collider of node {node} shares its transform with an animation",
            ));
        }
        let what = format!("the collider of node {node}");
        for (field, value) in [
            ("radius", self.radius),
            ("half_height", self.half_height),
            ("friction", self.friction),
            ("rolling_friction", self.rolling_friction),
            ("restitution", self.restitution),
        ] {
            SPEC.check_number(field, value, &what)?;
        }
        SPEC.check_vector("half_extents", self.half_extents, &what)?;
        SPEC.check_vector("center", self.center, &what)?;
        SPEC.check_whole("layer", u64::from(self.layer), &what)?;
        SPEC.check_whole("mask", u64::from(self.mask), &what)?;
        if self.shape == ShapeKind::Mesh {
            let mesh = self
                .mesh
                .as_ref()
                .ok_or_else(|| format!("the mesh collider of node {node} names no mesh"))?;
            if !scene.holds_reference(ReferenceKind::Mesh, mesh.as_str()) {
                return Err(format!(
                    "the collider of node {node} names the mesh {mesh}, which the scene does not hold",
                ));
            }
            if scene.nodes()[index].has_component("skin") || scene.ancestors_hold(index, "skin") {
                return Err(format!(
                    "the mesh collider of node {node} shares its triangles with a skin",
                ));
            }
            let mut at = Some(index);
            while let Some(current) = at {
                let held = &scene.nodes()[current];
                if let Some(body) = held.component::<BodyRef>()
                    && body.kind != BodyKind::Static
                {
                    return Err(format!(
                        "the mesh collider of node {node} sits on the {} body of node {}",
                        body.kind.name(),
                        held.id,
                    ));
                }
                at = scene.parent_index(current);
            }
        }
        Ok(())
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new())
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let shape = fields
            .take("shape")?
            .string_value(&format!("the shape of {what}"))?;
        let shape =
            ShapeKind::of(&shape).ok_or_else(|| format!("{what} holds the shape {shape}"))?;
        let mesh = {
            let value = fields.take("mesh")?;
            let id = value.string_value(&format!("the mesh of {what}"))?;
            if id.is_empty() {
                None
            } else {
                if !valid_id(&id) {
                    return Err(format!("{what} holds the mesh id {id}"));
                }
                Some(MeshId::new(id))
            }
        };
        let radius = fields
            .take("radius")?
            .f32_value(&format!("the radius of {what}"))?;
        let half_extents = Vec3::from_array(floats::<3>(
            fields.take("half_extents")?,
            &format!("the half extents of {what}"),
        )?);
        let half_height = fields
            .take("half_height")?
            .f32_value(&format!("the half height of {what}"))?;
        let center = Vec3::from_array(floats::<3>(
            fields.take("center")?,
            &format!("the center of {what}"),
        )?);
        let friction = fields
            .take("friction")?
            .f32_value(&format!("the friction of {what}"))?;
        let rolling_friction = fields
            .take("rolling_friction")?
            .f32_value(&format!("the rolling friction of {what}"))?;
        let restitution = fields
            .take("restitution")?
            .f32_value(&format!("the restitution of {what}"))?;
        let sensor = fields
            .take("sensor")?
            .boolean_value(&format!("the sensor of {what}"))?;
        let layer = u16::try_from(
            fields
                .take("layer")?
                .u64_value(&format!("the layer of {what}"))?,
        )
        .map_err(|_| format!("{what} holds a layer beyond {LAYER_COUNT}"))?;
        let mask = u16::try_from(
            fields
                .take("mask")?
                .u64_value(&format!("the mask of {what}"))?,
        )
        .map_err(|_| format!("{what} holds a mask beyond {ALL_LAYERS}"))?;
        fields.done()?;
        Ok(Self {
            shape,
            mesh,
            radius,
            half_extents,
            half_height,
            center,
            friction,
            rolling_friction,
            restitution,
            sensor,
            layer,
            mask,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Collider>(entity).map(ColliderRef::observe)
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Collider>(entity);
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        kind == ReferenceKind::Mesh && self.mesh.as_ref().is_some_and(|mesh| mesh.as_str() == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_branches_match_the_runtime_fields_of_every_shape() {
        for shape in [
            ShapeKind::Sphere,
            ShapeKind::Cuboid,
            ShapeKind::Capsule,
            ShapeKind::Mesh,
        ] {
            let mut held = ColliderRef::new();
            held.shape = shape;
            let mut observed = SceneComponent::runtime(&held)
                .object_fields("the collider runtime")
                .unwrap()
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>();
            let condition = SPEC
                .observed_conditions
                .iter()
                .find(|condition| condition.field == "shape")
                .expect("the collider observes its branches through its shape");
            let branch = condition
                .branches
                .iter()
                .find(|branch| branch.value == shape.name())
                .expect("every shape declares its observed branch");
            let mut expected = SPEC
                .observed_fields
                .iter()
                .map(|name| String::from(*name))
                .collect::<Vec<_>>();
            expected.extend(branch.fields.iter().map(|name| String::from(*name)));
            assert_eq!(observed, expected, "shape {}", shape.name());
            for other in condition
                .branches
                .iter()
                .filter(|other| other.value != shape.name())
            {
                for field in other.fields {
                    if !branch.fields.contains(field) {
                        assert!(
                            !observed.iter().any(|name| name == field),
                            "shape {} omits branch field {field}",
                            shape.name(),
                        );
                    }
                }
            }
            observed.sort();
            observed.dedup();
            assert_eq!(observed.len(), expected.len(), "shape {}", shape.name());
        }
    }
}

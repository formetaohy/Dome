use crate::assets::Assets;
use crate::body::BodyRef;
use crate::collider::{ColliderRef, ShapeKind};
use crate::component::NodeComponents;
use crate::component::{SceneComponent, component_access};
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_physics::{ALL_LAYERS, BodyKind, Collider, DEFAULT_ROLLING_FRICTION, LAYER_COUNT};
use dome_scene::MeshId;
use dome_scene::Scene;
use dome_scene::field::{no_axis, number, with_axis};
use dome_scene::valid_id;
use dome_scene::{
    ComponentField, ComponentSpec, EnumDomain, FieldDefault, FieldRange, ObjectFields,
    ObservedBranch, ObservedCondition, Reach, ReferenceKind, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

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
    objects: &[],
    domains: &[EnumDomain {
        name: "collider_shape",
        values: ShapeKind::NAMES,
    }],
    fields: &[
        ComponentField::required("shape")
            .text()
            .domain("collider_shape"),
        ComponentField::default("mesh", FieldDefault::Text(""))
            .text()
            .reference(ReferenceKind::Mesh)
            .allow_empty(),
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
    observed_derived: &[],
    observed_conditions: OBSERVED_CONDITIONS,
    reach: Reach::None,
};

component_access!(
    ColliderRef;
    "shape": |held: &ColliderRef| Some(Value::Text(String::from(held.shape.name()))) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider shape")?;
        let name = value.text()?;
        held.shape = ShapeKind::of(name).ok_or_else(|| format!("the collider holds the shape {name}"))?;
        Ok(if held.shape == ShapeKind::Mesh {
            Effect::Structure
        } else {
            Effect::Value
        })
    }),
    "mesh": |held: &ColliderRef| Some(Value::Text(held.mesh.as_ref().map_or(String::new(), |mesh| mesh.as_str().to_owned()))) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider mesh")?;
        let id = value.text()?;
        held.mesh = if id.is_empty() {
            None
        } else {
            if !valid_id(id) {
                return Err(format!("the collider mesh holds the id {id}"));
            }
            Some(MeshId::new(id))
        };
        Ok(if held.shape == ShapeKind::Mesh {
            Effect::Structure
        } else {
            Effect::Value
        })
    }),
    "radius": |held: &ColliderRef| Some(Value::Number(held.radius)) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider radius")?;
        held.radius = number(value, "the collider radius")?;
        Ok(Effect::Value)
    }),
    "half_extents": |held: &ColliderRef| Some(Value::Vector(held.half_extents)) => Some(|held: &mut ColliderRef, axis, value| {
        held.half_extents = with_axis(held.half_extents, axis, value, "the collider half extents")?;
        Ok(Effect::Value)
    }),
    "half_height": |held: &ColliderRef| Some(Value::Number(held.half_height)) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider half height")?;
        held.half_height = number(value, "the collider half height")?;
        Ok(Effect::Value)
    }),
    "center": |held: &ColliderRef| Some(Value::Vector(held.center)) => Some(|held: &mut ColliderRef, axis, value| {
        held.center = with_axis(held.center, axis, value, "the collider center")?;
        Ok(Effect::Value)
    }),
    "friction": |held: &ColliderRef| Some(Value::Number(held.friction)) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider friction")?;
        held.friction = number(value, "the collider friction")?;
        Ok(Effect::Value)
    }),
    "rolling_friction": |held: &ColliderRef| Some(Value::Number(held.rolling_friction)) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider rolling friction")?;
        held.rolling_friction = number(value, "the collider rolling friction")?;
        Ok(Effect::Value)
    }),
    "restitution": |held: &ColliderRef| Some(Value::Number(held.restitution)) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider restitution")?;
        held.restitution = number(value, "the collider restitution")?;
        Ok(Effect::Value)
    }),
    "sensor": |held: &ColliderRef| Some(Value::Bool(held.sensor)) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider sensor")?;
        held.sensor = value.boolean()?;
        Ok(Effect::Value)
    }),
    "layer": |held: &ColliderRef| Some(Value::Number(f32::from(held.layer))) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider layer")?;
        held.layer = SPEC.whole("layer", value, "the collider")?;
        Ok(Effect::Value)
    }),
    "mask": |held: &ColliderRef| Some(Value::Number(f32::from(held.mask))) => Some(|held: &mut ColliderRef, axis, value| {
        no_axis(axis, "the collider mask")?;
        held.mask = SPEC.whole("mask", value, "the collider")?;
        Ok(Effect::Value)
    }),
);

impl SceneComponent for ColliderRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<Collider>()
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
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let shape = fields.take_enum("shape", ShapeKind::of)?;
        let mesh = fields.take_optional_reference("mesh")?.map(MeshId::new);
        let radius = fields.take_number("radius")?;
        let half_extents = Vec3::from_array(fields.take_vector::<3>("half_extents")?);
        let half_height = fields.take_number("half_height")?;
        let center = Vec3::from_array(fields.take_vector::<3>("center")?);
        let friction = fields.take_number("friction")?;
        let rolling_friction = fields.take_number("rolling_friction")?;
        let restitution = fields.take_number("restitution")?;
        let sensor = fields.take_bool("sensor")?;
        let layer = u16::try_from(fields.take_whole("layer")?)
            .expect("the collider layer range fits a u16");
        let mask =
            u16::try_from(fields.take_whole("mask")?).expect("the collider mask range fits a u16");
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

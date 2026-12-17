use crate::SceneNode;
use crate::assets::Assets;
use crate::body::BodyRef;
use crate::component::NodeComponents;
use crate::component::{SceneComponent, component_access};
use crate::install::NodeMap;
use crate::joint::JointRef;
use dome_ecs::{AuthoredTransform, Entity, LocalTransform, Parent, World};
use dome_math::{Mat4, Transform, Vec3};
use dome_physics::{BodyKind, Coordinate, Joint, JointKind};
use dome_scene::NodeId;
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, number, with_axis};
use dome_scene::valid_id;
use dome_scene::{
    ComponentField, ComponentSpec, EnumDomain, FieldDefault, FieldMetadata, FieldRange, FieldType,
    ObjectFields, Reach, ReferenceKind, RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;
use std::collections::BTreeSet;
use std::f32::consts::PI;

static RUNTIME_FIELDS: &[RuntimeField] = &[RuntimeField::writable_number(
    "motor_speed",
    FieldRange::finite(),
)];
static OBSERVED_FIELDS: &[&str] = &[
    "other",
    "kind",
    "anchor",
    "other_anchor",
    "axis",
    "rest_length",
    "collide",
    "limit",
    "lower",
    "upper",
    "cone",
    "motor",
    "motor_speed",
    "motor_force",
    "position",
    "swing",
];
static OBSERVED_DERIVED: &[FieldMetadata<'static>] = &[
    FieldMetadata {
        name: "position",
        kind: FieldType::Number,
        range: Some(FieldRange::finite()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "swing",
        kind: FieldType::Number,
        range: Some(FieldRange::finite()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "joint",
    required: false,
    objects: &[],
    domains: &[EnumDomain {
        name: "joint_kind",
        values: JointKind::NAMES,
    }],
    fields: &[
        ComponentField::default("other", FieldDefault::Text(""))
            .text()
            .reference(ReferenceKind::Node)
            .allow_empty(),
        ComponentField::required("kind").text().domain("joint_kind"),
        ComponentField::required("anchor").vector(FieldRange::finite(), VectorSize::Three),
        ComponentField::required("other_anchor").vector(FieldRange::finite(), VectorSize::Three),
        ComponentField::required("axis").vector(FieldRange::finite(), VectorSize::Three),
        ComponentField::required("rest_length").number(FieldRange::non_negative()),
        ComponentField::required("collide").boolean(),
        ComponentField::required("limit").boolean(),
        ComponentField::required("lower").number(FieldRange::finite()),
        ComponentField::required("upper").number(FieldRange::finite()),
        ComponentField::required("cone").number(FieldRange::between(0.0, 180.0)),
        ComponentField::required("motor").boolean(),
        ComponentField::required("motor_speed").number(FieldRange::finite()),
        ComponentField::required("motor_force").number(FieldRange::positive()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: OBSERVED_DERIVED,
    observed_conditions: &[],
    reach: Reach::None,
};

component_access!(
    JointRef;
    "other": |held: &JointRef| Some(Value::Text(held.other.as_ref().map_or(String::new(), |other| other.as_str().to_owned()))) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint other")?;
        let id = value.text()?;
        held.other = if id.is_empty() {
            None
        } else {
            if !valid_id(id) {
                return Err(format!("the joint other holds the id {id}"));
            }
            Some(NodeId::new(id))
        };
        Ok(Effect::Value)
    }),
    "kind": |held: &JointRef| Some(Value::Text(String::from(held.kind.name()))) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint kind")?;
        let name = value.text()?;
        held.kind = JointKind::of(name).ok_or_else(|| format!("the joint holds the kind {name}"))?;
        Ok(Effect::Value)
    }),
    "anchor": |held: &JointRef| Some(Value::Vector(held.anchor)) => Some(|held: &mut JointRef, axis, value| {
        held.anchor = with_axis(held.anchor, axis, value, "the joint anchor")?;
        Ok(Effect::Value)
    }),
    "other_anchor": |held: &JointRef| Some(Value::Vector(held.other_anchor)) => Some(|held: &mut JointRef, axis, value| {
        held.other_anchor = with_axis(held.other_anchor, axis, value, "the joint other anchor")?;
        Ok(Effect::Value)
    }),
    "axis": |held: &JointRef| Some(Value::Vector(held.axis)) => Some(|held: &mut JointRef, axis, value| {
        held.axis = with_axis(held.axis, axis, value, "the joint axis")?;
        Ok(Effect::Value)
    }),
    "rest_length": |held: &JointRef| Some(Value::Number(held.rest_length)) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint rest length")?;
        held.rest_length = number(value, "the joint rest length")?;
        Ok(Effect::Value)
    }),
    "collide": |held: &JointRef| Some(Value::Bool(held.collide)) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint collide")?;
        held.collide = value.boolean()?;
        Ok(Effect::Value)
    }),
    "limit": |held: &JointRef| Some(Value::Bool(held.limit)) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint limit")?;
        held.limit = value.boolean()?;
        Ok(Effect::Value)
    }),
    "lower": |held: &JointRef| Some(Value::Number(angle_of(held.primary(), held.lower))) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint lower limit")?;
        held.lower = angle_to(held.primary(), number(value, "the joint lower limit")?);
        Ok(Effect::Value)
    }),
    "upper": |held: &JointRef| Some(Value::Number(angle_of(held.primary(), held.upper))) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint upper limit")?;
        held.upper = angle_to(held.primary(), number(value, "the joint upper limit")?);
        Ok(Effect::Value)
    }),
    "cone": |held: &JointRef| Some(Value::Number(degrees(held.cone))) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint cone")?;
        held.cone = radians(number(value, "the joint cone")?);
        Ok(Effect::Value)
    }),
    "motor": |held: &JointRef| Some(Value::Bool(held.motor)) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint motor")?;
        held.motor = value.boolean()?;
        Ok(Effect::Value)
    }),
    "motor_speed": |held: &JointRef| Some(Value::Number(angle_of(held.primary(), held.motor_speed))) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint motor speed")?;
        held.motor_speed = angle_to(held.primary(), number(value, "the joint motor speed")?);
        Ok(Effect::Value)
    }),
    "motor_force": |held: &JointRef| Some(Value::Number(held.motor_force)) => Some(|held: &mut JointRef, axis, value| {
        no_axis(axis, "the joint motor force")?;
        held.motor_force = number(value, "the joint motor force")?;
        Ok(Effect::Value)
    }),
    "position": |held: &JointRef| Some(Value::Number(angle_of(held.primary(), held.position))) => None,
    "swing": |held: &JointRef| Some(Value::Number(degrees(held.swing))) => None,
);

impl SceneComponent for JointRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access
            .write_world()
            .declare_component_write::<Joint>()
            .read_resource::<NodeMap>()
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        let Some(other) = &self.other else {
            return;
        };
        let other = world
            .resource::<NodeMap>()
            .expect("a scene installs the nodes its components name")
            .entity(other.as_str());
        let first_rotation = world_matrix(world, entity).rotation();
        let second_rotation = world_matrix(world, other).rotation();
        let joint = match self.kind {
            JointKind::Fixed => Joint::fixed(
                other,
                self.anchor,
                self.other_anchor,
                first_rotation,
                second_rotation,
            ),
            JointKind::Spherical => Joint::spherical(
                other,
                self.anchor,
                self.other_anchor,
                self.axis,
                first_rotation,
                second_rotation,
            ),
            JointKind::Hinge => {
                let axis = first_rotation.rotate_vec3(self.axis.normalize());
                let other_axis = second_rotation.inverse().rotate_vec3(axis);
                Joint::hinge(
                    other,
                    self.anchor,
                    self.other_anchor,
                    self.axis,
                    other_axis,
                    first_rotation,
                    second_rotation,
                )
            }
            JointKind::Prismatic => {
                let axis = first_rotation.rotate_vec3(self.axis.normalize());
                let other_axis = second_rotation.inverse().rotate_vec3(axis);
                Joint::prismatic(
                    other,
                    self.anchor,
                    self.other_anchor,
                    self.axis,
                    other_axis,
                    first_rotation,
                    second_rotation,
                )
            }
            JointKind::Distance => {
                Joint::distance(other, self.anchor, self.other_anchor, self.rest_length)
            }
        };
        let joint = match (self.limit, self.motor) {
            (false, false) => joint,
            (true, false) => joint.with_limit(self.lower, self.upper),
            (false, true) => joint.with_motor(self.motor_speed, self.motor_force),
            (true, true) => joint
                .with_limit(self.lower, self.upper)
                .with_motor(self.motor_speed, self.motor_force),
        };
        let joint = if self.kind == JointKind::Spherical && self.cone > 0.0 {
            joint.with_cone(self.cone)
        } else {
            joint
        };
        world.insert(entity, joint.with_collide(self.collide));
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        if matches!(
            self.kind,
            JointKind::Hinge | JointKind::Prismatic | JointKind::Spherical
        ) && self.axis.length_squared() <= 0.0
        {
            return Err(format!("the joint {node} holds an axis of no direction"));
        }
        if self.cone > 0.0 && self.kind != JointKind::Spherical {
            return Err(format!(
                "the joint {node} holds a cone of a {} joint",
                self.kind.name(),
            ));
        }
        if self.limit {
            if self.primary().is_none() {
                return Err(format!(
                    "the joint {node} limits no coordinate of a {} joint",
                    self.kind.name(),
                ));
            }
            if self.lower > self.upper {
                return Err(format!(
                    "the joint {node} holds the limits {} to {}",
                    self.lower, self.upper,
                ));
            }
            let span: std::ops::RangeInclusive<f32> = match self.primary() {
                Some(Coordinate::Twist) => -PI..=PI,
                Some(Coordinate::Swing) => 0.0..=PI,
                _ => f32::NEG_INFINITY..=f32::INFINITY,
            };
            if !span.contains(&self.lower) || !span.contains(&self.upper) {
                return Err(format!(
                    "the joint {node} holds the limits {} to {} outside its coordinate",
                    self.lower, self.upper,
                ));
            }
        }
        if self.motor && self.primary().is_none() {
            return Err(format!(
                "the joint {node} drives no coordinate of a {} joint",
                self.kind.name(),
            ));
        }
        let self_index = scene
            .node_index(node)
            .ok_or_else(|| format!("the scene holds no node {node}"))?;
        for component in ["body", "joint", "collider"] {
            if scene.ancestors_hold(self_index, component) {
                return Err(format!(
                    "the joint {node} sits under the {component} of a parent",
                ));
            }
        }
        let Some(other) = &self.other else {
            return Ok(());
        };
        if other.as_str() == node {
            return Err(format!("the joint {node} joins itself"));
        }
        other.validate(scene, &format!("the other of joint {node}"))?;
        for id in [node, other.as_str()] {
            let index = scene
                .node_index(id)
                .ok_or_else(|| format!("the scene holds no node {id}"))?;
            for component in ["body", "joint", "collider"] {
                if scene.ancestors_hold(index, component) {
                    return Err(format!(
                        "the joint {node} joins the node {id}, which sits under the {component} of a parent",
                    ));
                }
            }
            let held = &scene.nodes()[index];
            if held
                .component::<BodyRef>()
                .is_some_and(|body| body.kind == BodyKind::Dynamic)
                && !super::effectively_hidden(scene, index)
                && !super::holds_visible_collider(scene, index)
            {
                return Err(format!(
                    "the joint {node} joins the dynamic node {id}, which holds no visible collider",
                ));
            }
        }
        Ok(())
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::new())
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let other = fields.take_optional_reference("other")?.map(NodeId::new);
        let kind = fields.take_enum("kind", JointKind::of)?;
        let anchor = Vec3::from_array(fields.take_vector::<3>("anchor")?);
        let other_anchor = Vec3::from_array(fields.take_vector::<3>("other_anchor")?);
        let axis = Vec3::from_array(fields.take_vector::<3>("axis")?);
        let rest_length = fields.take_number("rest_length")?;
        let collide = fields.take_bool("collide")?;
        let limit = fields.take_bool("limit")?;
        let lower = angle_field(&mut fields, kind, "lower")?;
        let upper = angle_field(&mut fields, kind, "upper")?;
        let cone = radians(fields.take_number("cone")?);
        let motor = fields.take_bool("motor")?;
        let motor_speed = angle_field(&mut fields, kind, "motor_speed")?;
        let motor_force = fields.take_number("motor_force")?;
        fields.done()?;
        Ok(Self {
            other,
            kind,
            anchor,
            other_anchor,
            axis,
            rest_length,
            collide,
            limit,
            lower,
            upper,
            cone,
            motor,
            motor_speed,
            motor_force,
            position: 0.0,
            swing: 0.0,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        let joint = *world.get::<Joint>(entity)?;
        let other = world.get::<SceneNode>(joint.other())?;
        let primary = primary(joint.kind());
        let limit = primary.and_then(|coordinate| joint.limit(coordinate));
        let cone = joint.limit(Coordinate::Swing);
        let motor = primary.and_then(|coordinate| joint.motor(coordinate));
        Some(Self {
            other: Some(NodeId::new(other.id.clone())),
            kind: joint.kind(),
            anchor: joint.anchor(),
            other_anchor: joint.other_anchor(),
            axis: joint.axis(),
            rest_length: joint.rest_length(),
            collide: joint.collide(),
            limit: limit.is_some(),
            lower: limit.map_or(0.0, |limit| limit.lower()),
            upper: limit.map_or(0.0, |limit| limit.upper()),
            cone: cone.map_or(0.0, |limit| limit.upper()),
            motor: motor.is_some(),
            motor_speed: motor.map_or(0.0, |motor| motor.speed()),
            motor_force: motor.map_or(0.0, |motor| motor.force()),
            position: primary.map_or(0.0, |coordinate| joint.value(coordinate)),
            swing: joint.value(Coordinate::Swing),
        })
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Joint>(entity);
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut joint = *world
            .get::<Joint>(entity)
            .ok_or_else(|| format!("the runtime node {} holds no joint", entity.index()))?;
        match field {
            "motor_speed" => {
                no_axis(axis, "the joint motor speed")?;
                let coordinate = primary(joint.kind())
                    .ok_or_else(|| String::from("the joint carries no coordinate to drive"))?;
                if joint.motor(coordinate).is_none() {
                    return Err(String::from("the joint holds no motor"));
                }
                let speed = number(value, "the joint motor speed")?;
                joint.set_motor_speed(angle_to(Some(coordinate), speed));
            }
            _ => return Err(format!("the runtime joint holds no property {field}")),
        }
        world.insert(entity, joint);
        Ok(())
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        kind == ReferenceKind::Node
            && self
                .other
                .as_ref()
                .is_some_and(|other| other.as_str() == id)
    }

    fn binds<'a>(&'a self, _scene: &'a Scene) -> Vec<&'a str> {
        self.other.iter().map(|other| other.as_str()).collect()
    }

    fn remap(&mut self, prefix: &str) {
        if let Some(other) = &self.other {
            self.other = Some(NodeId::new(format!("{prefix}{other}")));
        }
    }

    fn remap_runtime(&mut self, prefix: &str, nodes: &BTreeSet<String>) {
        if let Some(other) = &self.other
            && nodes.contains(other.as_str())
        {
            self.other = Some(NodeId::new(format!("{prefix}{other}")));
        }
    }
}

fn world_matrix(world: &World, entity: Entity) -> Mat4 {
    let mut chain = Vec::new();
    let mut at = Some(entity);
    while let Some(current) = at {
        chain.push(current);
        at = world.get::<Parent>(current).map(Parent::entity);
    }
    let mut matrix = Mat4::IDENTITY;
    for current in chain.into_iter().rev() {
        let transform = world
            .get::<LocalTransform>(current)
            .map(|held| held.0)
            .or_else(|| world.get::<AuthoredTransform>(current).map(|held| held.0))
            .unwrap_or(Transform::IDENTITY);
        matrix = matrix * transform.matrix();
    }
    matrix
}

fn angle_field(fields: &mut ObjectFields, kind: JointKind, name: &str) -> Result<f32, String> {
    Ok(angle_to(primary(kind), fields.take_number(name)?))
}

fn degrees(value: f32) -> f32 {
    value.to_degrees()
}

fn radians(value: f32) -> f32 {
    value.to_radians()
}

fn angle_of(coordinate: Option<Coordinate>, value: f32) -> f32 {
    match coordinate {
        Some(coordinate) if coordinate.angular() => value.to_degrees(),
        _ => value,
    }
}

fn angle_to(coordinate: Option<Coordinate>, value: f32) -> f32 {
    match coordinate {
        Some(coordinate) if coordinate.angular() => value.to_radians(),
        _ => value,
    }
}

fn primary(kind: JointKind) -> Option<Coordinate> {
    kind.coordinates().first().copied()
}

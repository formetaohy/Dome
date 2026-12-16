use crate::SceneNode;
use crate::assets::Assets;
use crate::body::BodyRef;
use crate::component::NodeComponents;
use crate::component::SceneComponent;
use crate::install::NodeMap;
use crate::joint::JointRef;
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_physics::{BodyKind, Coordinate, Joint, JointKind};
use dome_scene::NodeId;
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, no_axis, number, vector_toml, with_axis};
use dome_scene::valid_id;
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldDefault, FieldRange, Reach, ReferenceKind,
    RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::{Toml, floats};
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

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "joint",
    required: false,
    fields: &[
        ComponentField::default("other", FieldDefault::Text(""))
            .text()
            .reference(ReferenceKind::Node),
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
    observed_conditions: &[],
    reach: Reach::None,
};

impl SceneComponent for JointRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "other" => Value::Text(
                self.other
                    .as_ref()
                    .map_or(String::new(), |other| other.as_str().to_owned()),
            ),
            "kind" => Value::Text(String::from(self.kind.name())),
            "anchor" => Value::Vector(self.anchor),
            "other_anchor" => Value::Vector(self.other_anchor),
            "axis" => Value::Vector(self.axis),
            "rest_length" => Value::Number(self.rest_length),
            "collide" => Value::Bool(self.collide),
            "limit" => Value::Bool(self.limit),
            "lower" => Value::Number(angle_of(self.primary(), self.lower)),
            "upper" => Value::Number(angle_of(self.primary(), self.upper)),
            "cone" => Value::Number(degrees(self.cone)),
            "motor" => Value::Bool(self.motor),
            "motor_speed" => Value::Number(angle_of(self.primary(), self.motor_speed)),
            "motor_force" => Value::Number(self.motor_force),
            "position" => Value::Number(angle_of(self.primary(), self.position)),
            "swing" => Value::Number(degrees(self.swing)),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        match field {
            "other" => {
                no_axis(axis, "the joint other")?;
                let id = value.text()?;
                self.other = if id.is_empty() {
                    None
                } else {
                    if !valid_id(id) {
                        return Err(format!("the joint other holds the id {id}"));
                    }
                    Some(NodeId::new(id))
                };
            }
            "kind" => {
                no_axis(axis, "the joint kind")?;
                let name = value.text()?;
                self.kind = JointKind::of(name)
                    .ok_or_else(|| format!("the joint holds the kind {name}"))?;
            }
            "anchor" => {
                let anchor = with_axis(self.anchor, axis, value, "the joint anchor")?;
                SPEC.check_vector("anchor", anchor, "the joint")?;
                self.anchor = anchor;
            }
            "other_anchor" => {
                let anchor = with_axis(self.other_anchor, axis, value, "the joint other anchor")?;
                SPEC.check_vector("other_anchor", anchor, "the joint")?;
                self.other_anchor = anchor;
            }
            "axis" => {
                let direction = with_axis(self.axis, axis, value, "the joint axis")?;
                SPEC.check_vector("axis", direction, "the joint")?;
                self.axis = direction;
            }
            "rest_length" => {
                no_axis(axis, "the joint rest length")?;
                let length = number(value, "the joint rest length")?;
                SPEC.check_number("rest_length", length, "the joint")?;
                self.rest_length = length;
            }
            "collide" => {
                no_axis(axis, "the joint collide")?;
                self.collide = value.boolean()?;
            }
            "limit" => {
                no_axis(axis, "the joint limit")?;
                self.limit = value.boolean()?;
            }
            "lower" => {
                no_axis(axis, "the joint lower limit")?;
                let limit = number(value, "the joint lower limit")?;
                SPEC.check_number("lower", limit, "the joint")?;
                self.lower = angle_to(self.primary(), limit);
            }
            "upper" => {
                no_axis(axis, "the joint upper limit")?;
                let limit = number(value, "the joint upper limit")?;
                SPEC.check_number("upper", limit, "the joint")?;
                self.upper = angle_to(self.primary(), limit);
            }
            "cone" => {
                no_axis(axis, "the joint cone")?;
                let cone = number(value, "the joint cone")?;
                SPEC.check_number("cone", cone, "the joint")?;
                self.cone = radians(cone);
            }
            "motor" => {
                no_axis(axis, "the joint motor")?;
                self.motor = value.boolean()?;
            }
            "motor_speed" => {
                no_axis(axis, "the joint motor speed")?;
                let speed = number(value, "the joint motor speed")?;
                SPEC.check_number("motor_speed", speed, "the joint")?;
                self.motor_speed = angle_to(self.primary(), speed);
            }
            "motor_force" => {
                no_axis(axis, "the joint motor force")?;
                let force = number(value, "the joint motor force")?;
                SPEC.check_number("motor_force", force, "the joint")?;
                self.motor_force = force;
            }
            _ => return Err(format!("the joint holds no property {field}")),
        }
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            (
                "other",
                Toml::string(self.other.as_ref().map_or("", |other| other.as_str())),
            ),
            ("kind", Toml::string(self.kind.name())),
            ("anchor", vector_toml(self.anchor.to_array())),
            ("other_anchor", vector_toml(self.other_anchor.to_array())),
            ("axis", vector_toml(self.axis.to_array())),
            ("rest_length", Toml::from(self.rest_length)),
            ("collide", Toml::boolean(self.collide)),
            ("limit", Toml::boolean(self.limit)),
            ("lower", Toml::from(angle_of(self.primary(), self.lower))),
            ("upper", Toml::from(angle_of(self.primary(), self.upper))),
            ("cone", Toml::from(degrees(self.cone))),
            ("motor", Toml::boolean(self.motor)),
            (
                "motor_speed",
                Toml::from(angle_of(self.primary(), self.motor_speed)),
            ),
            ("motor_force", Toml::from(self.motor_force)),
        ])
    }

    fn observed(&self) -> Toml {
        Toml::object([
            (
                "other",
                Toml::string(self.other.as_ref().map_or("", |other| other.as_str())),
            ),
            ("kind", Toml::string(self.kind.name())),
            ("anchor", vector_toml(self.anchor.to_array())),
            ("other_anchor", vector_toml(self.other_anchor.to_array())),
            ("axis", vector_toml(self.axis.to_array())),
            ("rest_length", Toml::from(self.rest_length)),
            ("collide", Toml::boolean(self.collide)),
            ("limit", Toml::boolean(self.limit)),
            ("lower", Toml::from(angle_of(self.primary(), self.lower))),
            ("upper", Toml::from(angle_of(self.primary(), self.upper))),
            ("cone", Toml::from(degrees(self.cone))),
            ("motor", Toml::boolean(self.motor)),
            (
                "motor_speed",
                Toml::from(angle_of(self.primary(), self.motor_speed)),
            ),
            ("motor_force", Toml::from(self.motor_force)),
            (
                "position",
                Toml::from(angle_of(self.primary(), self.position)),
            ),
            ("swing", Toml::from(degrees(self.swing))),
        ])
    }

    fn install(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        let Some(other) = &self.other else {
            return;
        };
        let first = scene
            .node_index(node)
            .expect("a joint installs on a node of its scene");
        let second = scene
            .node_index(other.as_str())
            .expect("a joint names a node of its scene");
        let first = scene.world_matrix(first);
        let second = scene.world_matrix(second);
        let first_rotation = first.rotation();
        let second_rotation = second.rotation();
        let other = world
            .resource::<NodeMap>()
            .expect("a scene installs the nodes its components name")
            .entity(other.as_str());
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
        let what = format!("the joint of node {node}");
        SPEC.check_vector("anchor", self.anchor, &what)?;
        SPEC.check_vector("other_anchor", self.other_anchor, &what)?;
        SPEC.check_vector("axis", self.axis, &what)?;
        if matches!(
            self.kind,
            JointKind::Hinge | JointKind::Prismatic | JointKind::Spherical
        ) && self.axis.length_squared() <= 0.0
        {
            return Err(format!("the joint {node} holds an axis of no direction"));
        }
        SPEC.check_number("rest_length", self.rest_length, &what)?;
        SPEC.check_number("cone", degrees(self.cone), &what)?;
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
            SPEC.check_number("lower", angle_of(self.primary(), self.lower), &what)?;
            SPEC.check_number("upper", angle_of(self.primary(), self.upper), &what)?;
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
        if self.motor {
            if self.primary().is_none() {
                return Err(format!(
                    "the joint {node} drives no coordinate of a {} joint",
                    self.kind.name(),
                ));
            }
            SPEC.check_number(
                "motor_speed",
                angle_of(self.primary(), self.motor_speed),
                &what,
            )?;
            SPEC.check_number("motor_force", self.motor_force, &what)?;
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
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let other = {
            let value = fields.take("other")?;
            let id = value.string_value(&format!("the other of {what}"))?;
            if id.is_empty() {
                None
            } else {
                if !valid_id(&id) {
                    return Err(format!("{what} holds the other id {id}"));
                }
                Some(NodeId::new(id))
            }
        };
        let kind = fields
            .take("kind")?
            .string_value(&format!("the kind of {what}"))?;
        let kind = JointKind::of(&kind).ok_or_else(|| format!("{what} holds the kind {kind}"))?;
        let anchor = Vec3::from_array(floats::<3>(
            fields.take("anchor")?,
            &format!("the anchor of {what}"),
        )?);
        let other_anchor = Vec3::from_array(floats::<3>(
            fields.take("other_anchor")?,
            &format!("the other anchor of {what}"),
        )?);
        let axis = Vec3::from_array(floats::<3>(
            fields.take("axis")?,
            &format!("the axis of {what}"),
        )?);
        let rest_length = fields
            .take("rest_length")?
            .f32_value(&format!("the rest length of {what}"))?;
        let collide = fields
            .take("collide")?
            .boolean_value(&format!("the collide of {what}"))?;
        let limit = fields
            .take("limit")?
            .boolean_value(&format!("the limit of {what}"))?;
        let lower = angle_field(&mut fields, kind, "lower", "lower limit", what)?;
        let upper = angle_field(&mut fields, kind, "upper", "upper limit", what)?;
        let cone = radians(
            fields
                .take("cone")?
                .f32_value(&format!("the cone of {what}"))?,
        );
        let motor = fields
            .take("motor")?
            .boolean_value(&format!("the motor of {what}"))?;
        let motor_speed = angle_field(&mut fields, kind, "motor_speed", "motor speed", what)?;
        let motor_force = fields
            .take("motor_force")?
            .f32_value(&format!("the motor force of {what}"))?;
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
}

fn angle_field(
    fields: &mut ComponentFields,
    kind: JointKind,
    name: &str,
    field: &str,
    what: &str,
) -> Result<f32, String> {
    Ok(angle_to(
        primary(kind),
        fields
            .take(name)?
            .f32_value(&format!("the {field} of {what}"))?,
    ))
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

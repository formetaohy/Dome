use crate::assets::Assets;
use crate::character::CharacterRef;
use crate::component::SceneComponent;
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_physics::{Character, Collider};
use dome_scene::Scene;
use dome_scene::field::{Axis, finite, no_axis, number, vector_toml, with_axis};
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldRange, Reach, RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[
    RuntimeField::writable_vector("velocity", FieldRange::finite(), VectorSize::Three),
    RuntimeField::read_only_boolean("grounded"),
    RuntimeField::read_only_vector("ground_normal", FieldRange::finite(), VectorSize::Three),
];
static OBSERVED_FIELDS: &[&str] = &["velocity", "grounded", "ground_normal"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "character",
    required: false,
    fields: &[
        ComponentField::required("radius").number(FieldRange::positive()),
        ComponentField::required("half_height").number(FieldRange::non_negative()),
        ComponentField::required("step_height").number(FieldRange::non_negative()),
        ComponentField::required("max_slope").number(FieldRange::between(0.0, 90.0)),
        ComponentField::required("snap_distance").number(FieldRange::non_negative()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: &[],
    reach: Reach::None,
};

impl SceneComponent for CharacterRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "radius" => Value::Number(self.radius),
            "half_height" => Value::Number(self.half_height),
            "step_height" => Value::Number(self.step_height),
            "max_slope" => Value::Number(self.max_slope),
            "snap_distance" => Value::Number(self.snap_distance),
            "velocity" => Value::Vector(self.velocity),
            "grounded" => Value::Bool(self.grounded),
            "ground_normal" => Value::Vector(self.ground_normal),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        match field {
            "radius" => {
                no_axis(axis, "the character radius")?;
                let radius = number(value, "the character radius")?;
                SPEC.check_number("radius", radius, "the character")?;
                self.radius = radius;
            }
            "half_height" => {
                no_axis(axis, "the character half height")?;
                let half_height = number(value, "the character half height")?;
                SPEC.check_number("half_height", half_height, "the character")?;
                self.half_height = half_height;
            }
            "step_height" => {
                no_axis(axis, "the character step height")?;
                let step_height = number(value, "the character step height")?;
                SPEC.check_number("step_height", step_height, "the character")?;
                self.step_height = step_height;
            }
            "max_slope" => {
                no_axis(axis, "the character slope")?;
                let slope = number(value, "the character slope")?;
                SPEC.check_number("max_slope", slope, "the character")?;
                self.max_slope = slope;
            }
            "snap_distance" => {
                no_axis(axis, "the character snap distance")?;
                let snap_distance = number(value, "the character snap distance")?;
                SPEC.check_number("snap_distance", snap_distance, "the character")?;
                self.snap_distance = snap_distance;
            }
            _ => return Err(format!("the character holds no property {field}")),
        }
        Ok(Effect::Value)
    }

    fn authored(&self) -> Toml {
        Toml::object([
            ("radius", Toml::from(self.radius)),
            ("half_height", Toml::from(self.half_height)),
            ("step_height", Toml::from(self.step_height)),
            ("max_slope", Toml::from(self.max_slope)),
            ("snap_distance", Toml::from(self.snap_distance)),
        ])
    }

    fn observed(&self) -> Toml {
        self.authored()
    }

    fn runtime(&self) -> Toml {
        Toml::object([
            ("velocity", vector_toml(self.velocity.to_array())),
            ("grounded", Toml::boolean(self.grounded)),
            ("ground_normal", vector_toml(self.ground_normal.to_array())),
        ])
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        let character = self.character();
        world.insert(entity, Collider::new(character.shape()));
        world.insert(entity, character);
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        let what = format!("the character of node {node}");
        for (field, value) in [
            ("radius", self.radius),
            ("half_height", self.half_height),
            ("step_height", self.step_height),
            ("max_slope", self.max_slope),
            ("snap_distance", self.snap_distance),
        ] {
            SPEC.check_number(field, value, &what)?;
        }
        if self.step_height >= 2.0 * (self.radius + self.half_height) {
            return Err(format!("the character of node {node} steps above itself",));
        }
        let index = scene
            .node_index(node)
            .ok_or_else(|| format!("the scene holds no node {node}"))?;
        let held = &scene.nodes()[index];
        if held.parent.is_some() {
            return Err(format!("the character of node {node} follows its parent",));
        }
        for component in ["body", "joint", "collider", "animation"] {
            if held.has_component(component) || scene.subtree_holds(index, component) {
                return Err(format!(
                    "the character of node {node} shares its transform with a {component}",
                ));
            }
        }
        let scale = scene.transform(index).scale;
        let tolerance = 1e-4 * scale.x.abs().max(scale.y.abs()).max(scale.z.abs());
        if !(scale.x > 0.0
            && (scale.x - scale.y).abs() <= tolerance
            && (scale.x - scale.z).abs() <= tolerance)
        {
            return Err(format!(
                "the character of node {node} holds the scale {scale:?}",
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
                "the character of node {node} holds the scale {scale:?}",
            ));
        }
        Ok(())
    }

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self::default())
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let radius = fields
            .take("radius")?
            .f32_value(&format!("the radius of {what}"))?;
        let half_height = fields
            .take("half_height")?
            .f32_value(&format!("the half height of {what}"))?;
        let step_height = fields
            .take("step_height")?
            .f32_value(&format!("the step height of {what}"))?;
        let max_slope = fields
            .take("max_slope")?
            .f32_value(&format!("the slope of {what}"))?;
        let snap_distance = fields
            .take("snap_distance")?
            .f32_value(&format!("the snap distance of {what}"))?;
        fields.done()?;
        Ok(Self {
            radius,
            half_height,
            step_height,
            max_slope,
            snap_distance,
            velocity: Vec3::ZERO,
            grounded: false,
            ground_normal: Vec3::ZERO,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Character>(entity).map(CharacterRef::observe)
    }

    fn remove(world: &mut World, entity: Entity) {
        if world.contains::<Character>(entity) {
            world.remove::<Collider>(entity);
        }
        world.remove::<Character>(entity);
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        let mut character = world
            .get_mut::<Character>(entity)
            .ok_or_else(|| format!("the runtime node {} holds no character", entity.index()))?;
        match field {
            "velocity" => {
                let velocity =
                    with_axis(character.velocity(), axis, value, "the character velocity")?;
                finite(velocity, "the character velocity")?;
                character.set_velocity(velocity);
            }
            _ => return Err(format!("the runtime character holds no property {field}")),
        }
        Ok(())
    }
}

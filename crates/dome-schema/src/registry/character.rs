use crate::assets::Assets;
use crate::character::CharacterRef;
use crate::component::{SceneComponent, component_access};
use dome_ecs::{Entity, World};
use dome_math::Vec3;
use dome_physics::{Character, Collider};
use dome_scene::Scene;
use dome_scene::field::{Axis, no_axis, number, with_axis};
use dome_scene::{
    ComponentField, ComponentSpec, FieldRange, ObjectFields, Reach, RuntimeField, VectorSize,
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
    objects: &[],
    domains: &[],
    fields: &[
        ComponentField::required("radius").number(FieldRange::positive()),
        ComponentField::required("half_height").number(FieldRange::non_negative()),
        ComponentField::required("step_height").number(FieldRange::non_negative()),
        ComponentField::required("max_slope").number(FieldRange::between(0.0, 90.0)),
        ComponentField::required("snap_distance").number(FieldRange::non_negative()),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::None,
};

component_access!(
    CharacterRef;
    "radius": |held: &CharacterRef| Some(Value::Number(held.radius)) => Some(|held: &mut CharacterRef, axis, value| {
        no_axis(axis, "the character radius")?;
        held.radius = number(value, "the character radius")?;
        Ok(Effect::Value)
    }),
    "half_height": |held: &CharacterRef| Some(Value::Number(held.half_height)) => Some(|held: &mut CharacterRef, axis, value| {
        no_axis(axis, "the character half height")?;
        held.half_height = number(value, "the character half height")?;
        Ok(Effect::Value)
    }),
    "step_height": |held: &CharacterRef| Some(Value::Number(held.step_height)) => Some(|held: &mut CharacterRef, axis, value| {
        no_axis(axis, "the character step height")?;
        held.step_height = number(value, "the character step height")?;
        Ok(Effect::Value)
    }),
    "max_slope": |held: &CharacterRef| Some(Value::Number(held.max_slope)) => Some(|held: &mut CharacterRef, axis, value| {
        no_axis(axis, "the character slope")?;
        held.max_slope = number(value, "the character slope")?;
        Ok(Effect::Value)
    }),
    "snap_distance": |held: &CharacterRef| Some(Value::Number(held.snap_distance)) => Some(|held: &mut CharacterRef, axis, value| {
        no_axis(axis, "the character snap distance")?;
        held.snap_distance = number(value, "the character snap distance")?;
        Ok(Effect::Value)
    }),
    "velocity": |held: &CharacterRef| Some(Value::Vector(held.velocity)) => None,
    "grounded": |held: &CharacterRef| Some(Value::Bool(held.grounded)) => None,
    "ground_normal": |held: &CharacterRef| Some(Value::Vector(held.ground_normal)) => None,
);

impl SceneComponent for CharacterRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access
            .write_world()
            .declare_component_write::<Collider>()
            .declare_component_write::<Character>()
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
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let radius = fields.take_number("radius")?;
        let half_height = fields.take_number("half_height")?;
        let step_height = fields.take_number("step_height")?;
        let max_slope = fields.take_number("max_slope")?;
        let snap_distance = fields.take_number("snap_distance")?;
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
                character.set_velocity(velocity);
            }
            _ => return Err(format!("the runtime character holds no property {field}")),
        }
        Ok(())
    }
}

use dome_ecs::{AuthoredTransform, Entity, LocalTransform, World, propagate_step};
use dome_math::Transform;
use dome_scene::Value;
use dome_scene::field::{Axis, euler, vector_toml};
use dome_toml::Toml;

pub fn split(path: &str) -> (&str, Option<Axis>) {
    dome_scene::field::split(path)
}

pub fn read(world: &World, entity: Entity, field: &str) -> Option<Value> {
    let transform = world.get::<LocalTransform>(entity)?.0;
    Some(match field {
        "translation" => Value::Vector(transform.translation),
        "rotation" => Value::Vector(euler(transform.rotation)),
        "scale" => Value::Vector(transform.scale),
        _ => return None,
    })
}

pub fn observe(world: &World, entity: Entity) -> Option<Toml> {
    let transform = world.get::<LocalTransform>(entity)?.0;
    Some(Toml::object([
        ("translation", vector_toml(transform.translation.to_array())),
        (
            "rotation",
            vector_toml(euler(transform.rotation).to_array()),
        ),
        ("scale", vector_toml(transform.scale.to_array())),
    ]))
}

pub fn write(
    world: &mut World,
    entity: Entity,
    field: &str,
    axis: Option<Axis>,
    value: &Value,
) -> Result<(), String> {
    let mut local = world
        .get::<LocalTransform>(entity)
        .copied()
        .ok_or_else(|| {
            format!(
                "the runtime node {} holds no local transform",
                entity.index()
            )
        })?;
    dome_scene::transform::write(&mut local.0, field, axis, value)?;
    world.insert(entity, local);
    propagate_step(world);
    Ok(())
}

pub fn install(world: &mut World, entity: Entity, transform: Transform) {
    world.insert(entity, AuthoredTransform(transform));
    world.insert(entity, LocalTransform(transform));
}

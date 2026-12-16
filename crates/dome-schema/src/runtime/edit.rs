use crate::SceneNode;
use crate::registry::Registry;
use dome_ecs::World;
use dome_scene::field::Axis;
use dome_scene::field::{axis_value, split};
use dome_scene::{ComponentSpec, RuntimeField, Schema, Value};

pub fn read_runtime_property(
    world: &World,
    registry: &Registry,
    node: &str,
    path: &str,
) -> Option<Value> {
    let entity = world
        .iter::<SceneNode>()
        .find(|(_, held)| held.id == node)
        .map(|(entity, _)| entity)?;
    let (component, rest) = path.split_once('.')?;
    if component == "transform" {
        let (field, axis) = crate::runtime::transform::split(rest);
        return crate::runtime::transform::read(world, entity, field)
            .and_then(|value| axis_value(value, axis));
    }
    let spec = registry.spec(component)?;
    let (field, axis, _) = resolve(spec, rest)?;
    let held = registry.observe(component, world, entity)?;
    axis_value(held.read(field)?, axis)
}

pub fn set_runtime_property(
    world: &mut World,
    registry: &Registry,
    node: &str,
    path: &str,
    value: &Value,
) -> Result<(), String> {
    let entity = world
        .iter::<SceneNode>()
        .find(|(_, held)| held.id == node)
        .map(|(entity, _)| entity)
        .ok_or_else(|| format!("the runtime holds no node {node}"))?;
    let (component, rest) = path
        .split_once('.')
        .ok_or_else(|| format!("the runtime node {node} holds no property {path}"))?;
    if component == "transform" {
        let (field, axis) = crate::runtime::transform::split(rest);
        crate::runtime::transform::write(world, entity, field, axis, value)?;
        return Ok(());
    }
    let spec = registry
        .spec(component)
        .ok_or_else(|| format!("the runtime node {node} holds no component {component}"))?;
    let (field, axis, runtime) = resolve(spec, rest)
        .ok_or_else(|| format!("the runtime node {node} holds no property {path}"))?;
    if !runtime.access.writable() {
        return Err(format!("the runtime property {path} is read-only"));
    }
    registry.write_world(component, world, entity, field, axis, value)
}

fn resolve<'a>(
    spec: &'static ComponentSpec,
    rest: &'a str,
) -> Option<(&'a str, Option<Axis>, &'static RuntimeField)> {
    if let Some(runtime) = spec.runtime_field(rest) {
        return Some((rest, None, runtime));
    }
    let (field, axis) = split(rest);
    spec.runtime_field(field)
        .map(|runtime| (field, axis, runtime))
}

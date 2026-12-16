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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::SceneComponent;
    use crate::install::NodeMap;
    use dome_ecs::{Entity, LocalTransform, World};
    use dome_math::Transform;
    use dome_scene::{ComponentField, ComponentFields, Effect, Reach, ReferenceKind, Scene};
    use dome_toml::Toml;
    use std::sync::Arc;

    static PROBE_RUNTIME: &[RuntimeField] =
        &[RuntimeField::writable_text("target").reference(ReferenceKind::Node)];
    static PROBE_SPEC: ComponentSpec = ComponentSpec {
        name: "probe",
        required: false,
        domains: &[],
        objects: &[],
        fields: &[ComponentField::required("target")
            .text()
            .reference(ReferenceKind::Node)],
        runtime_fields: PROBE_RUNTIME,
        observed_fields: &["target"],
        observed_derived: &[],
        observed_conditions: &[],
        reach: Reach::None,
    };

    #[derive(Clone, Debug, PartialEq)]
    struct Probe(String);

    impl dome_ecs::State for Probe {
        fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
            state.feed_text(self.0.as_str());
        }
    }

    impl SceneComponent for Probe {
        const SPEC: &'static ComponentSpec = &PROBE_SPEC;

        fn read(&self, field: &str) -> Option<Value> {
            (field == "target").then(|| Value::Text(self.0.clone()))
        }

        fn write(
            &mut self,
            field: &str,
            axis: Option<Axis>,
            value: &Value,
        ) -> Result<Effect, String> {
            if field != "target" {
                return Err(format!("the probe holds no property {field}"));
            }
            dome_scene::field::no_axis(axis, "the probe target")?;
            self.0 = String::from(value.text()?);
            Ok(Effect::Value)
        }

        fn install(
            &self,
            _scene: &Scene,
            _node: &str,
            world: &mut World,
            entity: Entity,
            _assets: &dyn crate::assets::Assets,
        ) {
            world.insert(entity, self.clone());
        }

        fn create(_scene: &Scene) -> Result<Self, String> {
            Ok(Self(String::new()))
        }

        fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
            let mut fields = ComponentFields::of(value, what, &PROBE_SPEC)?;
            let target = fields.take("target")?.string_value(what)?;
            fields.done()?;
            Ok(Self(target))
        }

        fn observe(world: &World, entity: Entity) -> Option<Self> {
            world.get::<Self>(entity).cloned()
        }

        fn remove(world: &mut World, entity: Entity) {
            world.remove::<Self>(entity);
        }

        fn write_world(
            world: &mut World,
            entity: Entity,
            field: &str,
            axis: Option<Axis>,
            value: &Value,
        ) -> Result<(), String> {
            let mut probe = world
                .get::<Self>(entity)
                .cloned()
                .ok_or_else(|| format!("the runtime node {} holds no probe", entity.index()))?;
            probe.write(field, axis, value)?;
            world.insert(entity, probe);
            Ok(())
        }
    }

    fn reference_fixture() -> (World, crate::Registry) {
        let scene = Arc::new(
            Scene::parse(
                "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\n[[nodes]]\nid = \"hero\"\n",
                ".",
                "the probe scene",
                Arc::new(crate::Registry::default()),
            )
            .expect("the prefab parses"),
        );
        let hero = {
            let mut world = World::new();
            let hero = world.spawn();
            (world, hero)
        };
        let (mut world, hero) = hero;
        world.insert(
            hero,
            crate::SceneNode {
                id: String::from("hero"),
            },
        );
        world.insert(hero, LocalTransform(Transform::IDENTITY));
        world.insert(hero, Probe(String::from("hero")));
        world.insert_resource(NodeMap::new(
            scene,
            Arc::from(vec![hero]),
            Arc::from(Vec::<(String, Entity)>::new()),
        ));
        let mut registry = crate::Registry::new();
        registry.register::<Probe>();
        (world, registry)
    }

    #[test]
    fn runtime_writes_validate_references_against_the_scene() {
        let (mut world, registry) = reference_fixture();
        let error = set_runtime_property(
            &mut world,
            &registry,
            "hero",
            "probe.target",
            &Value::Text(String::from("ghost")),
        )
        .expect_err("the scene holds no ghost node");
        assert!(error.contains("ghost"), "{error}");
        assert!(error.contains("does not hold"), "{error}");
        assert_eq!(
            read_runtime_property(&world, &registry, "hero", "probe.target"),
            Some(Value::Text(String::from("hero"))),
        );
        let error = set_runtime_property(
            &mut world,
            &registry,
            "hero",
            "probe.target",
            &Value::Text(String::from("bad id")),
        )
        .expect_err("an invalid reference id is rejected");
        assert!(error.contains("bad id"), "{error}");
        set_runtime_property(
            &mut world,
            &registry,
            "hero",
            "probe.target",
            &Value::Text(String::from("hero")),
        )
        .expect("the scene holds the referenced node");
        assert_eq!(
            read_runtime_property(&world, &registry, "hero", "probe.target"),
            Some(Value::Text(String::from("hero"))),
        );
        let Err(error) = set_runtime_property(
            &mut world,
            &registry,
            "hero",
            "probe.target",
            &Value::Text(String::new()),
        ) else {
            panic!("a non-nullable runtime reference rejects the empty id");
        };
        assert!(error.contains("target"), "{error}");
    }
}

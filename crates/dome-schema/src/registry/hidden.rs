use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_ecs::{Entity, Hidden, World};
use dome_scene::Scene;
use dome_scene::{ComponentSpec, ObjectFields, Reach};
use dome_toml::Toml;

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "hidden",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[],
    runtime_fields: &[],
    observed_fields: &[],
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::Node,
};

component_access!(Hidden;);

impl SceneComponent for Hidden {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<Hidden>()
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

    fn create(_scene: &Scene) -> Result<Self, String> {
        Ok(Self)
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let fields = ObjectFields::of_component(&SPEC, value, what)?;
        fields.done()?;
        Ok(Self)
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Self>(entity).copied()
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Self>(entity);
    }
}

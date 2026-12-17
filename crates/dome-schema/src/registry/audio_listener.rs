use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use dome_audio::AudioListener as Held;
use dome_ecs::{Entity, World};
use dome_scene::Scene;
use dome_scene::{ComponentSpec, ObjectFields, Reach};
use dome_toml::Toml;

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "audio_listener",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[],
    runtime_fields: &[],
    observed_fields: &[],
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::None,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioListenerRef;

component_access!(AudioListenerRef;);

impl SceneComponent for AudioListenerRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access.write_world().declare_component_write::<Held>()
    }

    fn install(
        &self,
        _scene: &Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        _assets: &dyn Assets,
    ) {
        world.insert(entity, Held);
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
        world.contains::<Held>(entity).then_some(Self)
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Held>(entity);
    }
}

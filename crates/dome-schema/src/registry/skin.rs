use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use crate::node::SkinRef;
use dome_ecs::Parent;
use dome_ecs::{Entity, World};
use dome_render::{Skin, SkinAnchor};
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::SkinId;
use dome_scene::{ComponentField, ComponentSpec, ObjectFields, Reach, ReferenceKind};
use dome_scene::{Effect, Value};
use dome_toml::Toml;

static OBSERVED_FIELDS: &[&str] = &["skin"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "skin",
    required: false,
    objects: &[],
    domains: &[],
    fields: &[ComponentField::required("skin")
        .text()
        .reference(ReferenceKind::Skin)],
    runtime_fields: &[],
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::Node,
};

component_access!(
    SkinRef;
    "skin": |held: &SkinRef| Some(Value::Text(String::from(held.skin.as_str()))) => Some(|held: &mut SkinRef, axis, value| {
        held.skin = SkinId::write(&held.skin, axis, value, "the skin of the component")?;
        Ok(Effect::Structure)
    }),
);

impl SceneComponent for SkinRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access
            .write_world()
            .declare_component_write::<Skin>()
            .declare_component_write::<SkinAnchor>()
            .read_component::<Parent>()
            .read_component::<crate::SceneNode>()
            .read_resource::<crate::install::NodeMap>()
    }

    fn install(
        &self,
        _scene: &dome_scene::Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        let data = assets.skin(self.skin.as_str(), node);
        let nodes = world
            .resource::<crate::install::NodeMap>()
            .expect("a scene installs the nodes its skin joints name")
            .clone();
        let prefix = world
            .get::<crate::node::SceneNode>(entity)
            .and_then(|held| held.id.strip_suffix(node))
            .map(str::to_owned)
            .unwrap_or_default();
        let joints = data.joints().iter().map(|joint| {
            (
                nodes.entity(&format!("{prefix}{}", joint.node().as_str())),
                joint.inverse_bind(),
            )
        });
        world.insert(entity, Skin::new(self.skin.as_str(), joints));
        let anchor = world.get::<Parent>(entity).and_then(|parent| {
            let host = world.get::<crate::node::SceneNode>(parent.entity())?;
            let suffix = node.strip_prefix(host.id.as_str())?;
            let at = suffix.strip_prefix("_i")?;
            (suffix.len() > 2 && at.bytes().all(|byte| byte.is_ascii_digit()))
                .then_some(parent.entity())
        });
        if let Some(anchor) = anchor {
            world.insert(entity, SkinAnchor(anchor));
        }
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        self.skin
            .validate(scene, &format!("the skin of node {node}"))
    }

    fn create(scene: &Scene) -> Result<Self, String> {
        let skin = scene
            .skins()
            .first()
            .ok_or_else(|| String::from("the scene holds no skin to deform"))?;
        Ok(Self::new(skin.id.as_str()))
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let skin = SkinId::new(fields.take_reference("skin")?);
        fields.done()?;
        Ok(Self { skin })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<Skin>(entity).map(|skin| Self {
            skin: SkinId::new(skin.source()),
        })
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<Skin>(entity);
        world.remove::<SkinAnchor>(entity);
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        kind == ReferenceKind::Skin && self.skin.as_str() == id
    }

    fn binds<'a>(&'a self, scene: &'a Scene) -> Vec<&'a str> {
        scene
            .skin(self.skin.as_str())
            .map(|entry| {
                entry
                    .asset
                    .joints()
                    .iter()
                    .map(|joint| joint.as_str())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn remap(&mut self, prefix: &str) {
        self.skin = SkinId::new(format!("{prefix}{}", self.skin.as_str()));
    }
}

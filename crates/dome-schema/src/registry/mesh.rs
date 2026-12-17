use crate::assets::Assets;
use crate::component::{SceneComponent, component_access};
use crate::node::{InstanceRef, MeshRef};
use dome_ecs::{Entity, MorphWeights, World};
use dome_math::Vec3;
use dome_render::{MaterialBinding, MeshInstance};
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, vector_toml, with_axis};
use dome_scene::{
    ComponentField, ComponentSpec, FieldDefault, FieldMetadata, FieldRange, FieldType, LengthRange,
    ObjectBinding, ObjectFields, ObjectSpec, Reach, ReferenceKind, RuntimeField, VectorSize,
};
use dome_scene::{Effect, Value};
use dome_scene::{MaterialId, MeshId};
use dome_toml::Toml;

static RUNTIME_FIELDS: &[RuntimeField] = &[RuntimeField::writable_vector(
    "tint",
    FieldRange::non_negative(),
    VectorSize::Three,
)];
static OBSERVED_FIELDS: &[&str] = &["tint"];

const MAX_INSTANCES: usize = 4096;

static INSTANCE_FIELDS: [FieldMetadata<'static>; 2] = [
    FieldMetadata {
        name: "transform",
        kind: FieldType::Object,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "tint",
        kind: FieldType::Vector(VectorSize::Three),
        range: Some(FieldRange::non_negative()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
];

fn instance_defaults() -> Toml {
    Toml::object([("transform", dome_scene::transform::defaults())])
}

static INSTANCE_SPEC: ObjectSpec = ObjectSpec {
    fields: &INSTANCE_FIELDS,
    required: &[],
    defaults: instance_defaults,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static OBJECTS: &[ObjectBinding] = &[ObjectBinding {
    field: "instances",
    name: "mesh.instance",
    spec: &INSTANCE_SPEC,
}];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "mesh",
    required: false,
    objects: OBJECTS,
    domains: &[],
    fields: &[
        ComponentField::required("mesh")
            .text()
            .reference(ReferenceKind::Mesh),
        ComponentField::required("material")
            .text()
            .reference(ReferenceKind::Material),
        ComponentField::required("tint").vector(FieldRange::non_negative(), VectorSize::Three),
        ComponentField::default("morph_weights", FieldDefault::Numbers(&[]))
            .numbers(FieldRange::finite(), LengthRange::at_most(4)),
        ComponentField::default("instances", FieldDefault::Objects)
            .objects(LengthRange::at_most(MAX_INSTANCES)),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_derived: &[],
    observed_conditions: &[],
    reach: Reach::Node,
};

fn instance_toml(instance: &InstanceRef) -> Toml {
    Toml::object([
        (
            "transform",
            Toml::object([
                (
                    "translation",
                    vector_toml(instance.transform.translation.to_array()),
                ),
                (
                    "rotation",
                    Toml::array(vec![
                        Toml::from(instance.transform.rotation.x),
                        Toml::from(instance.transform.rotation.y),
                        Toml::from(instance.transform.rotation.z),
                        Toml::from(instance.transform.rotation.w),
                    ]),
                ),
                ("scale", vector_toml(instance.transform.scale.to_array())),
            ]),
        ),
        ("tint", vector_toml(instance.tint.to_array())),
    ])
}

component_access!(
    MeshRef;
    "mesh": |held: &MeshRef| Some(Value::Text(String::from(held.mesh.as_str()))) => Some(|held: &mut MeshRef, axis, value| {
        held.mesh = MeshId::write(&held.mesh, axis, value, "the mesh of the component")?;
        Ok(Effect::Structure)
    }),
    "material": |held: &MeshRef| Some(Value::Text(String::from(held.material.as_str()))) => Some(|held: &mut MeshRef, axis, value| {
        held.material = MaterialId::write(&held.material, axis, value, "the material of the component")?;
        Ok(Effect::Structure)
    }),
    "tint": |held: &MeshRef| Some(Value::Vector(held.tint)) => Some(|held: &mut MeshRef, axis, value| {
        held.tint = with_axis(held.tint, axis, value, "the tint")?;
        Ok(Effect::Value)
    }),
    "morph_weights": |_held: &MeshRef| None => None,
    "instances": |_held: &MeshRef| None => None,
);

impl SceneComponent for MeshRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    const ACCESS: &'static [crate::component::FieldAccess<Self>] = ACCESS;

    fn world_access(access: dome_ecs::Access) -> dome_ecs::Access {
        access
            .write_world()
            .declare_component_write::<MeshInstance>()
            .declare_component_write::<MaterialBinding>()
            .declare_component_write::<MorphWeights>()
            .read_resource::<crate::install::NodeMap>()
    }

    fn derived(&self, field: &str) -> Option<Toml> {
        match field {
            "morph_weights" => self.morph_weights.map(|weights| {
                Toml::array(weights.iter().map(|value| Toml::from(*value)).collect())
            }),
            "instances" => (!self.instances.is_empty())
                .then(|| Toml::array(self.instances.iter().map(instance_toml).collect())),
            _ => None,
        }
    }

    fn install(
        &self,
        _scene: &dome_scene::Scene,
        _node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        assert!(
            self.instances.is_empty(),
            "a mesh component holding instances reaches install unexpanded"
        );
        let mesh = assets.mesh(self.mesh.as_str());
        let material = assets.material(self.material.as_str());
        world.insert(
            entity,
            MeshInstance {
                mesh,
                material,
                tint: self.tint,
            },
        );
        let animated = world
            .resource::<crate::install::NodeMap>()
            .and_then(|nodes| nodes.material_entity(self.material.as_str()));
        if let Some(animated) = animated {
            world.insert(animated, MaterialBinding(material));
        }
        if let Some(weights) = &self.morph_weights {
            world.insert(
                entity,
                MorphWeights {
                    value: *weights,
                    weight: 1.0,
                },
            );
        }
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        let what = format!("the mesh of node {node}");
        self.mesh.validate(scene, &what)?;
        self.material.validate(scene, &what)?;
        for (at, instance) in self.instances.iter().enumerate() {
            let what = format!("the instance {at} of the mesh of node {node}");
            ObjectFields::of(&INSTANCE_SPEC, instance_toml(instance), &what)?.canonical()?;
            dome_scene::transform::validate(&instance.transform)
                .map_err(|error| format!("{what} {error}"))?;
        }
        Ok(())
    }

    fn create(scene: &Scene) -> Result<Self, String> {
        let mesh = MeshId::new(
            scene
                .meshes()
                .first()
                .ok_or_else(|| String::from("the scene holds no mesh to render"))?
                .id
                .as_str(),
        );
        let material = MaterialId::new(
            scene
                .materials()
                .first()
                .ok_or_else(|| String::from("the scene holds no material to render"))?
                .id
                .as_str(),
        );
        Ok(Self {
            mesh,
            material,
            tint: Vec3::ONE,
            morph_weights: None,
            instances: Vec::new(),
        })
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = ObjectFields::of_component(&SPEC, value, what)?;
        let mesh = MeshId::new(fields.take_reference("mesh")?);
        let material = MaterialId::new(fields.take_reference("material")?);
        let tint = Vec3::from_array(fields.take_vector::<3>("tint")?);
        let morph_weights = {
            let values = fields.take_numbers("morph_weights")?;
            if values.is_empty() {
                None
            } else {
                let mut held = [0.0f32; 4];
                held[..values.len()].copy_from_slice(&values);
                Some(held)
            }
        };
        let instances = fields
            .take_array("instances")?
            .into_iter()
            .enumerate()
            .map(|(at, item)| {
                let what = format!("instance {at} of {what}");
                let mut instance = ObjectFields::of(&INSTANCE_SPEC, item, &what)?;
                let transform = dome_scene::transform::parse(
                    instance.take("transform")?,
                    &format!("the transform of {what}"),
                )?;
                let tint = match instance.take_optional_vector::<3>("tint")? {
                    Some(tint) => Vec3::from_array(tint),
                    None => tint,
                };
                instance.done()?;
                Ok(InstanceRef { transform, tint })
            })
            .collect::<Result<Vec<_>, String>>()?;
        fields.done()?;
        Ok(Self {
            mesh,
            material,
            tint,
            morph_weights,
            instances,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<MeshInstance>(entity).map(|instance| Self {
            mesh: MeshId::default(),
            material: MaterialId::default(),
            tint: instance.tint,
            morph_weights: world.get::<MorphWeights>(entity).map(|held| held.value),
            instances: Vec::new(),
        })
    }

    fn remove(world: &mut World, entity: Entity) {
        world.remove::<MeshInstance>(entity);
        world.remove::<MorphWeights>(entity);
    }

    fn references(&self, kind: ReferenceKind, id: &str) -> bool {
        (kind == ReferenceKind::Mesh && self.mesh.as_str() == id)
            || (kind == ReferenceKind::Material && self.material.as_str() == id)
    }

    fn write_world(
        world: &mut World,
        entity: Entity,
        field: &str,
        axis: Option<Axis>,
        value: &Value,
    ) -> Result<(), String> {
        if field != "tint" {
            return Err(format!("the runtime mesh holds no property {field}"));
        }
        let mut instance = *world
            .get::<MeshInstance>(entity)
            .ok_or_else(|| format!("the runtime node {} renders no mesh", entity.index()))?;
        instance.tint = with_axis(instance.tint, axis, value, "the tint")?;
        world.insert(entity, instance);
        Ok(())
    }
}

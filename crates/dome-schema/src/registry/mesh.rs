use crate::assets::Assets;
use crate::component::SceneComponent;
use crate::node::{InstanceRef, MeshRef};
use dome_ecs::{Entity, MorphWeights, World};
use dome_math::{Transform, Vec3};
use dome_render::{MaterialBinding, MeshInstance};
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, non_negative, vector_toml, with_axis};
use dome_scene::{
    ComponentField, ComponentFields, ComponentSpec, FieldDefault, Reach, ReferenceKind,
    RuntimeField,
};
use dome_scene::{Effect, Value};
use dome_scene::{MaterialId, MeshId};
use dome_toml::{Fields, Toml, floats};

static RUNTIME_FIELDS: &[RuntimeField] = &[RuntimeField::writable("tint")];
static OBSERVED_FIELDS: &[&str] = &["tint"];

const MAX_INSTANCES: usize = 4096;

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "mesh",
    required: false,
    fields: &[
        ComponentField::required("mesh"),
        ComponentField::required("material"),
        ComponentField::required("tint"),
        ComponentField::default("morph_weights", FieldDefault::Numbers(&[])),
        ComponentField::default("instances", FieldDefault::Numbers(&[])),
    ],
    runtime_fields: RUNTIME_FIELDS,
    observed_fields: OBSERVED_FIELDS,
    observed_conditions: &[],
    reach: Reach::Node,
};

impl SceneComponent for MeshRef {
    const SPEC: &'static ComponentSpec = &SPEC;

    fn read(&self, field: &str) -> Option<Value> {
        Some(match field {
            "mesh" => Value::Text(String::from(self.mesh.as_str())),
            "material" => Value::Text(String::from(self.material.as_str())),
            "tint" => Value::Vector(self.tint),
            _ => return None,
        })
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        match field {
            "mesh" => {
                self.mesh = MeshId::write(&self.mesh, axis, value, "the mesh of the component")?;
                Ok(Effect::Structure)
            }
            "material" => {
                self.material = MaterialId::write(
                    &self.material,
                    axis,
                    value,
                    "the material of the component",
                )?;
                Ok(Effect::Structure)
            }
            "tint" => {
                let tint = with_axis(self.tint, axis, value, "the tint")?;
                non_negative(tint, "the tint")?;
                self.tint = tint;
                Ok(Effect::Value)
            }
            _ => Err(format!("the mesh holds no property {field}")),
        }
    }

    fn authored(&self) -> Toml {
        let mut fields = vec![
            ("mesh", Toml::string(self.mesh.as_str())),
            ("material", Toml::string(self.material.as_str())),
            ("tint", vector_toml(self.tint.to_array())),
        ];
        if let Some(weights) = &self.morph_weights {
            fields.push((
                "morph_weights",
                Toml::array(weights.iter().map(|value| Toml::from(*value)).collect()),
            ));
        }
        if !self.instances.is_empty() {
            fields.push((
                "instances",
                Toml::array(
                    self.instances
                        .iter()
                        .map(|instance| {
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
                        })
                        .collect(),
                ),
            ));
        }
        Toml::object(fields)
    }

    fn observed(&self) -> Toml {
        self.authored()
    }

    fn runtime(&self) -> Toml {
        Toml::object([("tint", vector_toml(self.tint.to_array()))])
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
        self.mesh
            .validate(scene, &format!("the mesh of node {node}"))?;
        self.material
            .validate(scene, &format!("the material of node {node}"))?;
        non_negative(self.tint, &format!("the tint of node {node}"))?;
        for (at, instance) in self.instances.iter().enumerate() {
            non_negative(
                instance.tint,
                &format!("the tint of instance {at} of node {node}"),
            )?;
            dome_scene::transform::validate(&instance.transform).map_err(|error| {
                format!("the mesh of node {node} holds the instance {at} {error}")
            })?;
        }
        if let Some(weights) = &self.morph_weights
            && !weights.iter().all(|value| value.is_finite())
        {
            return Err(format!(
                "the mesh of node {node} holds a morph weight of no finite number"
            ));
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
        let mut fields = ComponentFields::of(value, what, &SPEC)?;
        let mesh = MeshId::parse(fields.take("mesh")?, &format!("the mesh of {what}"))?;
        let material =
            MaterialId::parse(fields.take("material")?, &format!("the material of {what}"))?;
        let tint = Vec3::from_array(floats::<3>(
            fields.take("tint")?,
            &format!("the tint of {what}"),
        )?);
        let morph_weights = {
            let items = fields
                .take("morph_weights")?
                .array_items(&format!("the morph weights of {what}"))?;
            if items.is_empty() {
                None
            } else if items.len() > 4 {
                return Err(format!(
                    "the mesh of {what} holds {} morph weights where one to four stand",
                    items.len()
                ));
            } else {
                let mut held = [0.0f32; 4];
                for (at, item) in items.into_iter().enumerate() {
                    held[at] = item.f32_value(&format!("the morph weight of {what}"))?;
                }
                if !held.iter().all(|value| value.is_finite()) {
                    return Err(format!(
                        "the mesh of {what} holds a morph weight of no finite number"
                    ));
                }
                Some(held)
            }
        };
        let instances = {
            let items = fields
                .take("instances")?
                .array_items(&format!("the instances of {what}"))?;
            if items.len() > MAX_INSTANCES {
                return Err(format!(
                    "the mesh of {what} holds {} instances where at most {MAX_INSTANCES} stand",
                    items.len(),
                ));
            }
            let mut held = Vec::with_capacity(items.len());
            for (at, item) in items.into_iter().enumerate() {
                let iwhat = format!("instance {at} of {what}");
                let mut ifields = Fields::of(item, &iwhat)?;
                let transform = match ifields.take("transform") {
                    Some(value) => {
                        dome_scene::transform::parse(value, &format!("the transform of {iwhat}"))?
                    }
                    None => Transform::IDENTITY,
                };
                let itint = match ifields.take("tint") {
                    Some(value) => {
                        Vec3::from_array(floats::<3>(value, &format!("the tint of {iwhat}"))?)
                    }
                    None => tint,
                };
                ifields.done()?;
                held.push(InstanceRef {
                    transform,
                    tint: itint,
                });
            }
            held
        };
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
        let tint = with_axis(instance.tint, axis, value, "the tint")?;
        non_negative(tint, "the tint")?;
        instance.tint = tint;
        world.insert(entity, instance);
        Ok(())
    }
}

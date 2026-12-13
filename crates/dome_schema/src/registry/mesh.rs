use crate::assets::Assets;
use crate::component::SceneComponent;
use crate::node::MeshRef;
use dome_ecs::{Entity, MorphWeights, World};
use dome_math::Vec3;
use dome_render::{MaterialBinding, MeshInstance};
use dome_scene::Scene;
use dome_scene::SceneValue;
use dome_scene::field::{Axis, non_negative, vector_toml, with_axis};
use dome_scene::{ComponentSpec, Reach, ReferenceKind};
use dome_scene::{Effect, Value};
use dome_scene::{MaterialId, MeshId};
use dome_toml::{Fields, Toml, floats};

static RUNTIME_FIELDS: &[&str] = &["tint"];

pub(crate) static SPEC: ComponentSpec = ComponentSpec {
    name: "mesh",
    required: false,
    runtime_fields: RUNTIME_FIELDS,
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
            world.insert(entity, MorphWeights(*weights));
        }
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        self.mesh
            .validate(scene, &format!("the mesh of node {node}"))?;
        self.material
            .validate(scene, &format!("the material of node {node}"))?;
        non_negative(self.tint, &format!("the tint of node {node}"))?;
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
        })
    }

    fn from_toml(value: Toml, what: &str) -> Result<Self, String> {
        let mut fields = Fields::of(value, what)?;
        let mesh = MeshId::parse(fields.need("mesh")?, &format!("the mesh of {what}"))?;
        let material =
            MaterialId::parse(fields.need("material")?, &format!("the material of {what}"))?;
        let tint = Vec3::from_array(floats::<3>(
            fields.need("tint")?,
            &format!("the tint of {what}"),
        )?);
        let morph_weights = match fields.take("morph_weights") {
            Some(value) => {
                let items = value.array_items(&format!("the morph weights of {what}"))?;
                if items.is_empty() || items.len() > 4 {
                    return Err(format!(
                        "the mesh of {what} holds {} morph weights where one to four stand",
                        items.len()
                    ));
                }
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
            None => None,
        };
        fields.done()?;
        Ok(Self {
            mesh,
            material,
            tint,
            morph_weights,
        })
    }

    fn observe(world: &World, entity: Entity) -> Option<Self> {
        world.get::<MeshInstance>(entity).map(|instance| Self {
            mesh: MeshId::default(),
            material: MaterialId::default(),
            tint: instance.tint,
            morph_weights: world.get::<MorphWeights>(entity).map(|held| held.0),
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

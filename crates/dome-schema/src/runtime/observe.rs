use crate::SceneNode;
use crate::registry::Registry;
use dome_ecs::World;
use dome_scene::Schema;
use dome_toml::Toml;

pub(crate) const FORMAT: &str = "dome_observe";
pub(crate) const DOCUMENT_FIELDS: &[&str] = &["format", "frames", "digest", "nodes", "materials"];
pub(crate) const NODE_REQUIRED_FIELDS: &[&str] = &["id", "entity"];

pub fn observe_document(world: &World, registry: &Registry, frames: u64, digest: u64) -> Toml {
    Toml::object([
        ("format", Toml::string(FORMAT)),
        ("frames", Toml::whole(frames)),
        ("digest", Toml::string(format!("{digest:016x}"))),
        ("nodes", observe_runtime(world, registry)),
        ("materials", crate::observe_materials(world)),
    ])
}

pub fn validate_observation(schema: &Toml, document: &Toml) -> Result<(), String> {
    let schema_fields = schema
        .clone()
        .object_fields("the schema")
        .map_err(|error| format!("the observation schema holds no fields: {error}"))?;
    let observe = schema_fields
        .into_iter()
        .find(|(name, _)| name == "observe")
        .ok_or_else(|| String::from("the schema holds no observe section"))?
        .1
        .object_fields("the observe schema")?;
    let declared = strings(&observe, "fields")?;
    let required = strings(&observe, "required_fields")?;
    let types = map(&observe, "types")?;
    let lengths = map(&observe, "lengths")?;
    let dimensions = map(&observe, "dimensions")?;
    let maps = map(&observe, "maps")?;
    let unions = map(&observe, "unions")?;
    let document_fields = document.clone().object_fields("the observation")?;
    for name in &required {
        if !document_fields.iter().any(|(key, _)| key == name) {
            return Err(format!("the observation holds no required field {name}"));
        }
    }
    for (name, value) in &document_fields {
        if !declared.iter().any(|held| held == name) {
            return Err(format!("the observation holds the unknown field {name}"));
        }
        let kind = types
            .iter()
            .find(|(held, _)| held == name)
            .ok_or_else(|| format!("the observe schema holds no type for {name}"))?
            .1
            .clone()
            .string_value(name)?;
        let metadata = Metadata {
            lengths: &lengths,
            dimensions: &dimensions,
            maps: &maps,
            unions: &unions,
        };
        metadata.check(&kind, value, &format!("the observation field {name}"))?;
    }
    Ok(())
}

struct Metadata<'a> {
    lengths: &'a [(String, Toml)],
    dimensions: &'a [(String, Toml)],
    maps: &'a [(String, Toml)],
    unions: &'a [(String, Toml)],
}

impl Metadata<'_> {
    fn check(&self, kind: &str, value: &Toml, what: &str) -> Result<(), String> {
        match kind {
            "number" => {
                value.clone().f32_value(what)?;
                Ok(())
            }
            "whole" => {
                value.clone().u64_value(what)?;
                Ok(())
            }
            "boolean" => {
                value.clone().boolean_value(what)?;
                Ok(())
            }
            "text" => {
                value.clone().string_value(what)?;
                Ok(())
            }
            "vector" => {
                let items = value.clone().array_items(what)?;
                let dimension = self
                    .dimensions
                    .iter()
                    .find(|(name, _)| what.ends_with(name))
                    .map(|(_, held)| held.clone().u64_value("a dimension"))
                    .transpose()?
                    .unwrap_or(items.len() as u64);
                if items.len() as u64 != dimension {
                    return Err(format!(
                        "{what} holds {} items where a vector holds {dimension}",
                        items.len()
                    ));
                }
                for item in items {
                    item.f32_value(what)?;
                }
                Ok(())
            }
            "numbers" => {
                let items = value.clone().array_items(what)?;
                self.check_length(items.len(), what)?;
                for item in items {
                    item.f32_value(what)?;
                }
                Ok(())
            }
            "texts" => {
                let items = value.clone().array_items(what)?;
                self.check_length(items.len(), what)?;
                for item in items {
                    item.string_value(what)?;
                }
                Ok(())
            }
            "object" => {
                value.clone().object_fields(what)?;
                Ok(())
            }
            "objects" => {
                let items = value.clone().array_items(what)?;
                self.check_length(items.len(), what)?;
                for item in items {
                    item.object_fields(what)?;
                }
                Ok(())
            }
            "map" => {
                let kinds = self
                    .maps
                    .iter()
                    .find(|(name, _)| what.ends_with(name))
                    .ok_or_else(|| format!("{what} holds no map metadata"))?
                    .1
                    .clone()
                    .array_items("map kinds")?;
                for (name, held) in value.clone().object_fields(what)? {
                    let entry = format!("the {name} of {what}");
                    if !kinds.iter().any(|kind| {
                        self.check(
                            &kind.clone().string_value("kind").unwrap_or_default(),
                            &held,
                            &entry,
                        )
                        .is_ok()
                    }) {
                        return Err(format!("{entry} matches no kind of {what}"));
                    }
                }
                Ok(())
            }
            "union" => {
                let kinds = self
                    .unions
                    .iter()
                    .find(|(name, _)| what.ends_with(name))
                    .ok_or_else(|| format!("{what} holds no union metadata"))?
                    .1
                    .clone()
                    .array_items("union kinds")?;
                if kinds.iter().any(|kind| {
                    self.check(
                        &kind.clone().string_value("kind").unwrap_or_default(),
                        value,
                        what,
                    )
                    .is_ok()
                }) {
                    Ok(())
                } else {
                    Err(format!("{what} matches no kind of its union"))
                }
            }
            "value" => dome_scene::Value::parse(value.clone(), what).map(|_| ()),
            other => Err(format!("{what} holds the unknown kind {other}")),
        }
    }

    fn check_length(&self, count: usize, what: &str) -> Result<(), String> {
        let Some((_, held)) = self
            .lengths
            .iter()
            .find(|(name, _)| what.ends_with(name.as_str()))
        else {
            return Ok(());
        };
        let fields = held.clone().object_fields("a length")?;
        let min = fields
            .iter()
            .find(|(name, _)| name == "min")
            .map(|(_, value)| value.clone().u64_value("min"))
            .transpose()?
            .unwrap_or(0) as usize;
        let max = fields
            .iter()
            .find(|(name, _)| name == "max")
            .map(|(_, value)| value.clone().u64_value("max"))
            .transpose()?;
        if count < min || max.is_some_and(|max| count as u64 > max) {
            return Err(format!("{what} holds {count} items outside its bounds"));
        }
        Ok(())
    }
}

fn strings(fields: &[(String, Toml)], key: &str) -> Result<Vec<String>, String> {
    let value = fields
        .iter()
        .find(|(name, _)| name == key)
        .ok_or_else(|| format!("the observe schema holds no {key}"))?
        .1
        .clone()
        .array_items(key)?;
    value
        .into_iter()
        .map(|item| item.string_value(key))
        .collect()
}

fn map(fields: &[(String, Toml)], key: &str) -> Result<Vec<(String, Toml)>, String> {
    let Some(value) = fields.iter().find(|(name, _)| name == key) else {
        return Ok(Vec::new());
    };
    value.1.clone().object_fields(key)
}

pub fn observe_runtime(world: &World, registry: &Registry) -> Toml {
    let mut nodes = world
        .iter::<SceneNode>()
        .map(|(entity, node)| {
            let mut fields = vec![
                (String::from("id"), Toml::string(node.id.as_str())),
                (String::from("entity"), Toml::from(entity.index())),
            ];
            if let Some(transform) = crate::runtime::transform::observe(world, entity) {
                fields.push((String::from("transform"), transform));
            }
            if let Some(world_transform) = crate::runtime::transform::observe_world(world, entity) {
                fields.push((String::from("world_transform"), world_transform));
            }
            for spec in registry.specs() {
                if let Some(component) = registry.observe(spec.name, world, entity) {
                    fields.push((String::from(spec.name), component.runtime()));
                }
            }
            (node.id.clone(), Toml::object(fields))
        })
        .collect::<Vec<_>>();
    nodes.sort_by(|left, right| left.0.cmp(&right.0));
    Toml::array(nodes.into_iter().map(|(_, node)| node).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Registry;
    use dome_ecs::{
        ColorOverride, IntensityOverride, LocalTransform, RangeOverride, SpotInnerOverride,
        SpotOuterOverride, propagate, set_parent,
    };
    use dome_math::{Transform, Vec3};
    use dome_render::{Camera, DirectionalLight, PointLight, SpotLight};

    fn observe_nodes(world: &World, registry: &Registry) -> Vec<(String, Vec<(String, Toml)>)> {
        observe_runtime(world, registry)
            .array_items("nodes")
            .unwrap()
            .into_iter()
            .map(|node| {
                let fields = node.object_fields("a node").unwrap();
                let id = find(&fields, "id").string_value("id").unwrap();
                (id, fields)
            })
            .collect()
    }

    fn find(fields: &[(String, Toml)], key: &str) -> Toml {
        fields
            .iter()
            .find(|(name, _)| name == key)
            .unwrap_or_else(|| panic!("the observed fields hold {key}"))
            .1
            .clone()
    }

    fn numbers(value: Toml) -> Vec<f32> {
        value
            .array_items("numbers")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("number").unwrap())
            .collect()
    }

    #[test]
    fn observation_reports_world_transform_and_effective_lights() {
        let mut world = World::new();
        let root = world.spawn();
        world.insert(
            root,
            SceneNode {
                id: String::from("root"),
            },
        );
        world.insert(
            root,
            LocalTransform(Transform::from_translation(Vec3::new(1.0, 0.0, 0.0))),
        );
        let lamp = world.spawn();
        world.insert(
            lamp,
            SceneNode {
                id: String::from("lamp"),
            },
        );
        world.insert(
            lamp,
            LocalTransform(Transform::from_translation(Vec3::new(0.0, 2.0, 0.0))),
        );
        world.insert(lamp, PointLight::new(Vec3::ONE, 10.0, 5.0));
        world.insert(
            lamp,
            IntensityOverride {
                value: 20.0,
                weight: 0.5,
            },
        );
        world.insert(
            lamp,
            ColorOverride {
                value: Vec3::new(1.0, 0.0, 0.0),
                weight: 0.5,
            },
        );
        world.insert(
            lamp,
            RangeOverride {
                value: 9.0,
                weight: 0.5,
            },
        );
        set_parent(&mut world, lamp, root);
        propagate(&mut world);
        let spot = world.spawn();
        world.insert(
            spot,
            SceneNode {
                id: String::from("spot"),
            },
        );
        world.insert(spot, SpotLight::new(Vec3::ONE, 4.0, 8.0, 0.2, 0.5));
        world.insert(
            spot,
            SpotInnerOverride {
                value: 0.49,
                weight: 1.0,
            },
        );
        world.insert(
            spot,
            SpotOuterOverride {
                value: 0.21,
                weight: 1.0,
            },
        );
        let sun = world.spawn();
        world.insert(
            sun,
            SceneNode {
                id: String::from("sun"),
            },
        );
        world.insert(sun, DirectionalLight::new(Vec3::ONE, 2.0, 100.0));
        world.insert(
            sun,
            IntensityOverride {
                value: 4.0,
                weight: 0.5,
            },
        );
        let registry = Registry::default();
        let nodes = observe_nodes(&world, &registry);
        let lamp_node = nodes
            .iter()
            .find(|(id, _)| id == "lamp")
            .expect("the lamp is observed")
            .1
            .clone();
        let world_transform = find(&lamp_node, "world_transform")
            .object_fields("world transform")
            .unwrap();
        assert_eq!(numbers(find(&world_transform, "w")), [1.0, 2.0, 0.0, 1.0]);
        let light = find(&lamp_node, "point_light")
            .object_fields("point light")
            .unwrap();
        assert_eq!(numbers(find(&light, "color")), [1.0, 0.5, 0.5]);
        assert_eq!(
            find(&light, "intensity").f32_value("intensity").unwrap(),
            15.0
        );
        assert_eq!(find(&light, "range").f32_value("range").unwrap(), 7.0);
        let spot_node = nodes
            .iter()
            .find(|(id, _)| id == "spot")
            .expect("the spot is observed")
            .1
            .clone();
        let light = find(&spot_node, "spot_light")
            .object_fields("spot light")
            .unwrap();
        let inner = find(&light, "inner").f32_value("inner").unwrap();
        let outer = find(&light, "outer").f32_value("outer").unwrap();
        assert!((inner - 0.21).abs() < 1e-6, "{inner}");
        assert!((outer - 0.21).abs() < 1e-6, "{outer}");
        let sun_node = nodes
            .iter()
            .find(|(id, _)| id == "sun")
            .expect("the sun is observed")
            .1
            .clone();
        let light = find(&sun_node, "directional_light")
            .object_fields("directional light")
            .unwrap();
        assert_eq!(
            find(&light, "intensity").f32_value("intensity").unwrap(),
            3.0
        );
    }

    #[test]
    fn observation_component_fields_follow_the_component_specs() {
        let mut world = World::new();
        let node = world.spawn();
        world.insert(
            node,
            SceneNode {
                id: String::from("hero"),
            },
        );
        world.insert(node, LocalTransform(Transform::IDENTITY));
        world.insert(node, Camera::new(1.0, 0.1, 100.0));
        world.insert(
            node,
            dome_physics::RigidBody::new(dome_physics::BodyKind::Dynamic),
        );
        world.insert(node, dome_physics::Character::default());
        let registry = Registry::default();
        let nodes = observe_nodes(&world, &registry);
        let hero = nodes
            .iter()
            .find(|(id, _)| id == "hero")
            .expect("the hero is observed")
            .1
            .clone();
        for component in ["camera", "body", "character"] {
            let section = find(&hero, component)
                .object_fields("a component section")
                .unwrap();
            let keys = section
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            let spec = registry
                .components()
                .iter()
                .find(|spec| spec.name == component)
                .expect("the registry holds the component");
            let expected = spec
                .observed_fields
                .iter()
                .map(|name| String::from(*name))
                .collect::<Vec<_>>();
            assert_eq!(keys, expected, "{component}");
        }
    }

    #[test]
    fn observation_reports_effective_materials() {
        use crate::NodeMap;
        use dome_ecs::Entity;
        use dome_material::{MaterialOverride, MaterialProperty};
        use dome_math::Vec4;
        use dome_scene::Scene;
        use std::sync::Arc;

        let registry = Arc::new(Registry::default());
        let text = "\
format = \"dome_scene\"
models = []
images = []
meshes = []
sounds = []
environments = []
animations = []
graphs = []

[[materials]]
id = \"paint\"
base_color = [0.2, 0.4, 0.6]
alpha = 1.0
alpha_mode = \"opaque\"
alpha_cutoff = 0.5
metallic = 0.1
roughness = 0.4
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]

[[nodes]]
id = \"camera\"
transform = { translation = [0.0, 1.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
";
        let scene = Arc::new(Scene::parse(text, ".", "the test scene", registry).unwrap());
        let mut world = World::new();
        let node = world.spawn();
        world.insert(node, Camera::new(1.0, 0.1, 100.0));
        let material = world.spawn();
        world.insert(
            material,
            MaterialOverride::new()
                .with_vector4(
                    MaterialProperty::BaseColor,
                    Vec4::new(1.0, 0.0, 0.0, 1.0).to_array(),
                    0.5,
                )
                .with_scalar(MaterialProperty::Metallic, 1.0, 0.5)
                .with_scalar(MaterialProperty::Roughness, 0.0, 0.5)
                .with_scalar(MaterialProperty::AttenuationDistance, 12.0, 0.5),
        );
        let entities: Arc<[Entity]> = Arc::from(vec![node]);
        let materials: Arc<[(String, Entity)]> = Arc::from(vec![(String::from("paint"), material)]);
        world.insert_resource(NodeMap::new(scene, entities, materials));
        let observed = crate::observe_materials(&world);
        let items = observed.array_items("materials").unwrap();
        assert_eq!(items.len(), 1);
        let fields = items[0].clone().object_fields("a material").unwrap();
        let expected = crate::runtime::material::fields();
        assert_eq!(
            fields
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(find(&fields, "id").string_value("id").unwrap(), "paint");
        assert_eq!(numbers(find(&fields, "base_color")), [0.6, 0.2, 0.3]);
        assert_eq!(find(&fields, "alpha").f32_value("alpha").unwrap(), 1.0);
        let metallic = find(&fields, "metallic").f32_value("metallic").unwrap();
        assert!((metallic - 0.55).abs() < 1e-6, "{metallic}");
        let roughness = find(&fields, "roughness").f32_value("roughness").unwrap();
        assert!((roughness - 0.2).abs() < 1e-6, "{roughness}");
        assert_eq!(
            find(&fields, "attenuation_distance")
                .f32_value("attenuation distance")
                .unwrap(),
            12.0
        );
    }

    enum MaterialTestValue {
        One(f32),
        Three([f32; 3]),
        Four([f32; 4]),
    }

    fn material_test_value(property: dome_material::MaterialProperty) -> MaterialTestValue {
        use dome_material::MaterialProperty as Property;
        match property {
            Property::BaseColor => MaterialTestValue::Four([0.1, 0.2, 0.3, 0.4]),
            Property::Emissive | Property::SheenColor | Property::AttenuationColor => {
                MaterialTestValue::Three([0.1, 0.2, 0.3])
            }
            Property::SpecularColor => MaterialTestValue::Three([0.2, 0.4, 0.6]),
            Property::EmissiveStrength
            | Property::Metallic
            | Property::Roughness
            | Property::Dispersion
            | Property::SheenRoughness
            | Property::Specular
            | Property::Clearcoat
            | Property::ClearcoatRoughness
            | Property::Iridescence
            | Property::Transmission
            | Property::Thickness => MaterialTestValue::One(0.5),
            Property::IridescenceIor => MaterialTestValue::One(1.6),
            Property::IridescenceThicknessMinimum => MaterialTestValue::One(50.0),
            Property::IridescenceThicknessMaximum => MaterialTestValue::One(200.0),
            Property::Ior => MaterialTestValue::One(2.0),
            Property::AttenuationDistance => MaterialTestValue::One(5.0),
        }
    }

    #[test]
    fn observation_blends_every_material_property_from_the_shared_table() {
        use crate::NodeMap;
        use dome_ecs::Entity;
        use dome_material::{MaterialOverride, MaterialProperty};
        use dome_scene::Scene;
        use std::sync::Arc;

        let text = "\
format = \"dome_scene\"
models = []
images = []
meshes = []
sounds = []
environments = []
animations = []
graphs = []
[[materials]]
id = \"paint\"
[[nodes]]
id = \"camera\"
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
";
        let scene = Arc::new(
            Scene::parse(text, ".", "the test scene", Arc::new(Registry::default())).unwrap(),
        );
        for property in MaterialProperty::ALL {
            let value = material_test_value(*property);
            let mut world = World::new();
            let node = world.spawn();
            let material = world.spawn();
            let overrides = match value {
                MaterialTestValue::One(value) => {
                    MaterialOverride::new().with_scalar(*property, value, 1.0)
                }
                MaterialTestValue::Three(values) => MaterialOverride::new().with_vector3(
                    *property,
                    Vec3::new(values[0], values[1], values[2]),
                    1.0,
                ),
                MaterialTestValue::Four(values) => {
                    MaterialOverride::new().with_vector4(*property, values, 1.0)
                }
            };
            world.insert(material, overrides);
            let entities: Arc<[Entity]> = Arc::from(vec![node]);
            let materials: Arc<[(String, Entity)]> =
                Arc::from(vec![(String::from("paint"), material)]);
            world.insert_resource(NodeMap::new(Arc::clone(&scene), entities, materials));
            let observed = crate::observe_materials(&world);
            let fields = observed
                .array_items("materials")
                .unwrap()
                .remove(0)
                .object_fields("a material")
                .unwrap();
            let factor = property.factor().name();
            match value {
                MaterialTestValue::One(value) => {
                    let held = fields
                        .iter()
                        .find(|(name, _)| name == factor)
                        .unwrap_or_else(|| panic!("the material observes {factor}"))
                        .1
                        .clone()
                        .f32_value(factor)
                        .unwrap();
                    assert!((held - value).abs() < 1e-5, "{}", property.gltf_name());
                }
                MaterialTestValue::Three(values) => {
                    let held = fields
                        .iter()
                        .find(|(name, _)| name == factor)
                        .unwrap_or_else(|| panic!("the material observes {factor}"))
                        .1
                        .clone()
                        .array_items(factor)
                        .unwrap()
                        .into_iter()
                        .map(|item| item.f32_value("lane").unwrap())
                        .collect::<Vec<_>>();
                    for (held, expected) in held.iter().zip(values) {
                        assert!((held - expected).abs() < 1e-5, "{}", property.gltf_name(),);
                    }
                }
                MaterialTestValue::Four(values) => {
                    assert_eq!(*property, MaterialProperty::BaseColor);
                    let color = fields
                        .iter()
                        .find(|(name, _)| name == "base_color")
                        .unwrap()
                        .1
                        .clone()
                        .array_items("base color")
                        .unwrap()
                        .into_iter()
                        .map(|item| item.f32_value("lane").unwrap())
                        .collect::<Vec<_>>();
                    for (held, expected) in color.iter().zip(&values[..3]) {
                        assert!((held - expected).abs() < 1e-5);
                    }
                    let alpha = fields
                        .iter()
                        .find(|(name, _)| name == "alpha")
                        .unwrap()
                        .1
                        .clone()
                        .f32_value("alpha")
                        .unwrap();
                    assert!((alpha - values[3]).abs() < 1e-5);
                }
            }
        }
    }
}

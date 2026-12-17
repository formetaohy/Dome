use super::observation::validate_observation;
use crate::{NodeMap, Registry, SchemaFragment};
use dome_ecs::{Entity, LocalTransform, World};
use dome_math::Transform;
use dome_render::Camera;
use dome_scene::{FieldMetadata, FieldRange, FieldType, LengthRange, Scene};
use dome_toml::Toml;
use std::sync::Arc;

fn replace(value: Toml, name: &str, replacement: Toml) -> Toml {
    let mut fields = value.object_fields("an object").unwrap();
    match fields.iter().position(|(key, _)| key == name) {
        Some(at) => fields[at].1 = replacement,
        None => fields.push((String::from(name), replacement)),
    }
    Toml::object(fields)
}

fn remove(value: Toml, name: &str) -> Toml {
    let mut fields = value.object_fields("an object").unwrap();
    fields.retain(|(key, _)| key != name);
    Toml::object(fields)
}

fn item(value: Toml, index: usize) -> Toml {
    value
        .array_items("an array")
        .unwrap()
        .into_iter()
        .nth(index)
        .unwrap_or_else(|| panic!("the array holds item {index}"))
}

fn replace_item(value: Toml, index: usize, replacement: Toml) -> Toml {
    let mut items = value.array_items("an array").unwrap();
    items[index] = replacement;
    Toml::array(items)
}

fn entry(value: &Toml, name: &str) -> Toml {
    value
        .clone()
        .object_fields("an object")
        .unwrap()
        .into_iter()
        .find(|(key, _)| key == name)
        .unwrap_or_else(|| panic!("the object holds {name}"))
        .1
}

fn with_node(valid: &Toml, nodes: &Toml, node: Toml) -> Toml {
    replace(valid.clone(), "nodes", replace_item(nodes.clone(), 0, node))
}

fn with_material(valid: &Toml, materials: &Toml, material: Toml) -> Toml {
    replace(
        valid.clone(),
        "materials",
        replace_item(materials.clone(), 0, material),
    )
}

fn valid_document(registry: &Arc<Registry>) -> Toml {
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
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
";
    let schema: Arc<dyn dome_scene::Schema> = Arc::clone(registry) as Arc<dyn dome_scene::Schema>;
    let scene = Arc::new(Scene::parse(text, ".", "the observation scene", schema).unwrap());
    let mut world = World::new();
    let node = world.spawn();
    world.insert(
        node,
        crate::SceneNode {
            id: String::from("hero"),
        },
    );
    world.insert(node, LocalTransform(Transform::IDENTITY));
    world.insert(node, Camera::new(1.0, 0.1, 100.0));
    let material = world.spawn();
    let entities: Arc<[Entity]> = Arc::from(vec![node]);
    let materials: Arc<[(String, Entity)]> = Arc::from(vec![(String::from("paint"), material)]);
    world.insert_resource(NodeMap::new(scene, entities, materials));
    crate::observe_document(&world, registry, 2, 0)
}

#[test]
fn observation_validation_recurses_into_nodes_materials_and_components() {
    let registry = Arc::new(Registry::default());
    let schema = registry.schema();
    let valid = valid_document(&registry);
    validate_observation(&schema, &valid).expect("the observed world validates");
    let reject = |document: Toml, wanted: &str| {
        let error = match validate_observation(&schema, &document) {
            Ok(()) => panic!("expected the observation to fail with {wanted}"),
            Err(error) => error,
        };
        assert!(error.contains(wanted), "expected {wanted} in {error}");
    };
    reject(
        replace(valid.clone(), "format", Toml::string("dome_other")),
        "format",
    );
    reject(remove(valid.clone(), "nodes"), "no required field nodes");
    let mut fields = valid.clone().object_fields("the observation").unwrap();
    fields.push((String::from("extra"), Toml::whole(1)));
    reject(Toml::object(fields), "unknown field extra");
    let nodes = entry(&valid, "nodes");
    let node = item(nodes.clone(), 0);
    reject(
        with_node(&valid, &nodes, remove(node.clone(), "entity")),
        "no required field entity",
    );
    reject(
        with_node(
            &valid,
            &nodes,
            replace(
                node.clone(),
                "ghost",
                Toml::object(std::iter::empty::<(&str, Toml)>()),
            ),
        ),
        "unknown field ghost",
    );
    let transform = entry(&node, "transform");
    reject(
        with_node(
            &valid,
            &nodes,
            replace(
                node.clone(),
                "transform",
                replace(
                    transform.clone(),
                    "translation",
                    Toml::array(vec![Toml::from(1.0), Toml::from(2.0)]),
                ),
            ),
        ),
        "vector holds 3",
    );
    let camera = entry(&node, "camera");
    reject(
        with_node(
            &valid,
            &nodes,
            replace(
                node.clone(),
                "camera",
                replace(camera.clone(), "vertical_fov", Toml::from(200.0)),
            ),
        ),
        "outside its range",
    );
    reject(
        with_node(
            &valid,
            &nodes,
            replace(node.clone(), "camera", remove(camera.clone(), "far")),
        ),
        "no required field far",
    );
    let materials = entry(&valid, "materials");
    let material = item(materials.clone(), 0);
    reject(
        with_material(
            &valid,
            &materials,
            replace(
                material.clone(),
                "base_color",
                Toml::array(vec![Toml::from(1.0), Toml::from(1.0)]),
            ),
        ),
        "vector holds 3",
    );
    reject(
        with_material(
            &valid,
            &materials,
            replace(material.clone(), "alpha_mode", Toml::string("blendish")),
        ),
        "alpha_mode",
    );
    reject(
        with_material(&valid, &materials, remove(material.clone(), "roughness")),
        "no required field roughness",
    );
    reject(
        with_material(
            &valid,
            &materials,
            replace(material.clone(), "extra", Toml::whole(1)),
        ),
        "unknown field extra",
    );
}

#[test]
fn observation_validation_checks_component_conditions() {
    let registry = Arc::new(Registry::default());
    let schema = registry.schema();
    let valid = valid_document(&registry);
    let nodes = entry(&valid, "nodes");
    let node = item(nodes.clone(), 0);
    let collider = Toml::object([
        ("shape", Toml::string("sphere")),
        (
            "center",
            Toml::array(vec![Toml::from(0.0), Toml::from(0.0), Toml::from(0.0)]),
        ),
        ("friction", Toml::from(0.5)),
        ("rolling_friction", Toml::from(0.0)),
        ("restitution", Toml::from(0.0)),
        ("sensor", Toml::boolean(false)),
        ("layer", Toml::whole(0)),
        ("mask", Toml::whole(65535)),
        ("radius", Toml::from(1.0)),
    ]);
    let with_collider = with_node(
        &valid,
        &nodes,
        replace(node.clone(), "collider", collider.clone()),
    );
    validate_observation(&schema, &with_collider).expect("the collider branch validates");
    let reject = |document: Toml, wanted: &str| {
        let error = match validate_observation(&schema, &document) {
            Ok(()) => panic!("expected the observation to fail with {wanted}"),
            Err(error) => error,
        };
        assert!(error.contains(wanted), "expected {wanted} in {error}");
    };
    reject(
        with_node(
            &valid,
            &nodes,
            replace(
                node.clone(),
                "collider",
                replace(collider.clone(), "radius", Toml::from(-1.0)),
            ),
        ),
        "outside its range",
    );
    reject(
        with_node(
            &valid,
            &nodes,
            replace(
                node.clone(),
                "collider",
                replace(
                    replace(collider.clone(), "shape", Toml::string("cuboid")),
                    "half_extents",
                    Toml::array(vec![Toml::from(1.0), Toml::from(1.0), Toml::from(1.0)]),
                ),
            ),
        ),
        "unknown field radius",
    );
    reject(
        with_node(
            &valid,
            &nodes,
            replace(
                node.clone(),
                "collider",
                replace(collider.clone(), "shape", Toml::string("triangle")),
            ),
        ),
        "collider_shape",
    );
    reject(
        with_node(
            &valid,
            &nodes,
            replace(node.clone(), "collider", remove(collider, "radius")),
        ),
        "no required field radius",
    );
}

#[test]
fn observation_validation_checks_extensions_lengths_maps_and_values() {
    let registry = Arc::new(Registry::default());
    let object = dome_scene::described_object(
        "observe.probe",
        &[
            FieldMetadata {
                name: "span",
                kind: FieldType::Numbers(LengthRange::between(1, 2)),
                range: Some(FieldRange::finite()),
                domain: None,
                references: &[],
                allow_empty: false,
            },
            FieldMetadata {
                name: "target",
                kind: FieldType::Text,
                range: None,
                domain: None,
                references: dome_scene::ReferenceKind::Node.slice(),
                allow_empty: false,
            },
            FieldMetadata {
                name: "choice",
                kind: FieldType::Union(&[FieldType::Number, FieldType::Bool]),
                range: None,
                domain: None,
                references: &[],
                allow_empty: false,
            },
            FieldMetadata {
                name: "parameters",
                kind: FieldType::Map(&[FieldType::Number, FieldType::Bool]),
                range: None,
                domain: None,
                references: &[],
                allow_empty: false,
            },
        ],
        &["span", "target", "choice", "parameters"],
        Toml::object(std::iter::empty::<(&str, Toml)>()),
    );
    let script = dome_scene::described_object(
        "observe.script",
        &[FieldMetadata {
            name: "globals",
            kind: FieldType::Map(&[FieldType::Any]),
            range: None,
            domain: None,
            references: &[],
            allow_empty: false,
        }],
        &["globals"],
        Toml::object(std::iter::empty::<(&str, Toml)>()),
    );
    let fragment = SchemaFragment::new(
        "probe",
        Toml::object(std::iter::empty::<(&str, Toml)>()),
        vec![object, script],
    )
    .with_observe([
        crate::ObserveField::new("probe", FieldType::Objects(LengthRange::any()))
            .optional()
            .with_object("observe.probe"),
        crate::ObserveField::new("scripts", FieldType::Objects(LengthRange::any()))
            .optional()
            .with_object("observe.script"),
    ]);
    let schema = registry.schema_with([fragment]);
    let valid = valid_document(&registry);
    let probe_item = Toml::object([
        ("span", Toml::array(vec![Toml::from(1.0), Toml::from(2.0)])),
        ("target", Toml::string("hero")),
        ("choice", Toml::boolean(true)),
        (
            "parameters",
            Toml::object([("speed", Toml::from(1.5)), ("looping", Toml::boolean(true))]),
        ),
    ]);
    let scripts_item = Toml::object([(
        "globals",
        Toml::object([
            ("ticks", Toml::whole(2)),
            (
                "pose",
                Toml::object([("x", Toml::from(1.0)), ("label", Toml::string("hero"))]),
            ),
            (
                "history",
                Toml::array(vec![
                    Toml::whole(1),
                    Toml::array(vec![Toml::boolean(false)]),
                ]),
            ),
        ]),
    )]);
    let document = |probe: Toml, scripts: Toml| {
        let mut fields = valid.clone().object_fields("the observation").unwrap();
        fields.push((String::from("probe"), Toml::array(vec![probe])));
        fields.push((String::from("scripts"), Toml::array(vec![scripts])));
        Toml::object(fields)
    };
    validate_observation(&schema, &document(probe_item.clone(), scripts_item.clone()))
        .expect("the extended observation validates");
    let reject = |document: Toml, wanted: &str| {
        let error = match validate_observation(&schema, &document) {
            Ok(()) => panic!("expected the observation to fail with {wanted}"),
            Err(error) => error,
        };
        assert!(error.contains(wanted), "expected {wanted} in {error}");
    };
    reject(
        document(
            replace(
                probe_item.clone(),
                "span",
                Toml::array(vec![Toml::from(1.0), Toml::from(2.0), Toml::from(3.0)]),
            ),
            scripts_item.clone(),
        ),
        "outside its bounds",
    );
    reject(
        document(
            replace(probe_item.clone(), "target", Toml::string("bad id")),
            scripts_item.clone(),
        ),
        "reference id bad id",
    );
    reject(
        document(
            replace(probe_item.clone(), "choice", Toml::string("bad")),
            scripts_item.clone(),
        ),
        "union",
    );
    reject(
        document(
            replace(
                probe_item.clone(),
                "parameters",
                Toml::object([("speed", Toml::string("fast"))]),
            ),
            scripts_item.clone(),
        ),
        "matches no kind",
    );
    reject(
        document(
            probe_item.clone(),
            replace(
                scripts_item.clone(),
                "globals",
                Toml::array(vec![Toml::whole(1)]),
            ),
        ),
        "holds an array where it holds a table",
    );
    reject(
        document(probe_item.clone(), remove(scripts_item.clone(), "globals")),
        "no required field globals",
    );
    reject(
        document(
            probe_item,
            replace(
                scripts_item,
                "globals",
                Toml::object([("broken", Toml::infinite())]),
            ),
        ),
        "f32",
    );
}

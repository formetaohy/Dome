use crate::registry::Registry;
use crate::runtime::{material, observe as runtime_observe, transform, writes};
use dome_scene::RuntimeAccess;
use dome_toml::Toml;

fn strings(values: &[&str]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::string(*value)).collect())
}

fn numbers(values: &[f32]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::from(*value)).collect())
}

fn empty_object() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

pub struct SchemaFragment {
    pub name: &'static str,
    pub value: Toml,
    pub objects: Vec<Toml>,
}

impl SchemaFragment {
    pub fn new(name: &'static str, value: Toml, objects: Vec<Toml>) -> Self {
        Self {
            name,
            value,
            objects,
        }
    }
}

fn observed_conditions(spec: &dome_scene::ComponentSpec) -> Toml {
    Toml::object(spec.observed_conditions.iter().map(|condition| {
        let branches = condition
            .branches
            .iter()
            .map(|branch| (branch.value, strings(branch.fields)));
        (condition.field, Toml::object(branches))
    }))
}

fn object_entry(
    name: &str,
    fields: &[&str],
    required: &[&str],
    defaults: Vec<(&str, Toml)>,
) -> Toml {
    Toml::object([
        ("name", Toml::string(name)),
        ("fields", strings(fields)),
        ("required_fields", strings(required)),
        ("defaults", Toml::object(defaults)),
        ("one_of", Toml::array(Vec::new())),
    ])
}

fn runtime_objects(registry: &Registry) -> Vec<Toml> {
    let mut components = registry
        .components()
        .iter()
        .map(|spec| spec.name)
        .collect::<Vec<_>>();
    components.sort();
    let node = Toml::object([
        ("name", Toml::string("observe.node")),
        ("fields", strings(runtime_observe::NODE_FIELDS)),
        (
            "required_fields",
            strings(runtime_observe::NODE_REQUIRED_FIELDS),
        ),
        ("defaults", empty_object()),
        ("one_of", Toml::array(Vec::new())),
        ("component_fields", strings(&components)),
    ]);
    vec![
        object_entry(
            "write",
            writes::WRITE_FIELDS,
            writes::WRITE_FIELDS,
            Vec::new(),
        ),
        node,
        object_entry(
            "observe.transform",
            transform::FIELDS,
            transform::FIELDS,
            vec![
                ("translation", numbers(&[0.0, 0.0, 0.0])),
                ("rotation", numbers(&[0.0, 0.0, 0.0])),
                ("scale", numbers(&[1.0, 1.0, 1.0])),
            ],
        ),
        object_entry(
            "observe.world_transform",
            transform::WORLD_FIELDS,
            transform::WORLD_FIELDS,
            vec![
                ("x", numbers(&[1.0, 0.0, 0.0, 0.0])),
                ("y", numbers(&[0.0, 1.0, 0.0, 0.0])),
                ("z", numbers(&[0.0, 0.0, 1.0, 0.0])),
                ("w", numbers(&[0.0, 0.0, 0.0, 1.0])),
            ],
        ),
        object_entry(
            "observe.material",
            material::FIELDS,
            material::FIELDS,
            Vec::new(),
        ),
    ]
}

fn writes_schema(registry: &Registry) -> Toml {
    let mut paths = registry.runtime_paths(RuntimeAccess::Writable);
    paths.extend(
        transform::FIELDS
            .iter()
            .map(|field| format!("transform.{field}")),
    );
    paths.sort();
    Toml::object([
        ("format", Toml::string(writes::FORMAT)),
        ("fields", strings(writes::ROOT_FIELDS)),
        ("required_fields", strings(writes::ROOT_FIELDS)),
        ("defaults", empty_object()),
        ("objects", strings(&["write"])),
        (
            "paths",
            Toml::array(paths.into_iter().map(Toml::string).collect()),
        ),
    ])
}

fn observe_schema() -> Toml {
    Toml::object([
        ("format", Toml::string(runtime_observe::FORMAT)),
        ("fields", strings(runtime_observe::DOCUMENT_FIELDS)),
        ("required_fields", strings(runtime_observe::DOCUMENT_FIELDS)),
        (
            "defaults",
            Toml::object([
                ("frames", Toml::whole(0)),
                ("nodes", Toml::array(Vec::new())),
                ("materials", Toml::array(Vec::new())),
            ]),
        ),
        (
            "objects",
            strings(&[
                "observe.node",
                "observe.transform",
                "observe.world_transform",
                "observe.material",
            ]),
        ),
    ])
}

impl Registry {
    pub fn schema(&self) -> Toml {
        self.schema_with(Vec::new())
    }

    pub fn schema_with(&self, fragments: impl IntoIterator<Item = SchemaFragment>) -> Toml {
        let mut components = self
            .registrations()
            .iter()
            .map(|registration| {
                let spec = registration.spec;
                let runtime = spec
                    .runtime_fields
                    .iter()
                    .map(|field| field.pattern)
                    .collect::<Vec<_>>();
                let writable = spec.runtime_names(RuntimeAccess::Writable);
                let read_only = spec.runtime_names(RuntimeAccess::ReadOnly);
                let mut fields = vec![
                    ("name", Toml::string(spec.name)),
                    ("required", Toml::boolean(spec.required)),
                    ("reach", Toml::string(spec.reach.name())),
                    ("fields", strings(spec.fields)),
                    ("runtime_fields", strings(&runtime)),
                    ("runtime_writable_fields", strings(&writable)),
                    ("runtime_readonly_fields", strings(&read_only)),
                    ("observed_fields", strings(spec.observed_fields)),
                ];
                if !spec.observed_conditions.is_empty() {
                    fields.push(("observed_conditions", observed_conditions(spec)));
                }
                (spec.name, Toml::object(fields))
            })
            .collect::<Vec<_>>();
        components.sort_by_key(|(name, _)| *name);
        let mut objects = dome_scene::object_schema()
            .array_items("the objects")
            .expect("the scene schema lists objects");
        objects.extend(dome_scene::scene_objects());
        objects.extend(runtime_objects(self));
        let mut fields = vec![
            ("format", Toml::string("dome_schema")),
            ("scene", dome_scene::scene_schema()),
            ("prefab", dome_scene::prefab_schema()),
            ("assets", dome_scene::asset_schema()),
        ];
        let mut extra = Vec::new();
        for fragment in fragments {
            objects.extend(fragment.objects);
            extra.push((fragment.name, fragment.value));
        }
        fields.push(("objects", Toml::array(objects)));
        fields.push(("writes", writes_schema(self)));
        fields.push(("observe", observe_schema()));
        fields.extend(extra);
        fields.push((
            "components",
            Toml::array(components.into_iter().map(|(_, value)| value).collect()),
        ));
        Toml::object(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::World;

    fn find_object(objects: &[Toml], name: &str) -> Vec<(String, Toml)> {
        let entry = objects
            .iter()
            .find(|entry| {
                (*entry)
                    .clone()
                    .object_fields("an object")
                    .unwrap()
                    .iter()
                    .any(|(key, value)| {
                        key == "name"
                            && value.clone().string_value("name").unwrap_or_default() == name
                    })
            })
            .unwrap_or_else(|| panic!("the schema describes the {name} object"));
        (*entry).clone().object_fields("an object").unwrap()
    }

    fn field(fields: &[(String, Toml)], key: &str) -> Toml {
        fields
            .iter()
            .find(|(name, _)| name == key)
            .unwrap_or_else(|| panic!("the entry holds {key}"))
            .1
            .clone()
    }

    fn list(value: Toml) -> Vec<String> {
        value
            .array_items("a list")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("a list item").unwrap())
            .collect()
    }

    #[test]
    fn schema_lists_every_component_with_its_fields() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = fields
            .into_iter()
            .find(|(name, _)| name == "components")
            .expect("the schema holds components")
            .1
            .array_items("the components")
            .unwrap();
        assert_eq!(components.len(), registry.components().len());
        let components = components
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        let camera = components
            .into_iter()
            .find(|fields| {
                fields.iter().any(|(name, value)| {
                    name == "name"
                        && value.clone().string_value("the name").unwrap_or_default() == "camera"
                })
            })
            .expect("the schema holds the camera");
        let held = |key: &str| {
            camera
                .iter()
                .find(|(name, _)| name == key)
                .unwrap_or_else(|| panic!("the camera holds {key}"))
                .1
                .clone()
        };
        assert_eq!(
            held("fields").array_items("fields").unwrap().len(),
            3,
            "the camera lists its authored fields"
        );
        assert_eq!(
            list(held("runtime_fields")),
            ["vertical_fov", "near", "far"]
        );
        assert_eq!(
            list(held("runtime_writable_fields")),
            ["vertical_fov", "near", "far"]
        );
        assert!(list(held("runtime_readonly_fields")).is_empty());
        assert_eq!(
            list(held("observed_fields")),
            ["vertical_fov", "near", "far"]
        );
        assert_eq!(held("reach").string_value("reach").unwrap(), "none");
        assert!(!held("required").boolean_value("required").unwrap());
    }

    #[test]
    fn runtime_fields_partition_into_writable_and_read_only() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = fields
            .into_iter()
            .find(|(name, _)| name == "components")
            .unwrap()
            .1
            .array_items("the components")
            .unwrap()
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        for component in &components {
            let name = field(component, "name").string_value("name").unwrap();
            let runtime = list(field(component, "runtime_fields"));
            let writable = list(field(component, "runtime_writable_fields"));
            let read_only = list(field(component, "runtime_readonly_fields"));
            assert_eq!(
                writable.len() + read_only.len(),
                runtime.len(),
                "{name} partitions its runtime fields"
            );
            for held in &writable {
                assert!(runtime.contains(held), "{name} lists {held} twice");
                assert!(!read_only.contains(held), "{name} splits {held}");
            }
            for held in &read_only {
                assert!(runtime.contains(held), "{name} lists {held} twice");
            }
            let mut union = writable.clone();
            union.extend(read_only.iter().cloned());
            let mut sorted_runtime = runtime.clone();
            union.sort();
            sorted_runtime.sort();
            assert_eq!(union, sorted_runtime, "{name} keeps every runtime field");
        }
        let character = components
            .iter()
            .find(|component| field(component, "name").string_value("name").unwrap() == "character")
            .expect("the schema holds the character");
        assert_eq!(
            list(field(character, "runtime_fields")),
            ["velocity", "grounded", "ground_normal"]
        );
        assert_eq!(
            list(field(character, "runtime_writable_fields")),
            ["velocity"]
        );
        assert_eq!(
            list(field(character, "runtime_readonly_fields")),
            ["grounded", "ground_normal"]
        );
        let animation = components
            .iter()
            .find(|component| field(component, "name").string_value("name").unwrap() == "animation")
            .expect("the schema holds the animation");
        assert!(
            list(field(animation, "runtime_writable_fields"))
                .contains(&String::from("parameter.*"))
        );
        assert_eq!(
            list(field(animation, "observed_fields")),
            ["state", "time", "playing", "parameters"]
        );
    }

    #[test]
    fn schema_describes_the_write_manifest() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.clone().object_fields("the schema").unwrap();
        let writes = fields
            .iter()
            .find(|(name, _)| name == "writes")
            .expect("the schema holds writes")
            .1
            .clone()
            .object_fields("writes")
            .unwrap();
        assert_eq!(
            field(&writes, "format").string_value("format").unwrap(),
            "dome_writes"
        );
        assert_eq!(list(field(&writes, "fields")), ["format", "writes"]);
        assert_eq!(
            list(field(&writes, "required_fields")),
            ["format", "writes"]
        );
        assert!(
            field(&writes, "defaults")
                .object_fields("writes defaults")
                .unwrap()
                .is_empty()
        );
        assert_eq!(list(field(&writes, "objects")), ["write"]);
        let paths = list(field(&writes, "paths"));
        for path in [
            "transform.translation",
            "transform.rotation",
            "transform.scale",
            "character.velocity",
            "animation.parameter.*",
        ] {
            assert!(paths.contains(&String::from(path)), "{path}");
        }
        assert!(!paths.contains(&String::from("character.grounded")));
        assert!(!paths.contains(&String::from("character.ground_normal")));
        let mut sorted = paths.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted, paths);
        let objects = fields
            .iter()
            .find(|(name, _)| name == "objects")
            .unwrap()
            .1
            .clone()
            .array_items("objects")
            .unwrap();
        let write = find_object(&objects, "write");
        assert_eq!(
            list(field(&write, "fields")),
            ["frame", "node", "path", "value"]
        );
        assert_eq!(
            list(field(&write, "required_fields")),
            ["frame", "node", "path", "value"]
        );
        assert!(
            field(&write, "defaults")
                .object_fields("write defaults")
                .unwrap()
                .is_empty()
        );
        let held =
            crate::WriteScript::parse("format = \"dome_writes\"\nwrites = []\n", "the manifest");
        assert!(held.is_ok());
    }

    #[test]
    fn schema_describes_the_observation_document() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.clone().object_fields("the schema").unwrap();
        let observe = fields
            .iter()
            .find(|(name, _)| name == "observe")
            .expect("the schema holds observe")
            .1
            .clone()
            .object_fields("observe")
            .unwrap();
        assert_eq!(
            field(&observe, "format").string_value("format").unwrap(),
            "dome_observe"
        );
        assert_eq!(
            list(field(&observe, "fields")),
            ["format", "frames", "digest", "nodes", "materials"]
        );
        assert_eq!(
            list(field(&observe, "required_fields")),
            ["format", "frames", "digest", "nodes", "materials"]
        );
        let defaults = field(&observe, "defaults")
            .object_fields("observe defaults")
            .unwrap();
        assert_eq!(field(&defaults, "frames").u64_value("frames").unwrap(), 0);
        assert!(
            field(&defaults, "nodes")
                .array_items("nodes")
                .unwrap()
                .is_empty()
        );
        assert!(
            field(&defaults, "materials")
                .array_items("materials")
                .unwrap()
                .is_empty()
        );
        let names = list(field(&observe, "objects"));
        assert_eq!(
            names,
            [
                "observe.node",
                "observe.transform",
                "observe.world_transform",
                "observe.material"
            ]
        );
        let objects = fields
            .iter()
            .find(|(name, _)| name == "objects")
            .unwrap()
            .1
            .clone()
            .array_items("objects")
            .unwrap();
        let node = find_object(&objects, "observe.node");
        assert_eq!(
            list(field(&node, "fields")),
            ["id", "entity", "transform", "world_transform"]
        );
        assert_eq!(list(field(&node, "required_fields")), ["id", "entity"]);
        let mut components = registry
            .components()
            .iter()
            .map(|spec| String::from(spec.name))
            .collect::<Vec<_>>();
        components.sort();
        assert_eq!(list(field(&node, "component_fields")), components);
        let transform = find_object(&objects, "observe.transform");
        assert_eq!(
            list(field(&transform, "fields")),
            ["translation", "rotation", "scale"]
        );
        let defaults = field(&transform, "defaults")
            .object_fields("transform defaults")
            .unwrap();
        let numbers = |value: Toml| -> Vec<f32> {
            value
                .array_items("numbers")
                .unwrap()
                .into_iter()
                .map(|item| item.f32_value("number").unwrap())
                .collect()
        };
        assert_eq!(numbers(field(&defaults, "translation")), [0.0, 0.0, 0.0]);
        assert_eq!(numbers(field(&defaults, "rotation")), [0.0, 0.0, 0.0]);
        assert_eq!(numbers(field(&defaults, "scale")), [1.0, 1.0, 1.0]);
        let world_transform = find_object(&objects, "observe.world_transform");
        assert_eq!(
            list(field(&world_transform, "fields")),
            ["x", "y", "z", "w"]
        );
        let defaults = field(&world_transform, "defaults")
            .object_fields("world transform defaults")
            .unwrap();
        assert_eq!(numbers(field(&defaults, "x")), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(numbers(field(&defaults, "w")), [0.0, 0.0, 0.0, 1.0]);
        let held_material = find_object(&objects, "observe.material");
        assert_eq!(
            list(field(&held_material, "fields")),
            crate::runtime::material::FIELDS
        );
        assert!(
            field(&held_material, "defaults")
                .object_fields("material defaults")
                .unwrap()
                .is_empty()
        );
        let world = World::new();
        let observed = crate::observe_document(&world, &registry, 0, 0);
        let observed = observed.object_fields("the observation").unwrap();
        let keys = observed
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        assert_eq!(keys, list(field(&observe, "fields")));
        assert_eq!(field(&observed, "frames").u64_value("frames").unwrap(), 0);
        assert_eq!(
            field(&observed, "digest").string_value("digest").unwrap(),
            "0000000000000000"
        );
        assert!(
            field(&observed, "nodes")
                .array_items("nodes")
                .unwrap()
                .is_empty()
        );
        assert!(
            field(&observed, "materials")
                .array_items("materials")
                .unwrap()
                .is_empty()
        );
        let reparsed = dome_toml::Toml::parse(&document.write(), "the schema").expect("valid TOML");
        assert!(reparsed.object_fields("the schema").is_ok());
    }

    #[test]
    fn schema_declares_collider_observed_conditions_and_required_fields() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = fields
            .into_iter()
            .find(|(name, _)| name == "components")
            .unwrap()
            .1
            .array_items("the components")
            .unwrap()
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        let collider = components
            .iter()
            .find(|component| field(component, "name").string_value("name").unwrap() == "collider")
            .expect("the schema lists the collider");
        assert_eq!(
            list(field(collider, "observed_fields")),
            [
                "shape",
                "center",
                "friction",
                "rolling_friction",
                "restitution",
                "sensor",
                "layer",
                "mask",
            ]
        );
        let conditions = field(collider, "observed_conditions")
            .object_fields("observed conditions")
            .unwrap();
        assert_eq!(conditions.len(), 1);
        let shape = field(&conditions, "shape")
            .object_fields("the shape branch table")
            .unwrap();
        let branch = |name: &str| list(field(&shape, name));
        assert_eq!(branch("sphere"), ["radius"]);
        assert_eq!(branch("cuboid"), ["half_extents"]);
        assert_eq!(branch("capsule"), ["radius", "half_height"]);
        assert!(branch("mesh").is_empty());
        for component in &components {
            let name = field(component, "name").string_value("name").unwrap();
            if name != "collider" {
                assert!(
                    component
                        .iter()
                        .all(|(key, _)| key != "observed_conditions"),
                    "{name} declares no conditional observation field",
                );
            }
        }
    }

    #[test]
    fn schema_describes_prefab_and_format_defaults() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let find = |name: &str| field(&fields, name).object_fields(name).unwrap();
        let scene = find("scene");
        let prefab = find("prefab");
        assert_eq!(
            field(&prefab, "format").string_value("format").unwrap(),
            "dome_prefab"
        );
        assert_eq!(
            list(field(&prefab, "fields")),
            [
                "format",
                "models",
                "images",
                "sounds",
                "environments",
                "meshes",
                "materials",
                "animations",
                "graphs",
                "nodes",
            ]
        );
        for key in [
            "fields",
            "required_fields",
            "optional_fields",
            "defaults",
            "objects",
        ] {
            assert_eq!(
                field(&prefab, key),
                field(&scene, key),
                "the scene and prefab agree on {key}",
            );
        }
        let defaults = field(&prefab, "defaults")
            .object_fields("defaults")
            .unwrap();
        assert_eq!(defaults.len(), 5);
        for (_, value) in defaults {
            assert!(value.array_items("a default section").unwrap().is_empty());
        }
        let objects = field(&fields, "objects").array_items("objects").unwrap();
        let names = objects
            .iter()
            .map(|object| {
                let held = object.clone().object_fields("an object").unwrap();
                field(&held, "name").string_value("name").unwrap()
            })
            .collect::<Vec<_>>();
        for name in ["scene.node", "scene.transform", "scene.override"] {
            assert!(names.iter().any(|held| held == name), "{name}");
        }
    }

    #[test]
    fn schema_with_appends_format_sections_and_objects() {
        let registry = Registry::default();
        let object = Toml::object([
            ("name", Toml::string("sample.object")),
            ("fields", strings(&["value"])),
            ("required_fields", strings(&["value"])),
            ("defaults", empty_object()),
            ("one_of", Toml::array(Vec::new())),
        ]);
        let section = Toml::object([
            ("format", Toml::string("dome_sample")),
            ("fields", strings(&["format"])),
            ("required_fields", strings(&["format"])),
            ("defaults", empty_object()),
            ("objects", strings(&["sample.object"])),
        ]);
        let document = registry.schema_with([SchemaFragment::new("sample", section, vec![object])]);
        let fields = document.object_fields("the schema").unwrap();
        let keys = fields
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            [
                "format",
                "scene",
                "prefab",
                "assets",
                "objects",
                "writes",
                "observe",
                "sample",
                "components",
            ]
        );
        let sample = field(&fields, "sample").object_fields("sample").unwrap();
        assert_eq!(
            field(&sample, "format").string_value("format").unwrap(),
            "dome_sample"
        );
        let objects = field(&fields, "objects").array_items("objects").unwrap();
        assert!(objects.iter().any(|object| {
            object.clone().object_fields("an object").is_ok_and(|held| {
                held.iter().any(|(name, value)| {
                    name == "name"
                        && value.clone().string_value("name").unwrap_or_default() == "sample.object"
                })
            })
        }));
    }

    #[test]
    fn schema_lists_asset_sections_with_fields_and_defaults() {
        let registry = Registry::default();
        let document = registry.schema();
        let text = document.write();
        let fields = document.object_fields("the schema").unwrap();
        let find = |name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("the schema holds {name}"))
                .1
                .clone()
        };
        let assets = find("assets").array_items("assets").unwrap();
        let names = assets
            .iter()
            .map(|entry| {
                entry
                    .clone()
                    .object_fields("an asset")
                    .unwrap()
                    .into_iter()
                    .find(|(key, _)| key == "name")
                    .unwrap()
                    .1
                    .string_value("name")
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(names.len(), 8);
        for name in [
            "models",
            "images",
            "sounds",
            "environments",
            "meshes",
            "materials",
            "animations",
            "graphs",
        ] {
            assert!(names.iter().any(|held| held == name), "{name}");
        }
        let objects = find("objects").array_items("objects").unwrap();
        assert!(objects.len() >= 5);
        let reparsed =
            dome_toml::Toml::parse(&text, "the schema").expect("the written schema parses back");
        assert!(reparsed.object_fields("the schema").unwrap().len() >= 5);
    }
}

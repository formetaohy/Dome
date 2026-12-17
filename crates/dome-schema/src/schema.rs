use crate::registry::Registry;
use crate::runtime::{material, observe as runtime_observe, transform, writes};
use dome_scene::{
    EnumDomain, FieldMetadata, FieldRange, FieldType, LengthRange, ReferenceKind, RuntimeAccess,
    VectorSize, field_maps,
};
use dome_toml::Toml;
use std::collections::BTreeMap;

fn strings(values: &[&str]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::string(*value)).collect())
}

fn numbers(values: &[f32]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::from(*value)).collect())
}

#[cfg(test)]
fn empty_object() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

#[derive(Clone, Debug)]
pub struct ObserveField {
    pub name: &'static str,
    pub kind: FieldType,
    pub range: Option<FieldRange>,
    pub required: bool,
    pub default: Option<Toml>,
    pub objects: Vec<&'static str>,
}

impl ObserveField {
    pub fn new(name: &'static str, kind: FieldType) -> Self {
        Self {
            name,
            kind,
            range: None,
            required: true,
            default: None,
            objects: Vec::new(),
        }
    }

    pub fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    pub fn with_range(mut self, range: FieldRange) -> Self {
        self.range = Some(range);
        self
    }

    pub fn with_default(mut self, default: Toml) -> Self {
        self.default = Some(default);
        self
    }

    pub fn with_object(mut self, object: &'static str) -> Self {
        self.objects.push(object);
        self
    }

    fn metadata(&self) -> FieldMetadata<'static> {
        FieldMetadata {
            name: self.name,
            kind: self.kind,
            range: self.range,
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }
}

pub struct SchemaFragment {
    pub name: &'static str,
    pub value: Toml,
    pub objects: Vec<Toml>,
    pub enums: &'static [EnumDomain],
    pub observe: Vec<ObserveField>,
}

impl SchemaFragment {
    pub fn new(name: &'static str, value: Toml, objects: Vec<Toml>) -> Self {
        Self {
            name,
            value,
            objects,
            enums: &[],
            observe: Vec::new(),
        }
    }

    pub fn with_enums(mut self, enums: &'static [EnumDomain]) -> Self {
        self.enums = enums;
        self
    }

    pub fn with_observe(mut self, fields: impl IntoIterator<Item = ObserveField>) -> Self {
        self.observe.extend(fields);
        self
    }
}

fn observed_conditions(spec: &dome_scene::ComponentSpec) -> Toml {
    Toml::object(spec.observed_conditions.iter().map(|condition| {
        let branches = condition.branches.iter().map(|branch| {
            let fields = branch
                .fields
                .iter()
                .map(|name| {
                    spec.observed_field(name).unwrap_or_else(|| {
                        panic!(
                            "the {} component observes no branch field {name}",
                            spec.name,
                        )
                    })
                })
                .collect::<Vec<_>>();
            let names = fields.iter().map(|field| field.name).collect::<Vec<_>>();
            let mut entries = vec![("fields", strings(&names))];
            entries.extend(field_maps(fields));
            (branch.value, Toml::object(entries))
        });
        (condition.field, Toml::object(branches))
    }))
}

fn field(
    name: &'static str,
    kind: FieldType,
    range: Option<FieldRange>,
    domain: Option<&'static str>,
    references: &'static [ReferenceKind],
) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind,
        range,
        domain,
        references,
        allow_empty: false,
    }
}

fn text_field(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Text, None, None, &[])
}

fn whole_field(name: &'static str, range: FieldRange) -> FieldMetadata<'static> {
    field(name, FieldType::Whole, Some(range), None, &[])
}

fn object_field(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Object, None, None, &[])
}

fn array_field(name: &'static str, kind: fn(LengthRange) -> FieldType) -> FieldMetadata<'static> {
    field(name, kind(LengthRange::any()), None, None, &[])
}

fn object_entry(
    name: &str,
    fields: &[FieldMetadata<'static>],
    required: &[&str],
    defaults: Vec<(&str, Toml)>,
) -> Toml {
    let names = fields.iter().map(|held| held.name).collect::<Vec<_>>();
    let mut entries = vec![
        ("name", Toml::string(name)),
        ("fields", strings(&names)),
        ("required_fields", strings(required)),
        ("defaults", Toml::object(defaults)),
        ("one_of", Toml::array(Vec::new())),
    ];
    entries.extend(field_maps(fields.iter().copied()));
    Toml::object(entries)
}

fn runtime_objects(registry: &Registry) -> Vec<Toml> {
    let mut components = registry
        .components()
        .iter()
        .map(|spec| spec.name)
        .collect::<Vec<_>>();
    components.sort();
    let node_fields = [
        text_field("id"),
        whole_field("entity", FieldRange::non_negative()),
        object_field("transform"),
        object_field("world_transform"),
    ];
    let node = object_entry(
        "observe.node",
        &node_fields,
        runtime_observe::NODE_REQUIRED_FIELDS,
        Vec::new(),
    );
    let mut node_entries = node.object_fields("the observe node").unwrap();
    node_entries.push((String::from("component_fields"), strings(&components)));
    node_entries.push((
        String::from("bindings"),
        Toml::object([
            (
                "transform",
                Toml::array(vec![Toml::string("observe.transform")]),
            ),
            (
                "world_transform",
                Toml::array(vec![Toml::string("observe.world_transform")]),
            ),
        ]),
    ));
    let node = Toml::object(node_entries);
    let transform_fields = [
        field(
            "translation",
            FieldType::Vector(VectorSize::Three),
            Some(FieldRange::finite()),
            None,
            &[],
        ),
        field(
            "rotation",
            FieldType::Vector(VectorSize::Three),
            Some(FieldRange::finite()),
            None,
            &[],
        ),
        field(
            "scale",
            FieldType::Vector(VectorSize::Three),
            Some(FieldRange::finite()),
            None,
            &[],
        ),
    ];
    let world_fields = ["x", "y", "z", "w"].map(|name| {
        field(
            name,
            FieldType::Vector(VectorSize::Four),
            Some(FieldRange::finite()),
            None,
            &[],
        )
    });
    let material_names = material::fields();
    let mut material_fields = vec![text_field("id")];
    let schema = dome_scene::entry_fields("materials");
    for name in &material_names[1..] {
        let held = schema
            .iter()
            .find(|held| held.name == *name)
            .unwrap_or_else(|| panic!("the material schema holds no field {name}"));
        material_fields.push(*held);
    }
    vec![
        object_entry(
            "write",
            &writes::WRITE_META,
            writes::WRITE_FIELDS,
            Vec::new(),
        ),
        node,
        object_entry(
            "observe.transform",
            &transform_fields,
            transform::FIELDS,
            vec![
                ("translation", numbers(&[0.0, 0.0, 0.0])),
                ("rotation", numbers(&[0.0, 0.0, 0.0])),
                ("scale", numbers(&[1.0, 1.0, 1.0])),
            ],
        ),
        object_entry(
            "observe.world_transform",
            &world_fields,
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
            &material_fields,
            &material_names,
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
    let root = dome_scene::format_object(writes::root_format(), writes::root_spec(), &["write"]);
    let mut entries = root
        .object_fields("the writes schema")
        .unwrap_or_else(|error| {
            panic!("the writes format object holds fields: {error}");
        });
    entries.push((
        String::from("paths"),
        Toml::array(paths.into_iter().map(Toml::string).collect()),
    ));
    Toml::object(entries)
}

const OBSERVE_OBJECTS: &[&str] = &[
    "observe.node",
    "observe.transform",
    "observe.world_transform",
    "observe.material",
];

fn object_name(object: &Toml) -> String {
    object
        .clone()
        .object_fields("an object")
        .expect("an object schema holds fields")
        .into_iter()
        .find(|(name, _)| name == "name")
        .and_then(|(_, value)| value.string_value("name").ok())
        .expect("an object schema names itself")
}

fn observe_schema(extension: &[ObserveField]) -> Toml {
    let mut fields = vec![
        text_field("format"),
        whole_field("frames", FieldRange::non_negative()),
        text_field("digest"),
        array_field("nodes", FieldType::Objects),
        array_field("materials", FieldType::Objects),
    ];
    let mut required = runtime_observe::DOCUMENT_FIELDS
        .iter()
        .map(|name| String::from(*name))
        .collect::<Vec<_>>();
    let mut defaults = vec![
        ("frames", Toml::whole(0)),
        ("nodes", Toml::array(Vec::new())),
        ("materials", Toml::array(Vec::new())),
    ];
    let mut objects = OBSERVE_OBJECTS
        .iter()
        .map(|name| String::from(*name))
        .collect::<Vec<_>>();
    for field in extension {
        assert!(
            !runtime_observe::DOCUMENT_FIELDS.contains(&field.name),
            "the observation field {} collides with a document field",
            field.name,
        );
        assert!(
            !fields.iter().any(|held| held.name == field.name),
            "the observation field {} stands twice",
            field.name,
        );
        if let Some(default) = &field.default {
            field
                .kind
                .check_value(
                    default,
                    field.range,
                    &format!("the observation default {} of {}", field.name, field.name),
                )
                .unwrap_or_else(|error| panic!("{error}"));
        }
        fields.push(field.metadata());
        if field.required {
            required.push(String::from(field.name));
        }
        if let Some(default) = &field.default {
            defaults.push((field.name, default.clone()));
        }
        for object in &field.objects {
            if !objects.iter().any(|held| held == object) {
                objects.push(String::from(*object));
            }
        }
    }
    let mut bindings = vec![
        ("nodes", Toml::array(vec![Toml::string("observe.node")])),
        (
            "materials",
            Toml::array(vec![Toml::string("observe.material")]),
        ),
    ];
    for field in extension {
        if !field.objects.is_empty() {
            bindings.push((
                field.name,
                Toml::array(
                    field
                        .objects
                        .iter()
                        .map(|object| Toml::string(*object))
                        .collect(),
                ),
            ));
        }
    }
    let mut entries = vec![
        ("format", Toml::string(runtime_observe::FORMAT)),
        (
            "fields",
            Toml::array(
                fields
                    .iter()
                    .map(|field| Toml::string(field.name))
                    .collect(),
            ),
        ),
        (
            "required_fields",
            Toml::array(required.into_iter().map(Toml::string).collect()),
        ),
        ("defaults", Toml::object(defaults)),
        (
            "objects",
            Toml::array(objects.into_iter().map(Toml::string).collect()),
        ),
        ("bindings", Toml::object(bindings)),
    ];
    entries.extend(field_maps(fields));
    Toml::object(entries)
}

impl Registry {
    pub fn schema(&self) -> Toml {
        self.schema_with(Vec::new())
    }

    pub fn schema_with(&self, fragments: impl IntoIterator<Item = SchemaFragment>) -> Toml {
        let fragments = fragments.into_iter().collect::<Vec<_>>();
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
                let field_names = spec.field_names();
                let required_fields = spec.required_fields();
                let defaults =
                    Toml::object(spec.fields.iter().filter_map(|field| {
                        field.default.map(|default| (field.name, default.toml()))
                    }));
                let mut fields = vec![
                    ("name", Toml::string(spec.name)),
                    ("required", Toml::boolean(spec.required)),
                    ("reach", Toml::string(spec.reach.name())),
                    ("fields", strings(&field_names)),
                    ("required_fields", strings(&required_fields)),
                    ("defaults", defaults),
                    (
                        "objects",
                        strings(
                            &spec
                                .objects
                                .iter()
                                .map(|binding| binding.name)
                                .collect::<Vec<_>>(),
                        ),
                    ),
                ];
                fields.extend(field_maps(
                    spec.fields.iter().map(|field| spec.field_metadata(field)),
                ));
                fields.extend([
                    ("runtime_fields", strings(&runtime)),
                    ("runtime_writable_fields", strings(&writable)),
                    ("runtime_readonly_fields", strings(&read_only)),
                ]);
                for (suffix, value) in
                    field_maps(spec.runtime_fields.iter().map(|field| FieldMetadata {
                        name: field.pattern,
                        kind: field.kind,
                        range: field.range,
                        domain: field.domain,
                        references: field.references,
                        allow_empty: field.allow_empty,
                    }))
                {
                    let key = match suffix {
                        "types" => "runtime_types",
                        "ranges" => "runtime_ranges",
                        "dimensions" => "runtime_dimensions",
                        "lengths" => "runtime_lengths",
                        "maps" => "runtime_maps",
                        "unions" => "runtime_unions",
                        "enums" => "runtime_enums",
                        "allow_empty" => "runtime_allow_empty",
                        "references" => "runtime_references",
                        other => unreachable!("the field schema holds the map {other}"),
                    };
                    fields.push((key, value));
                }
                fields.push(("observed_fields", strings(spec.observed_fields)));
                let observed = spec
                    .observed_fields
                    .iter()
                    .map(|name| {
                        spec.observed_field(name).unwrap_or_else(|| {
                            panic!(
                                "the {} component describes no observed field {name}",
                                spec.name,
                            )
                        })
                    })
                    .collect::<Vec<_>>();
                for (suffix, value) in field_maps(observed) {
                    let key = match suffix {
                        "types" => "observed_types",
                        "ranges" => "observed_ranges",
                        "dimensions" => "observed_dimensions",
                        "lengths" => "observed_lengths",
                        "maps" => "observed_maps",
                        "unions" => "observed_unions",
                        "enums" => "observed_enums",
                        "allow_empty" => "observed_allow_empty",
                        "references" => "observed_references",
                        other => unreachable!("the field schema holds the map {other}"),
                    };
                    fields.push((key, value));
                }
                let observed_bindings = spec
                    .objects
                    .iter()
                    .filter(|binding| {
                        spec.observed_fields.contains(&binding.field)
                            || spec
                                .observed_derived
                                .iter()
                                .any(|field| field.name == binding.field)
                    })
                    .map(|binding| (binding.field, Toml::array(vec![Toml::string(binding.name)])))
                    .collect::<Vec<_>>();
                fields.push(("observed_bindings", Toml::object(observed_bindings)));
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
        let mut nested_names = Vec::new();
        for registration in self.registrations() {
            for binding in registration.spec.objects {
                if nested_names.contains(&binding.name) {
                    assert!(
                        !objects.iter().any(|object| {
                            object
                                .clone()
                                .object_fields("an object")
                                .is_ok_and(|fields| {
                                    fields.iter().any(|(key, value)| {
                                        key == "name"
                                            && value.clone().string_value("name").ok().as_deref()
                                                == Some(binding.name)
                                    })
                                })
                        }),
                        "the schema declares the object {} twice",
                        binding.name,
                    );
                } else {
                    nested_names.push(binding.name);
                }
                if !objects.iter().any(|object| {
                    object
                        .clone()
                        .object_fields("an object")
                        .is_ok_and(|fields| {
                            fields.iter().any(|(key, value)| {
                                key == "name"
                                    && value.clone().string_value("name").ok().as_deref()
                                        == Some(binding.name)
                            })
                        })
                }) {
                    objects.push(dome_scene::described_spec(binding.name, binding.spec));
                }
            }
        }
        let mut enums = BTreeMap::new();
        for domain in dome_scene::enum_domains()
            .iter()
            .chain(
                self.components()
                    .iter()
                    .flat_map(|spec| spec.domains.iter()),
            )
            .chain(fragments.iter().flat_map(|fragment| fragment.enums))
        {
            assert!(
                enums.insert(domain.name, domain.values).is_none(),
                "the schema declares the enum domain {} twice",
                domain.name,
            );
        }
        let mut observe_fields = Vec::new();
        let mut declared_objects = objects.iter().map(object_name).collect::<Vec<_>>();
        declared_objects.extend(
            fragments
                .iter()
                .flat_map(|fragment| fragment.objects.iter().map(object_name)),
        );
        for fragment in &fragments {
            for observe in &fragment.observe {
                for object in &observe.objects {
                    assert!(
                        OBSERVE_OBJECTS.contains(object)
                            || declared_objects.iter().any(|held| held == object),
                        "the observation field {} names the unknown object {object}",
                        observe.name,
                    );
                }
                observe_fields.push(observe.clone());
            }
        }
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
        fields.push((
            "enums",
            Toml::object(
                enums
                    .into_iter()
                    .map(|(name, values)| (name, strings(values))),
            ),
        ));
        fields.push(("writes", writes_schema(self)));
        fields.push(("observe", observe_schema(&observe_fields)));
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
            crate::runtime::material::fields()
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
        let branch = |name: &str| field(&shape, name).object_fields("a shape branch").unwrap();
        assert_eq!(list(field(&branch("sphere"), "fields")), ["radius"]);
        assert_eq!(list(field(&branch("cuboid"), "fields")), ["half_extents"]);
        assert_eq!(
            list(field(&branch("capsule"), "fields")),
            ["radius", "half_height"]
        );
        assert!(list(field(&branch("mesh"), "fields")).is_empty());
        let sphere = branch("sphere");
        let types = metadata_map(&sphere, "types");
        assert_eq!(
            field(&types, "radius").string_value("type").unwrap(),
            "number"
        );
        let ranges = metadata_map(&sphere, "ranges");
        let radius = field(&ranges, "radius").object_fields("range").unwrap();
        assert_eq!(field(&radius, "min").f32_value("min").unwrap(), 0.0);
        assert!(
            field(&radius, "min_exclusive")
                .boolean_value("min exclusive")
                .unwrap()
        );
        let cuboid = branch("cuboid");
        let dimensions = metadata_map(&cuboid, "dimensions");
        assert_eq!(
            field(&dimensions, "half_extents")
                .u64_value("dimension")
                .unwrap(),
            3
        );
        let mesh = branch("mesh");
        assert!(metadata_map(&mesh, "types").is_empty());
        for (name, branch) in [
            ("sphere", sphere),
            ("cuboid", cuboid),
            ("capsule", branch("capsule")),
            ("mesh", mesh),
        ] {
            let fields = list(field(&branch, "fields"));
            let types = metadata_map(&branch, "types");
            assert_eq!(
                types
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>(),
                fields.iter().map(String::as_str).collect::<Vec<_>>(),
                "the {name} branch types its fields",
            );
        }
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
                "views",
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
        assert_eq!(defaults.len(), 6);
        for (name, value) in defaults {
            if name == "views" {
                assert_eq!(
                    field(&value.object_fields("the views default").unwrap(), "layout",)
                        .clone()
                        .string_value("layout")
                        .unwrap(),
                    "single",
                );
            } else {
                assert!(value.array_items("a default section").unwrap().is_empty());
            }
        }
        let objects = field(&fields, "objects").array_items("objects").unwrap();
        let names = objects
            .iter()
            .map(|object| {
                let held = object.clone().object_fields("an object").unwrap();
                field(&held, "name").string_value("name").unwrap()
            })
            .collect::<Vec<_>>();
        for name in [
            "scene.node",
            "scene.transform",
            "scene.override",
            "scene.views",
        ] {
            assert!(names.iter().any(|held| held == name), "{name}");
        }
    }

    #[test]
    fn observation_extensions_merge_metadata_and_validate_documents() {
        let registry = Registry::default();
        let object = dome_scene::described_object(
            "observe.probe",
            &[FieldMetadata {
                name: "value",
                kind: FieldType::Whole,
                range: None,
                domain: None,
                references: &[],
                allow_empty: false,
            }],
            &["value"],
            Toml::object(std::iter::empty::<(&str, Toml)>()),
        );
        let fragment = SchemaFragment::new(
            "probe",
            Toml::object(std::iter::empty::<(&str, Toml)>()),
            vec![object],
        )
        .with_observe([
            ObserveField::new("probe", FieldType::Objects(dome_scene::LengthRange::any()))
                .with_default(Toml::array(Vec::new()))
                .with_object("observe.probe"),
            ObserveField::new("label", FieldType::Text).optional(),
        ]);
        let schema = registry.schema_with([fragment]);
        let fields = schema.clone().object_fields("the schema").unwrap();
        let observe = field(&fields, "observe").object_fields("observe").unwrap();
        assert_eq!(
            list(field(&observe, "fields")),
            [
                "format",
                "frames",
                "digest",
                "nodes",
                "materials",
                "probe",
                "label"
            ]
        );
        assert_eq!(
            list(field(&observe, "required_fields")),
            ["format", "frames", "digest", "nodes", "materials", "probe"]
        );
        let defaults = field(&observe, "defaults")
            .object_fields("defaults")
            .unwrap();
        assert!(
            field(&defaults, "probe")
                .array_items("probe")
                .unwrap()
                .is_empty()
        );
        let types = field(&observe, "types").object_fields("types").unwrap();
        assert_eq!(
            field(&types, "probe").string_value("probe type").unwrap(),
            "objects"
        );
        assert_eq!(
            field(&types, "label").string_value("label type").unwrap(),
            "text"
        );
        assert!(list(field(&observe, "objects")).contains(&String::from("observe.probe")));
        let world = World::new();
        let document = crate::observe_document(&world, &registry, 0, 0);
        let mut document_fields = document.object_fields("the observation").unwrap();
        document_fields.push((
            String::from("probe"),
            Toml::array(vec![Toml::object([("value", Toml::whole(3))])]),
        ));
        document_fields.push((String::from("label"), Toml::string("ok")));
        let document = Toml::object(document_fields);
        crate::validate_observation(&schema, &document)
            .expect("the extended observation validates");
        let mut broken = document.clone().object_fields("the observation").unwrap();
        broken.push((String::from("unknown"), Toml::whole(1)));
        assert!(crate::validate_observation(&schema, &Toml::object(broken)).is_err());
        let mut broken = document.clone().object_fields("the observation").unwrap();
        broken.retain(|(name, _)| name != "probe");
        assert!(crate::validate_observation(&schema, &Toml::object(broken)).is_err());
        let mut probe = document.object_fields("the observation").unwrap();
        probe.retain(|(name, _)| name != "probe");
        probe.push((
            String::from("probe"),
            Toml::array(vec![Toml::string("wrong")]),
        ));
        assert!(crate::validate_observation(&schema, &Toml::object(probe)).is_err());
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
                "enums",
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
    fn schema_declares_component_required_fields_and_defaults() {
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
            let held = list(field(component, "fields"));
            let required = list(field(component, "required_fields"));
            let defaults = field(component, "defaults")
                .object_fields("component defaults")
                .unwrap();
            for item in &required {
                assert!(held.contains(item), "{name} requires listed {item}");
            }
            for (item, _) in &defaults {
                assert!(held.contains(item), "{name} defaults listed {item}");
                assert!(!required.contains(item), "{name} defaults {item} once");
            }
            let mut union = required.clone();
            union.extend(defaults.iter().map(|(item, _)| item.clone()));
            let mut sorted = held.clone();
            let mut sorted_union = union.clone();
            sorted.sort();
            sorted_union.sort();
            assert_eq!(sorted_union, sorted, "{name} partitions its fields");
            assert_eq!(union.len(), held.len(), "{name} lists each field once");
        }
        let find = |name: &str| {
            components
                .iter()
                .find(|component| field(component, "name").string_value("name").unwrap() == name)
                .unwrap_or_else(|| panic!("the schema lists {name}"))
                .clone()
        };
        let camera = find("camera");
        assert_eq!(
            list(field(&camera, "required_fields")),
            ["vertical_fov", "near", "far"]
        );
        assert!(
            field(&camera, "defaults")
                .object_fields("camera defaults")
                .unwrap()
                .is_empty()
        );
        let environment = find("environment");
        assert_eq!(
            list(field(&environment, "required_fields")),
            ["environment", "intensity", "sky", "local", "blend"]
        );
        let defaults = field(&environment, "defaults")
            .object_fields("environment defaults")
            .unwrap();
        assert_eq!(
            field(&defaults, "fog_density").f32_value("fog").unwrap(),
            0.0
        );
        assert_eq!(
            field(&defaults, "fog_height").f32_value("fog").unwrap(),
            0.0
        );
        assert_eq!(field(&defaults, "fog_scale").f32_value("fog").unwrap(), 4.0);
        assert_eq!(
            field(&defaults, "fog_volume").f32_value("fog").unwrap(),
            0.0
        );
        let fog_color = list_numbers(field(&defaults, "fog_color"));
        assert_eq!(fog_color, [0.45, 0.5, 0.55]);
        let collider = find("collider");
        let defaults = field(&collider, "defaults")
            .object_fields("collider defaults")
            .unwrap();
        assert_eq!(field(&defaults, "mesh").string_value("mesh").unwrap(), "");
        assert_eq!(
            field(&defaults, "rolling_friction")
                .f32_value("rolling friction")
                .unwrap(),
            dome_physics::DEFAULT_ROLLING_FRICTION
        );
        let audio_source = find("audio_source");
        let defaults = field(&audio_source, "defaults")
            .object_fields("audio source defaults")
            .unwrap();
        assert_eq!(field(&defaults, "bus").string_value("bus").unwrap(), "");
        assert_eq!(
            field(&defaults, "priority").u64_value("priority").unwrap(),
            0
        );
        let mesh = find("mesh");
        let defaults = field(&mesh, "defaults")
            .object_fields("mesh defaults")
            .unwrap();
        assert!(
            field(&defaults, "morph_weights")
                .array_items("morph weights")
                .unwrap()
                .is_empty()
        );
        assert!(
            field(&defaults, "instances")
                .array_items("instances")
                .unwrap()
                .is_empty()
        );
    }

    fn list_numbers(value: Toml) -> Vec<f32> {
        value
            .array_items("numbers")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("number").unwrap())
            .collect()
    }

    fn named(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| String::from(*value)).collect()
    }

    #[test]
    fn schema_declares_enum_domains_and_field_references() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.clone().object_fields("the schema").unwrap();
        let enums = field(&fields, "enums").object_fields("the enums").unwrap();
        let domain = |name: &str| list(field(&enums, name));
        assert_eq!(domain("filter_mode"), named(&["linear", "nearest"]));
        assert_eq!(domain("mip_filter"), named(&["none", "linear", "nearest"]));
        assert_eq!(
            domain("address_mode"),
            named(&["repeat", "mirror", "clamp"])
        );
        assert_eq!(domain("alpha_mode"), named(dome_render::AlphaMode::NAMES));
        assert_eq!(
            domain("texture_coordinate"),
            named(dome_render::TextureCoordinate::NAMES)
        );
        assert_eq!(domain("mesh_shape"), named(dome_scene::Shape::NAMES));
        assert_eq!(
            domain("comparison"),
            named(dome_animation::Comparison::NAMES)
        );
        assert_eq!(domain("body_kind"), named(dome_physics::BodyKind::NAMES));
        assert_eq!(domain("joint_kind"), named(dome_physics::JointKind::NAMES));
        assert_eq!(
            domain("audio_filter_kind"),
            named(dome_audio::FilterKind::NAMES)
        );
        assert_eq!(
            domain("collider_shape"),
            named(crate::collider::ShapeKind::NAMES)
        );
        for name in dome_physics::BodyKind::NAMES {
            assert!(dome_physics::BodyKind::of(name).is_some(), "{name}");
        }
        for name in dome_physics::JointKind::NAMES {
            assert!(dome_physics::JointKind::of(name).is_some(), "{name}");
        }
        for name in dome_audio::FilterKind::NAMES {
            assert!(dome_audio::FilterKind::of(name).is_some(), "{name}");
        }
        for name in crate::collider::ShapeKind::NAMES {
            assert!(crate::collider::ShapeKind::of(name).is_some(), "{name}");
        }
        let components = field(&fields, "components")
            .array_items("the components")
            .unwrap()
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        let component_enums = |name: &str| {
            let component = components
                .iter()
                .find(|held| field(held, "name").string_value("name").unwrap() == name)
                .unwrap_or_else(|| panic!("the schema lists {name}"));
            field(component, "enums")
                .object_fields("component enums")
                .unwrap()
        };
        assert_eq!(
            field(&component_enums("body"), "kind")
                .string_value("kind")
                .unwrap(),
            "body_kind"
        );
        assert_eq!(
            field(&component_enums("collider"), "shape")
                .string_value("shape")
                .unwrap(),
            "collider_shape"
        );
        assert_eq!(
            field(&component_enums("audio_filter"), "kind")
                .string_value("kind")
                .unwrap(),
            "audio_filter_kind"
        );
        assert_eq!(
            field(&component_enums("joint"), "kind")
                .string_value("kind")
                .unwrap(),
            "joint_kind"
        );
        let known = enums
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        for section in ["objects", "assets", "components"] {
            for entry in field(&fields, section)
                .array_items(section)
                .unwrap()
                .into_iter()
                .map(|entry| entry.object_fields("an entry").unwrap())
            {
                let Some(held) = entry.iter().find(|(name, _)| name == "enums") else {
                    continue;
                };
                for (_, reference) in held.1.clone().object_fields("references").unwrap() {
                    let reference = reference.string_value("enum domain").unwrap();
                    assert!(
                        known.contains(&reference),
                        "{section} references the unknown enum domain {reference}",
                    );
                }
            }
        }
    }

    #[test]
    fn component_parsing_applies_the_declared_defaults() {
        use dome_scene::Schema;
        let registry = Registry::default();
        let parse = |name: &str, text: &str| {
            registry.parse(
                name,
                Toml::parse(text, "the component").unwrap(),
                "the component",
            )
        };
        let environment = parse(
            "environment",
            "environment = \"env\"\nintensity = 1.0\nsky = true\nlocal = false\nblend = 1.0\n",
        )
        .expect("the environment defaults its fog");
        let authored = environment
            .observed()
            .object_fields("the environment")
            .unwrap();
        assert_eq!(
            field(&authored, "fog_density").f32_value("fog").unwrap(),
            0.0
        );
        assert_eq!(field(&authored, "fog_scale").f32_value("fog").unwrap(), 4.0);
        assert_eq!(
            list_numbers(field(&authored, "fog_color")),
            [0.45, 0.5, 0.55]
        );
        let collider = parse(
            "collider",
            "shape = \"sphere\"\nradius = 1.0\nhalf_extents = [1.0, 1.0, 1.0]\nhalf_height = 0.5\ncenter = [0.0, 0.0, 0.0]\nfriction = 0.5\nrestitution = 0.0\nsensor = false\nlayer = 0\nmask = 65535\n",
        )
        .expect("the collider defaults its mesh and rolling friction");
        let authored = collider.observed().object_fields("the collider").unwrap();
        assert_eq!(field(&authored, "mesh").string_value("mesh").unwrap(), "");
        assert_eq!(
            field(&authored, "rolling_friction")
                .f32_value("rolling friction")
                .unwrap(),
            dome_physics::DEFAULT_ROLLING_FRICTION
        );
        let audio_source = parse(
            "audio_source",
            "sound = \"beep\"\ngain = 1.0\nlooping = false\nspatial = false\nmin_distance = 1.0\nmax_distance = 50.0\npitch = 1.0\nautoplay = true\n",
        )
        .expect("the audio source defaults its bus and priority");
        let authored = audio_source
            .observed()
            .object_fields("the audio source")
            .unwrap();
        assert_eq!(field(&authored, "bus").string_value("bus").unwrap(), "");
        assert_eq!(
            field(&authored, "priority").u64_value("priority").unwrap(),
            0
        );
        let mesh = parse(
            "mesh",
            "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, 1.0, 1.0]\nmorph_weights = []\n",
        )
        .expect("the mesh defaults and accepts empty morph weights");
        assert_eq!(mesh.observed().object_fields("the mesh").unwrap().len(), 3);
        let audio_bus = parse(
            "audio_bus",
            "gain_db = 0.0\nmute = false\nsend_db = -60.0\n",
        )
        .expect("the audio bus defaults its parent and send");
        let authored = audio_bus.observed().object_fields("the audio bus").unwrap();
        assert_eq!(
            field(&authored, "parent").string_value("parent").unwrap(),
            ""
        );
        assert_eq!(field(&authored, "send").string_value("send").unwrap(), "");
        let error = match parse("camera", "vertical_fov = 60.0\nnear = 0.1\n") {
            Ok(_) => panic!("a required field stays required"),
            Err(error) => error,
        };
        assert!(error.contains("far"), "{error}");
    }

    #[test]
    fn schema_declares_component_field_types_ranges_and_references() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = field(&fields, "components")
            .array_items("the components")
            .unwrap()
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        let find = |name: &str| {
            components
                .iter()
                .find(|component| field(component, "name").string_value("name").unwrap() == name)
                .unwrap_or_else(|| panic!("the schema lists {name}"))
                .clone()
        };
        let known = dome_scene::ReferenceKind::ALL
            .iter()
            .map(|kind| kind.name())
            .collect::<Vec<_>>();
        for component in &components {
            let name = field(component, "name").string_value("name").unwrap();
            let names = list(field(component, "fields"));
            let types = field(component, "types")
                .object_fields("component types")
                .unwrap();
            assert_eq!(
                types
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>(),
                names.iter().map(String::as_str).collect::<Vec<_>>(),
                "{name} types every field",
            );
            let ranges = field(component, "ranges")
                .object_fields("component ranges")
                .unwrap();
            for (key, kind) in &types {
                let kind = kind.clone().string_value("type").unwrap();
                if ["number", "vector", "numbers"].contains(&kind.as_str()) {
                    assert!(
                        ranges.iter().any(|(held, _)| held == key),
                        "{name} ranges its {kind} field {key}",
                    );
                }
            }
            let references = field(component, "references")
                .object_fields("component references")
                .unwrap();
            for (key, kinds) in &references {
                assert!(names.contains(key), "{name} references listed field {key}");
                for kind in kinds.clone().array_items("reference kinds").unwrap() {
                    let kind = kind.string_value("kind").unwrap();
                    assert!(known.contains(&kind.as_str()), "{name} names kind {kind}");
                }
            }
        }
        let types = |component: &str| {
            field(&find(component), "types")
                .object_fields("component types")
                .unwrap()
        };
        let kind = |component: &str, name: &str| {
            types(component)
                .into_iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .string_value("type")
                .unwrap()
        };
        assert_eq!(kind("camera", "vertical_fov"), "number");
        assert_eq!(kind("camera", "near"), "number");
        assert_eq!(kind("collider", "half_extents"), "vector");
        assert_eq!(kind("collider", "sensor"), "boolean");
        assert_eq!(kind("collider", "layer"), "whole");
        assert_eq!(kind("collider", "mesh"), "text");
        assert_eq!(kind("mesh", "morph_weights"), "numbers");
        assert_eq!(kind("mesh", "instances"), "objects");
        assert_eq!(kind("environment", "fog_color"), "vector");
        let range = |component: &str, name: &str| {
            field(&find(component), "ranges")
                .object_fields("component ranges")
                .unwrap()
                .into_iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("{component} ranges {name}"))
                .1
                .object_fields("range")
                .unwrap()
        };
        let number = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("range holds {name}"))
                .1
                .clone()
                .f32_value(name)
                .unwrap()
        };
        let flag = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("range holds {name}"))
                .1
                .clone()
                .boolean_value(name)
                .unwrap()
        };
        let fov = range("camera", "vertical_fov");
        assert_eq!(number(&fov, "min"), 1.0);
        assert_eq!(number(&fov, "max"), 179.0);
        assert!(flag(&fov, "finite"));
        let near = range("camera", "near");
        assert_eq!(number(&near, "min"), dome_render::abi::MIN_NEAR_PLANE);
        let far = range("camera", "far");
        assert_eq!(number(&far, "min"), dome_render::abi::MIN_NEAR_PLANE);
        assert!(flag(&far, "min_exclusive"));
        let color = range("point_light", "color");
        assert_eq!(number(&color, "min"), 0.0);
        assert_eq!(number(&color, "max"), 1.0);
        let outer = range("spot_light", "outer");
        assert_eq!(number(&outer, "max"), std::f32::consts::FRAC_PI_2);
        assert!(flag(&outer, "min_exclusive"));
        let layer = range("collider", "layer");
        assert_eq!(
            number(&layer, "max"),
            f32::from(dome_physics::LAYER_COUNT - 1)
        );
        let mask = range("collider", "mask");
        assert_eq!(number(&mask, "max"), f32::from(dome_physics::ALL_LAYERS));
        let extents = range("collider", "half_extents");
        assert!(flag(&extents, "min_exclusive"));
        let cone = range("joint", "cone");
        assert_eq!(number(&cone, "max"), 180.0);
        let gain = range("audio_bus", "gain_db");
        assert_eq!(number(&gain, "min"), -60.0);
        assert_eq!(number(&gain, "max"), 12.0);
        let references = |component: &str| {
            field(&find(component), "references")
                .object_fields("component references")
                .unwrap()
        };
        let kinds = |component: &str, name: &str| {
            references(component)
                .into_iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("{component} references {name}"))
                .1
                .array_items("reference kinds")
                .unwrap()
                .into_iter()
                .map(|kind| kind.string_value("kind").unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds("mesh", "mesh"), ["mesh"]);
        assert_eq!(kinds("mesh", "material"), ["material"]);
        assert_eq!(kinds("collider", "mesh"), ["mesh"]);
        assert_eq!(kinds("skin", "skin"), ["skin"]);
        assert_eq!(kinds("animation", "graph"), ["graph"]);
        assert_eq!(kinds("audio_source", "sound"), ["sound"]);
        assert_eq!(kinds("audio_source", "bus"), ["audio_bus"]);
        assert_eq!(kinds("audio_bus", "parent"), ["audio_bus"]);
        assert_eq!(kinds("audio_bus", "send"), ["audio_bus"]);
        assert_eq!(kinds("environment", "environment"), ["environment"]);
        assert_eq!(kinds("joint", "other"), ["node"]);
    }

    #[test]
    fn component_parsing_rejects_values_outside_the_declared_domains() {
        use dome_scene::Schema;
        let registry = Registry::default();
        let parse = |name: &str, text: &str| {
            registry.parse(
                name,
                Toml::parse(text, "the component").unwrap(),
                "the test component",
            )
        };
        let error = match parse(
            "body",
            "kind = \"hover\"\nmass = 1.0\ngravity_scale = 1.0\nlinear_damping = 0.0\nangular_damping = 0.0\nlinear_velocity = [0.0, 0.0, 0.0]\nangular_velocity = [0.0, 0.0, 0.0]\ncan_sleep = true\n",
        ) {
            Ok(_) => panic!("the body kind domain rejects unknown kinds"),
            Err(error) => error,
        };
        assert!(error.contains("body_kind"), "{error}");
        let error = match parse(
            "audio_filter",
            "enabled = true\nkind = \"comb\"\nfrequency = 1000.0\nq = 0.7\ngain_db = 0.0\n",
        ) {
            Ok(_) => panic!("the audio filter kind domain rejects unknown kinds"),
            Err(error) => error,
        };
        assert!(error.contains("audio_filter_kind"), "{error}");
        let error = match parse(
            "collider",
            "shape = \"sphere\"\nmesh = \"bad id\"\nradius = 1.0\nhalf_extents = [1.0, 1.0, 1.0]\nhalf_height = 0.5\ncenter = [0.0, 0.0, 0.0]\nfriction = 0.5\nrestitution = 0.0\nsensor = false\nlayer = 0\nmask = 65535\n",
        ) {
            Ok(_) => panic!("the mesh reference rejects invalid ids"),
            Err(error) => error,
        };
        assert!(error.contains("mesh"), "{error}");
    }

    #[test]
    fn component_parsing_rejects_values_outside_the_declared_range() {
        use dome_scene::Schema;
        let registry = Registry::default();
        let parse = |name: &str, text: &str| {
            registry.parse(
                name,
                Toml::parse(text, "the component").unwrap(),
                "the test component",
            )
        };
        let error = match parse("camera", "vertical_fov = 200.0\nnear = 0.1\nfar = 100.0\n") {
            Ok(_) => panic!("the camera fov stays below 180"),
            Err(error) => error,
        };
        assert!(error.contains("vertical_fov"), "{error}");
        let error = match parse(
            "camera",
            "vertical_fov = 60.0\nnear = 0.000005\nfar = 100.0\n",
        ) {
            Ok(_) => panic!("the camera near stays above its floor"),
            Err(error) => error,
        };
        assert!(error.contains("near"), "{error}");
        let error = match parse(
            "audio_source",
            "sound = \"beep\"\ngain = 1.0\nlooping = false\nspatial = false\nmin_distance = 1.0\nmax_distance = 50.0\npitch = 1.0\npriority = 1.5\nautoplay = true\n",
        ) {
            Ok(_) => panic!("the audio priority stays whole"),
            Err(error) => error,
        };
        assert!(error.contains("priority"), "{error}");
        let error = match parse(
            "collider",
            "shape = \"sphere\"\nradius = 1.0\nhalf_extents = [1.0, 1.0, 1.0]\nhalf_height = 0.5\ncenter = [0.0, 0.0, 0.0]\nfriction = 0.5\nrestitution = 0.0\nsensor = false\nlayer = 16\nmask = 65535\n",
        ) {
            Ok(_) => panic!("the collider layer stays inside the layer count"),
            Err(error) => error,
        };
        assert!(error.contains("layer"), "{error}");
        let error = match parse(
            "point_light",
            "color = [1.0, 1.0, 1.0]\nintensity = 1.0\nrange = 0.0\n",
        ) {
            Ok(_) => panic!("the point light range stays positive"),
            Err(error) => error,
        };
        assert!(error.contains("range"), "{error}");
        let error = match parse(
            "mesh",
            "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, -1.0, 1.0]\n",
        ) {
            Ok(_) => panic!("the tint stays non-negative"),
            Err(error) => error,
        };
        assert!(error.contains("tint"), "{error}");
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

    fn component_sections(components: &[Toml]) -> Vec<(String, Vec<(String, Toml)>)> {
        components
            .iter()
            .map(|component| {
                let fields = component.clone().object_fields("a component").unwrap();
                let name = field(&fields, "name").string_value("name").unwrap();
                (name, fields)
            })
            .collect()
    }

    fn metadata_map(fields: &[(String, Toml)], key: &str) -> Vec<(String, Toml)> {
        field(fields, key).object_fields(key).unwrap()
    }

    #[test]
    fn schema_declares_vector_dimensions_and_array_bounds() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = field(&fields, "components")
            .array_items("the components")
            .unwrap();
        let components = component_sections(&components);
        let find = |name: &str| {
            components
                .iter()
                .find(|(held, _)| held == name)
                .unwrap_or_else(|| panic!("the schema lists {name}"))
                .1
                .clone()
        };
        for (name, component) in &components {
            let names = list(field(component, "fields"));
            let types = metadata_map(component, "types");
            assert_eq!(
                types
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>(),
                names.iter().map(String::as_str).collect::<Vec<_>>(),
                "{name} types every field",
            );
            let dimensions = metadata_map(component, "dimensions");
            let lengths = metadata_map(component, "lengths");
            for (key, kind) in &types {
                let kind = kind.clone().string_value("type").unwrap();
                if kind == "vector" {
                    let dimension = dimensions
                        .iter()
                        .find(|(held, _)| held == key)
                        .unwrap_or_else(|| panic!("{name}.{key} declares its dimension"))
                        .1
                        .clone()
                        .u64_value("dimension")
                        .unwrap();
                    assert!((2..=4).contains(&dimension), "{name}.{key}");
                }
                if ["numbers", "texts", "objects"].contains(&kind.as_str()) {
                    assert!(
                        lengths.iter().any(|(held, _)| held == key),
                        "{name}.{key} declares its length bounds",
                    );
                }
            }
        }
        let collider = find("collider");
        let dimensions = metadata_map(&collider, "dimensions");
        let dimension = |fields: &[(String, Toml)], key: &str| {
            fields
                .iter()
                .find(|(held, _)| held == key)
                .unwrap_or_else(|| panic!("dimensions hold {key}"))
                .1
                .clone()
                .u64_value("dimension")
                .unwrap()
        };
        assert_eq!(dimension(&dimensions, "center"), 3);
        assert_eq!(dimension(&dimensions, "half_extents"), 3);
        let mesh = find("mesh");
        let lengths = metadata_map(&mesh, "lengths");
        let bounds = |fields: &[(String, Toml)], key: &str| {
            fields
                .iter()
                .find(|(held, _)| held == key)
                .unwrap_or_else(|| panic!("lengths hold {key}"))
                .1
                .clone()
                .object_fields("bounds")
                .unwrap()
        };
        let weights = bounds(&lengths, "morph_weights");
        assert_eq!(field(&weights, "max").u64_value("maximum").unwrap(), 4);
        let instances = bounds(&lengths, "instances");
        assert_eq!(field(&instances, "max").u64_value("maximum").unwrap(), 4096);
        use dome_scene::Schema;
        let parse = |name: &str, text: &str| {
            registry.parse(
                name,
                Toml::parse(text, "the component").unwrap(),
                "the component",
            )
        };
        assert!(
            parse(
                "mesh",
                "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, 1.0]\n"
            )
            .is_err()
        );
        assert!(
            parse(
                "mesh",
                "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, 1.0, 1.0]\nmorph_weights = [0.0, 0.0, 0.0, 0.0, 0.0]\n"
            )
            .is_err()
        );
        assert!(
            parse(
                "mesh",
                "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, 1.0, 1.0]\nmorph_weights = [0.0, 0.0, 0.0, 0.0]\n"
            )
            .is_ok()
        );
    }

    #[test]
    fn schema_declares_runtime_field_metadata() {
        let registry = Registry::default();
        for spec in registry.components() {
            for runtime in spec.runtime_fields {
                if let Some(authored) = spec.field(runtime.pattern) {
                    assert_eq!(
                        runtime.kind, authored.kind,
                        "{}.{}",
                        spec.name, runtime.pattern
                    );
                    assert_eq!(
                        runtime.range, authored.range,
                        "{}.{}",
                        spec.name, runtime.pattern
                    );
                    assert_eq!(
                        runtime.domain, authored.domain,
                        "{}.{}",
                        spec.name, runtime.pattern
                    );
                    assert_eq!(
                        runtime.references, authored.references,
                        "{}.{}",
                        spec.name, runtime.pattern,
                    );
                }
            }
        }
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = field(&fields, "components")
            .array_items("the components")
            .unwrap();
        let components = component_sections(&components);
        for (name, component) in &components {
            let runtime = list(field(component, "runtime_fields"));
            let types = metadata_map(component, "runtime_types");
            assert_eq!(
                types
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>(),
                runtime.iter().map(String::as_str).collect::<Vec<_>>(),
                "{name} types every runtime field",
            );
            let ranges = metadata_map(component, "runtime_ranges");
            let dimensions = metadata_map(component, "runtime_dimensions");
            for (key, kind) in &types {
                let kind = kind.clone().string_value("type").unwrap();
                if ["number", "vector", "numbers"].contains(&kind.as_str()) {
                    assert!(
                        ranges.iter().any(|(held, _)| held == key),
                        "{name}.{key} ranges its runtime field",
                    );
                }
                if kind == "vector" {
                    assert!(
                        dimensions.iter().any(|(held, _)| held == key),
                        "{name}.{key} dimensions its runtime vector",
                    );
                }
            }
        }
        let find = |name: &str| {
            components
                .iter()
                .find(|(held, _)| held == name)
                .unwrap_or_else(|| panic!("the schema lists {name}"))
                .1
                .clone()
        };
        let camera = find("camera");
        let ranges = metadata_map(&camera, "runtime_ranges");
        let fov = ranges
            .iter()
            .find(|(held, _)| held == "vertical_fov")
            .unwrap()
            .1
            .clone()
            .object_fields("range")
            .unwrap();
        assert_eq!(field(&fov, "min").f32_value("min").unwrap(), 1.0);
        assert_eq!(field(&fov, "max").f32_value("max").unwrap(), 179.0);
        let character = find("character");
        let dimensions = metadata_map(&character, "runtime_dimensions");
        assert_eq!(
            field(&dimensions, "ground_normal")
                .u64_value("dimension")
                .unwrap(),
            3
        );
        let animation = find("animation");
        let types = metadata_map(&animation, "runtime_types");
        assert_eq!(
            field(&types, "parameter.*").string_value("type").unwrap(),
            "union"
        );
        let unions = metadata_map(&animation, "runtime_unions");
        assert_eq!(list(field(&unions, "parameter.*")), ["number", "boolean"]);
        let filter = find("audio_filter");
        let enums = metadata_map(&filter, "runtime_enums");
        assert_eq!(
            field(&enums, "kind").string_value("kind").unwrap(),
            "audio_filter_kind"
        );
    }

    #[test]
    fn schema_declares_observation_and_write_field_metadata() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let objects = field(&fields, "objects").array_items("objects").unwrap();
        let types = |object: &[(String, Toml)]| metadata_map(object, "types");
        let kind = |map: &[(String, Toml)], key: &str| {
            map.iter()
                .find(|(held, _)| held == key)
                .unwrap_or_else(|| panic!("types hold {key}"))
                .1
                .clone()
                .string_value("type")
                .unwrap()
        };
        let write = find_object(&objects, "write");
        let write_types = types(&write);
        assert_eq!(kind(&write_types, "frame"), "whole");
        assert_eq!(kind(&write_types, "node"), "text");
        assert_eq!(kind(&write_types, "value"), "value");
        let references = metadata_map(&write, "references");
        assert_eq!(list(field(&references, "node")), ["node"]);
        let node = find_object(&objects, "observe.node");
        let node_types = types(&node);
        assert_eq!(kind(&node_types, "entity"), "whole");
        assert_eq!(kind(&node_types, "transform"), "object");
        let transform = find_object(&objects, "observe.transform");
        let dimensions = metadata_map(&transform, "dimensions");
        assert_eq!(list(field(&transform, "fields")).len(), 3);
        assert!(
            dimensions
                .iter()
                .all(|(_, value)| value.clone().u64_value("dimension").unwrap() == 3)
        );
        let world = find_object(&objects, "observe.world_transform");
        let dimensions = metadata_map(&world, "dimensions");
        assert!(
            dimensions
                .iter()
                .all(|(_, value)| value.clone().u64_value("dimension").unwrap() == 4)
        );
        let material = find_object(&objects, "observe.material");
        let material_types = types(&material);
        assert_eq!(kind(&material_types, "id"), "text");
        assert_eq!(kind(&material_types, "base_color"), "vector");
        let writes = field(&fields, "writes").object_fields("writes").unwrap();
        assert_eq!(
            field(&metadata_map(&writes, "types"), "writes")
                .string_value("type")
                .unwrap(),
            "objects"
        );
        let observe = field(&fields, "observe").object_fields("observe").unwrap();
        assert_eq!(
            field(&metadata_map(&observe, "types"), "frames")
                .string_value("type")
                .unwrap(),
            "whole"
        );
    }

    #[test]
    fn schema_declares_observed_field_metadata() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = field(&fields, "components")
            .array_items("the components")
            .unwrap();
        let components = component_sections(&components);
        for (name, component) in &components {
            let names = list(field(component, "observed_fields"));
            let types = metadata_map(component, "observed_types");
            assert_eq!(
                types
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>(),
                names.iter().map(String::as_str).collect::<Vec<_>>(),
                "{name} types every observed field",
            );
            let ranges = metadata_map(component, "observed_ranges");
            let dimensions = metadata_map(component, "observed_dimensions");
            let lengths = metadata_map(component, "observed_lengths");
            let maps = metadata_map(component, "observed_maps");
            let enums = metadata_map(component, "observed_enums");
            let references = metadata_map(component, "observed_references");
            for (key, kind) in &types {
                let kind = kind.clone().string_value("type").unwrap();
                assert!(names.contains(key), "{name} types its observed field {key}",);
                if ["number", "vector"].contains(&kind.as_str()) {
                    assert!(
                        ranges.iter().any(|(held, _)| held == key),
                        "{name}.{key} ranges its observed field",
                    );
                }
                if kind == "vector" {
                    assert!(
                        dimensions.iter().any(|(held, _)| held == key),
                        "{name}.{key} dimensions its observed vector",
                    );
                }
                if ["numbers", "texts", "objects"].contains(&kind.as_str()) {
                    assert!(
                        lengths.iter().any(|(held, _)| held == key),
                        "{name}.{key} bounds its observed array",
                    );
                }
                if kind == "map" {
                    assert!(
                        maps.iter().any(|(held, _)| held == key),
                        "{name}.{key} types its observed map values",
                    );
                }
            }
            for (key, _) in &enums {
                assert!(
                    names.contains(key),
                    "{name} enumerates its observed field {key}",
                );
            }
            for (key, _) in &references {
                assert!(
                    names.contains(key),
                    "{name} references its observed field {key}",
                );
            }
        }
        let find = |name: &str| {
            components
                .iter()
                .find(|(held, _)| held == name)
                .unwrap_or_else(|| panic!("the schema lists {name}"))
                .1
                .clone()
        };
        let animation = find("animation");
        let types = metadata_map(&animation, "observed_types");
        assert_eq!(
            field(&types, "parameters").string_value("type").unwrap(),
            "map"
        );
        let maps = metadata_map(&animation, "observed_maps");
        assert_eq!(list(field(&maps, "parameters")), ["number", "boolean"]);
        let joint = find("joint");
        let types = metadata_map(&joint, "observed_types");
        assert_eq!(
            field(&types, "position").string_value("type").unwrap(),
            "number"
        );
        let ranges = metadata_map(&joint, "observed_ranges");
        let position = field(&ranges, "position").object_fields("range").unwrap();
        assert!(field(&position, "finite").boolean_value("finite").unwrap());
        let filter = find("audio_filter");
        let enums = metadata_map(&filter, "observed_enums");
        assert_eq!(
            field(&enums, "kind").string_value("kind").unwrap(),
            "audio_filter_kind"
        );
        let collider = find("collider");
        let enums = metadata_map(&collider, "observed_enums");
        assert_eq!(
            field(&enums, "shape").string_value("shape").unwrap(),
            "collider_shape"
        );
        let source = find("audio_source");
        let references = metadata_map(&source, "observed_references");
        assert_eq!(list(field(&references, "sound")), ["sound"]);
        assert_eq!(list(field(&references, "bus")), ["audio_bus"]);
        let skill = find("skin");
        let references = metadata_map(&skill, "observed_references");
        assert_eq!(list(field(&references, "skin")), ["skin"]);
    }

    #[test]
    fn schema_declares_nullable_component_references() {
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.object_fields("the schema").unwrap();
        let components = field(&fields, "components")
            .array_items("the components")
            .unwrap()
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        let expected: &[(&str, &[&str])] = &[
            ("audio_bus", &["parent", "send"]),
            ("audio_source", &["bus"]),
            ("collider", &["mesh"]),
            ("joint", &["other"]),
        ];
        for component in &components {
            let name = field(component, "name").string_value("name").unwrap();
            let allow_empty = field(component, "allow_empty")
                .object_fields("allow empty")
                .unwrap();
            let held = allow_empty
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>();
            let wanted = expected
                .iter()
                .find(|(component, _)| *component == name)
                .map_or(&[][..], |(_, fields)| *fields);
            assert_eq!(held, wanted, "{name} declares its nullable references");
            for (_, value) in &allow_empty {
                assert!(value.clone().boolean_value("allow empty").unwrap());
            }
        }
        let find = |name: &str| {
            components
                .iter()
                .find(|component| field(component, "name").string_value("name").unwrap() == name)
                .unwrap_or_else(|| panic!("the schema lists {name}"))
                .clone()
        };
        let observed = |name: &str| {
            metadata_map(&find(name), "observed_allow_empty")
                .iter()
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(observed("audio_bus"), ["parent", "send"]);
        assert_eq!(observed("audio_source"), ["bus"]);
        assert_eq!(observed("joint"), ["other"]);
        assert!(observed("collider").is_empty());
    }

    #[test]
    fn parsing_rejects_empty_non_nullable_component_references() {
        use dome_scene::Schema;
        let registry = Registry::default();
        let toml = Toml::parse(
            "sound = \"\"\ngain = 1.0\nlooping = false\nspatial = false\nmin_distance = 1.0\nmax_distance = 50.0\npitch = 1.0\nautoplay = true\n",
            "the component",
        )
        .unwrap();
        let Err(error) = registry.parse("audio_source", toml, "the component") else {
            panic!("a required reference rejects the empty id");
        };
        assert!(error.contains("sound"), "{error}");
        let toml = Toml::parse(
            "gain_db = 0.0\nmute = false\nsend_db = 0.0\nparent = \"\"\nsend = \"\"\n",
            "the component",
        )
        .unwrap();
        let component = registry
            .parse("audio_bus", toml, "the component")
            .expect("a nullable reference accepts the empty id");
        let observed = component.observed().object_fields("the audio bus").unwrap();
        assert_eq!(
            field(&observed, "parent").string_value("parent").unwrap(),
            "",
        );
    }

    #[test]
    fn mesh_instances_bind_nested_object_metadata() {
        use dome_scene::Schema;
        let registry = Registry::default();
        let document = registry.schema();
        let fields = document.clone().object_fields("the schema").unwrap();
        let components = field(&fields, "components")
            .array_items("the components")
            .unwrap()
            .into_iter()
            .map(|component| component.object_fields("a component").unwrap())
            .collect::<Vec<_>>();
        let mesh = components
            .iter()
            .find(|component| field(component, "name").string_value("name").unwrap() == "mesh")
            .expect("the schema lists the mesh component");
        assert_eq!(list(field(mesh, "objects")), ["mesh.instance"]);
        let defaults = field(mesh, "defaults")
            .object_fields("mesh defaults")
            .unwrap();
        assert!(
            field(&defaults, "instances")
                .array_items("instances")
                .unwrap()
                .is_empty()
        );
        let objects = field(&fields, "objects")
            .array_items("the objects")
            .unwrap();
        let instance = find_object(&objects, "mesh.instance");
        assert_eq!(list(field(&instance, "fields")), ["transform", "tint"]);
        assert!(list(field(&instance, "required_fields")).is_empty());
        let defaults = field(&instance, "defaults")
            .object_fields("instance defaults")
            .unwrap();
        let transform = field(&defaults, "transform")
            .object_fields("transform defaults")
            .unwrap();
        let vector = |name: &str| {
            field(&transform, name)
                .array_items(name)
                .unwrap()
                .into_iter()
                .map(|item| item.f32_value(name).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(vector("translation"), [0.0, 0.0, 0.0]);
        assert_eq!(vector("rotation"), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(vector("scale"), [1.0, 1.0, 1.0]);
        let types = metadata_map(&instance, "types");
        assert_eq!(
            field(&types, "transform").string_value("type").unwrap(),
            "object"
        );
        assert_eq!(
            field(&types, "tint").string_value("type").unwrap(),
            "vector"
        );
        let dimensions = metadata_map(&instance, "dimensions");
        assert_eq!(
            field(&dimensions, "tint").u64_value("dimension").unwrap(),
            3
        );
        let ranges = metadata_map(&instance, "ranges");
        let tint = field(&ranges, "tint").object_fields("tint range").unwrap();
        assert_eq!(field(&tint, "min").f32_value("min").unwrap(), 0.0);

        let valid = Toml::parse(
            "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, 1.0, 1.0]\ninstances = [{ tint = [0.5, 0.5, 0.5] }]\n",
            "the mesh",
        )
        .unwrap();
        let component = registry.parse("mesh", valid, "the mesh").unwrap();
        let held = component
            .as_any()
            .downcast_ref::<crate::MeshRef>()
            .expect("the mesh parser builds a mesh component");
        assert_eq!(held.instances.len(), 1);
        assert_eq!(held.instances[0].transform, dome_math::Transform::IDENTITY);
        assert_eq!(held.instances[0].tint, dome_math::Vec3::new(0.5, 0.5, 0.5));
        let invalid = Toml::parse(
            "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, 1.0, 1.0]\ninstances = [{ unknown = 1 }]\n",
            "the mesh",
        )
        .unwrap();
        assert!(registry.parse("mesh", invalid, "the mesh").is_err());
        let out_of_range = Toml::parse(
            "mesh = \"cube\"\nmaterial = \"grey\"\ntint = [1.0, 1.0, 1.0]\ninstances = [{ tint = [-1.0, 1.0, 1.0] }]\n",
            "the mesh",
        )
        .unwrap();
        assert!(registry.parse("mesh", out_of_range, "the mesh").is_err());
    }
}

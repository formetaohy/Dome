use crate::component::ReferenceKind;
use crate::field_schema::{FieldMetadata, FieldRange, FieldType, LengthRange, field_maps};
use crate::folder::Folder;
use crate::object::ObjectSpec;
use crate::scene::FORMAT;
use dome_toml::Toml;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnumDomain {
    pub name: &'static str,
    pub values: &'static [&'static str],
}

const ROOT_FIELDS: [FieldMetadata<'static>; 11] = [
    FieldMetadata {
        name: "format",
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "models",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "images",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "sounds",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "environments",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "meshes",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "materials",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "animations",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "graphs",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "nodes",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "views",
        kind: FieldType::Object,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
];
const REQUIRED: [&str; 5] = ["format", "images", "meshes", "materials", "nodes"];
const OPTIONAL: [&str; 6] = [
    "models",
    "sounds",
    "environments",
    "animations",
    "graphs",
    "views",
];
const NODE_REQUIRED: [&str; 1] = ["id"];
const OVERRIDE_FIELDS: [&str; 3] = ["node", "path", "value"];
const SCENE_OBJECTS: [&str; 4] = [
    "scene.node",
    "scene.transform",
    "scene.override",
    "scene.views",
];
const VIEWS_FIELDS: [FieldMetadata<'static>; 2] = [
    FieldMetadata {
        name: "layout",
        kind: FieldType::Text,
        range: None,
        domain: Some("view_layout"),
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "separation",
        kind: FieldType::Number,
        range: Some(FieldRange::positive()),
        domain: None,
        references: &[],
        allow_empty: false,
    },
];
const VIEWS_REQUIRED: [&str; 1] = ["layout"];
static VIEW_DOMAINS: &[EnumDomain] = &[EnumDomain {
    name: "view_layout",
    values: crate::view::ViewLayout::NAMES,
}];

fn view_defaults() -> Toml {
    Toml::object([("layout", Toml::string("single"))])
}

static VIEWS_SPEC: ObjectSpec = ObjectSpec {
    fields: &VIEWS_FIELDS,
    required: &VIEWS_REQUIRED,
    defaults: view_defaults,
    domains: VIEW_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static ROOT_SPEC: ObjectSpec = ObjectSpec {
    fields: &ROOT_FIELDS,
    required: &REQUIRED,
    defaults: section_defaults,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

pub(crate) fn root_spec() -> &'static ObjectSpec {
    &ROOT_SPEC
}

fn node_defaults() -> Toml {
    Toml::object([
        ("transform", crate::transform::defaults()),
        ("overrides", Toml::array(Vec::new())),
        ("additions", Toml::array(Vec::new())),
        ("removals", Toml::array(Vec::new())),
    ])
}

static NODE_SPEC: ObjectSpec = ObjectSpec {
    fields: &SCENE_NODE_FIELDS,
    required: &NODE_REQUIRED,
    defaults: node_defaults,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static OVERRIDE_SPEC: ObjectSpec = ObjectSpec {
    fields: &SCENE_OVERRIDE_FIELDS,
    required: &OVERRIDE_FIELDS,
    defaults: empty_object,
    domains: &[],
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

fn strings(values: &[&str]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::string(*value)).collect())
}

fn empty_object() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

fn section_defaults() -> Toml {
    let mut fields = OPTIONAL
        .iter()
        .filter(|name| **name != "views")
        .map(|name| (*name, Toml::array(Vec::new())))
        .collect::<Vec<_>>();
    fields.push(("views", view_defaults()));
    Toml::object(fields)
}

pub fn described_spec(name: &str, spec: &ObjectSpec) -> Toml {
    described_object(name, spec.fields, spec.required, (spec.defaults)())
}

pub fn format_object(format: &str, spec: &ObjectSpec, objects: &[&str]) -> Toml {
    let names = spec
        .fields
        .iter()
        .map(|field| field.name)
        .collect::<Vec<_>>();
    let mut fields = vec![
        ("format", Toml::string(format)),
        ("fields", strings(&names)),
        ("required_fields", strings(spec.required)),
        ("defaults", (spec.defaults)()),
        ("objects", strings(objects)),
    ];
    fields.extend(field_maps(spec.fields.iter().copied()));
    Toml::object(fields)
}

pub fn described_object(
    name: &str,
    fields: &[FieldMetadata<'static>],
    required: &[&str],
    defaults: Toml,
) -> Toml {
    let names = fields.iter().map(|field| field.name).collect::<Vec<_>>();
    let mut entries = vec![
        ("name", Toml::string(name)),
        ("fields", strings(&names)),
        ("required_fields", strings(required)),
        ("defaults", defaults),
        ("one_of", Toml::array(Vec::new())),
    ];
    entries.extend(field_maps(fields.iter().copied()));
    Toml::object(entries)
}

const fn text(name: &'static str) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    }
}

static SCENE_NODE_FIELDS: [FieldMetadata<'static>; 8] = [
    text("id"),
    FieldMetadata {
        name: "parent",
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: ReferenceKind::Node.slice(),
        allow_empty: false,
    },
    FieldMetadata {
        name: "transform",
        kind: FieldType::Object,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    text("prefab"),
    FieldMetadata {
        name: "model",
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: ReferenceKind::Model.slice(),
        allow_empty: false,
    },
    FieldMetadata {
        name: "overrides",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "additions",
        kind: FieldType::Objects(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
    FieldMetadata {
        name: "removals",
        kind: FieldType::Texts(LengthRange::any()),
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
];
static SCENE_OVERRIDE_FIELDS: [FieldMetadata<'static>; 3] = [
    FieldMetadata {
        name: "node",
        kind: FieldType::Text,
        range: None,
        domain: None,
        references: ReferenceKind::Node.slice(),
        allow_empty: false,
    },
    text("path"),
    FieldMetadata {
        name: "value",
        kind: FieldType::Value,
        range: None,
        domain: None,
        references: &[],
        allow_empty: false,
    },
];

pub(crate) fn node_spec() -> &'static ObjectSpec {
    &NODE_SPEC
}

pub(crate) fn override_spec() -> &'static ObjectSpec {
    &OVERRIDE_SPEC
}

pub(crate) fn views_spec() -> &'static ObjectSpec {
    &VIEWS_SPEC
}

fn scene_object_spec(name: &str) -> &'static ObjectSpec {
    match name {
        "scene.node" => &NODE_SPEC,
        "scene.transform" => crate::transform::spec(),
        "scene.override" => &OVERRIDE_SPEC,
        "scene.views" => &VIEWS_SPEC,
        _ => panic!("the scene schema holds no object {name}"),
    }
}

#[cfg(test)]
pub(crate) fn check_object(name: &str, value: &Toml, what: &str) -> Result<(), String> {
    let spec = scene_object_spec(name);
    crate::check_object_fields(spec.fields, value, spec.domains, what)
}

pub(crate) fn access(name: &str) -> crate::object::ObjectAccess {
    let spec = scene_object_spec(name);
    crate::object::ObjectAccess::new(spec.fields.to_vec(), spec.domains, spec.required)
}

#[cfg(test)]
pub(crate) fn declared_fields(name: &str) -> Vec<&'static str> {
    scene_object_spec(name)
        .fields
        .iter()
        .map(|field| field.name)
        .collect()
}

fn format_schema(format: &str) -> Vec<(&'static str, Toml)> {
    let names = ROOT_FIELDS
        .iter()
        .map(|field| field.name)
        .collect::<Vec<_>>();
    let mut fields = vec![
        ("format", Toml::string(format)),
        ("fields", strings(&names)),
        ("required_fields", strings(&REQUIRED)),
        ("optional_fields", strings(&OPTIONAL)),
        ("defaults", section_defaults()),
        ("objects", strings(&SCENE_OBJECTS)),
    ];
    fields.extend(field_maps(ROOT_FIELDS.iter().copied()));
    fields
}

pub fn scene_schema() -> Toml {
    let folders = Folder::ALL
        .into_iter()
        .map(|folder| Toml::string(folder.name()))
        .collect();
    let mut fields = format_schema(FORMAT);
    fields.push(("folders", Toml::array(folders)));
    Toml::object(fields)
}

pub fn prefab_schema() -> Toml {
    Toml::object(format_schema(crate::prefab::FORMAT))
}

pub fn scene_objects() -> Vec<Toml> {
    vec![
        described_spec("scene.node", &NODE_SPEC),
        described_spec("scene.transform", crate::transform::spec()),
        described_spec("scene.override", &OVERRIDE_SPEC),
        described_spec("scene.views", &VIEWS_SPEC),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(value: Toml) -> Vec<(String, Toml)> {
        value.object_fields("a schema").unwrap()
    }

    fn field(fields: &[(String, Toml)], name: &str) -> Toml {
        fields
            .iter()
            .find(|(key, _)| key == name)
            .unwrap_or_else(|| panic!("the schema holds {name}"))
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
    fn scene_and_prefab_share_fields_required_sections_and_defaults() {
        let scene = fields(scene_schema());
        let prefab = fields(prefab_schema());
        assert_eq!(
            field(&scene, "format").string_value("format").unwrap(),
            "dome_scene"
        );
        assert_eq!(
            field(&prefab, "format").string_value("format").unwrap(),
            "dome_prefab"
        );
        for (key, value) in &prefab {
            if key == "format" {
                continue;
            }
            assert_eq!(
                field(&scene, key),
                value.clone(),
                "the scene and prefab agree on {key}",
            );
        }
        assert_eq!(list(field(&scene, "required_fields")), REQUIRED);
        assert_eq!(list(field(&scene, "optional_fields")), OPTIONAL);
        let defaults = field(&prefab, "defaults")
            .object_fields("defaults")
            .unwrap();
        assert_eq!(
            defaults
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            OPTIONAL
        );
        for (name, value) in defaults {
            if name == "views" {
                let views = value.object_fields("the views default").unwrap();
                assert_eq!(views.len(), 1);
                assert_eq!(views[0].0, "layout");
                assert_eq!(views[0].1.clone().string_value("layout").unwrap(), "single",);
            } else {
                assert!(value.array_items("a default").unwrap().is_empty());
            }
        }
        assert_eq!(list(field(&prefab, "objects")), SCENE_OBJECTS);
    }

    #[test]
    fn scene_objects_declare_required_fields_and_node_defaults() {
        let objects = scene_objects();
        let names = objects
            .iter()
            .map(|object| {
                let held = fields(object.clone());
                field(&held, "name").string_value("name").unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(names, SCENE_OBJECTS);
        let node = fields(objects[0].clone());
        assert_eq!(
            list(field(&node, "fields")),
            [
                "id",
                "parent",
                "transform",
                "prefab",
                "model",
                "overrides",
                "additions",
                "removals"
            ]
        );
        assert_eq!(list(field(&node, "required_fields")), NODE_REQUIRED);
        let defaults = field(&node, "defaults")
            .object_fields("node defaults")
            .unwrap();
        let transform = field(&defaults, "transform")
            .object_fields("transform default")
            .unwrap();
        let rotation = field(&transform, "rotation")
            .array_items("rotation")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("rotation").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(rotation, [0.0, 0.0, 0.0, 1.0]);
        for name in ["overrides", "additions", "removals"] {
            assert!(field(&defaults, name).array_items(name).unwrap().is_empty());
        }
        let transform = fields(objects[1].clone());
        assert_eq!(
            list(field(&transform, "required_fields")),
            ["translation", "rotation", "scale"]
        );
        let defaults = field(&transform, "defaults")
            .object_fields("transform defaults")
            .unwrap();
        assert_eq!(defaults.len(), 3);
        let views = fields(objects[3].clone());
        assert_eq!(
            list(field(&views, "fields")),
            VIEWS_REQUIRED
                .iter()
                .copied()
                .chain(["separation"])
                .collect::<Vec<_>>()
        );
        assert_eq!(list(field(&views, "required_fields")), VIEWS_REQUIRED);
        let defaults = field(&views, "defaults")
            .object_fields("views defaults")
            .unwrap();
        assert_eq!(defaults.len(), 1);
        assert_eq!(
            defaults[0].1.clone().string_value("layout").unwrap(),
            "single"
        );
        let domains = field(&views, "enums").object_fields("views enums").unwrap();
        assert_eq!(
            domains[0].1.clone().string_value("kind").unwrap(),
            "view_layout"
        );
    }

    #[test]
    fn scene_objects_declare_their_metadata() {
        let objects = scene_objects();
        let node = fields(objects[0].clone());
        let types = field(&node, "types").object_fields("node types").unwrap();
        let kind = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
                .string_value("type")
                .unwrap()
        };
        assert_eq!(kind(&types, "id"), "text");
        assert_eq!(kind(&types, "transform"), "object");
        assert_eq!(kind(&types, "overrides"), "objects");
        assert_eq!(kind(&types, "removals"), "texts");
        let references = field(&node, "references")
            .object_fields("node references")
            .unwrap();
        let kinds = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
                .array_items("reference kinds")
                .unwrap()
                .into_iter()
                .map(|kind| kind.string_value("kind").unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(&references, "parent"), ["node"]);
        assert_eq!(kinds(&references, "model"), ["model"]);
        let transform = fields(objects[1].clone());
        let dimensions = field(&transform, "dimensions")
            .object_fields("transform dimensions")
            .unwrap();
        let dimension = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
                .u64_value("dimension")
                .unwrap()
        };
        assert_eq!(dimension(&dimensions, "translation"), 3);
        assert_eq!(dimension(&dimensions, "rotation"), 4);
        assert_eq!(dimension(&dimensions, "scale"), 3);
        let ranges = field(&transform, "ranges")
            .object_fields("transform ranges")
            .unwrap();
        assert_eq!(ranges.len(), 3);
        let override_fields = fields(objects[2].clone());
        let types = field(&override_fields, "types")
            .object_fields("override types")
            .unwrap();
        assert_eq!(kind(&types, "value"), "value");
        let references = field(&override_fields, "references")
            .object_fields("override references")
            .unwrap();
        assert_eq!(kinds(&references, "node"), ["node"]);
        let scene = fields(scene_schema());
        let types = field(&scene, "types").object_fields("scene types").unwrap();
        assert_eq!(kind(&types, "format"), "text");
        assert_eq!(kind(&types, "nodes"), "objects");
    }

    #[test]
    fn scene_object_metadata_drives_node_validation() {
        let bad_transform = Toml::object([(
            "translation",
            Toml::array(vec![Toml::from(1.0), Toml::from(2.0)]),
        )]);
        let error = check_object("scene.transform", &bad_transform, "the transform").unwrap_err();
        assert!(error.contains("translation"), "{error}");
        let node = Toml::object([
            ("id", Toml::string("n")),
            ("transform", Toml::string("bad")),
        ]);
        let error = check_object("scene.node", &node, "the node").unwrap_err();
        assert!(error.contains("transform"), "{error}");
        let node = Toml::object([("id", Toml::string("n")), ("model", Toml::string("bad id"))]);
        let error = check_object("scene.node", &node, "the node").unwrap_err();
        assert!(error.contains("model"), "{error}");
        let node = Toml::object([
            ("id", Toml::string("n")),
            ("parent", Toml::string("bad id")),
        ]);
        let error = check_object("scene.node", &node, "the node").unwrap_err();
        assert!(error.contains("parent"), "{error}");
        let held = Toml::object([
            ("node", Toml::string("bad id")),
            ("path", Toml::string("camera.near")),
            ("value", Toml::from(0.1)),
        ]);
        let error = check_object("scene.override", &held, "the override").unwrap_err();
        assert!(error.contains("node"), "{error}");
    }
}

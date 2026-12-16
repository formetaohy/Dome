use crate::component::ReferenceKind;
use crate::field_schema::{
    FieldMetadata, FieldRange, FieldType, LengthRange, VectorSize, field_maps,
};
use crate::folder::Folder;
use crate::object::ObjectSpec;
use crate::scene::FORMAT;
use dome_toml::Toml;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnumDomain {
    pub name: &'static str,
    pub values: &'static [&'static str],
}

const ROOT_FIELDS: [FieldMetadata<'static>; 10] = [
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
];
const REQUIRED: [&str; 5] = ["format", "images", "meshes", "materials", "nodes"];
const OPTIONAL: [&str; 5] = ["models", "sounds", "environments", "animations", "graphs"];
const NODE_REQUIRED: [&str; 1] = ["id"];
const TRANSFORM_FIELDS: [&str; 3] = ["translation", "rotation", "scale"];
const OVERRIDE_FIELDS: [&str; 3] = ["node", "path", "value"];
const SCENE_OBJECTS: [&str; 3] = ["scene.node", "scene.transform", "scene.override"];

static ROOT_SPEC: ObjectSpec = ObjectSpec {
    fields: &ROOT_FIELDS,
    required: &REQUIRED,
    defaults: section_defaults,
    domains: &[],
};

pub(crate) fn root_spec() -> &'static ObjectSpec {
    &ROOT_SPEC
}

fn strings(values: &[&str]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::string(*value)).collect())
}

fn numbers(values: &[f32]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::from(*value)).collect())
}

fn empty_object() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

fn section_defaults() -> Toml {
    Toml::object(OPTIONAL.iter().map(|name| (*name, Toml::array(Vec::new()))))
}

fn transform_defaults() -> Toml {
    Toml::object([
        ("translation", numbers(&[0.0, 0.0, 0.0])),
        ("rotation", numbers(&[0.0, 0.0, 0.0, 1.0])),
        ("scale", numbers(&[1.0, 1.0, 1.0])),
    ])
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

const fn vector(name: &'static str, size: VectorSize) -> FieldMetadata<'static> {
    FieldMetadata {
        name,
        kind: FieldType::Vector(size),
        range: Some(FieldRange::finite()),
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
static SCENE_TRANSFORM_FIELDS: [FieldMetadata<'static>; 3] = [
    vector("translation", VectorSize::Three),
    vector("rotation", VectorSize::Four),
    vector("scale", VectorSize::Three),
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

pub(crate) fn scene_object_fields(name: &str) -> &'static [FieldMetadata<'static>] {
    match name {
        "scene.node" => &SCENE_NODE_FIELDS,
        "scene.transform" => &SCENE_TRANSFORM_FIELDS,
        "scene.override" => &SCENE_OVERRIDE_FIELDS,
        _ => panic!("the scene schema holds no object {name}"),
    }
}

pub(crate) fn check_object(name: &str, value: &Toml, what: &str) -> Result<(), String> {
    crate::check_object_fields(scene_object_fields(name), value, &[], what)
}

pub(crate) fn parse_reference(
    name: &str,
    field: &str,
    value: Toml,
    what: &str,
) -> Result<String, String> {
    crate::parse_reference_field(scene_object_fields(name), field, value, what)
}

pub(crate) fn check_object_references(
    scene: &crate::scene::Scene,
    name: &str,
    value: &Toml,
    what: &str,
) -> Result<(), String> {
    let fields = scene_object_fields(name);
    for (key, held) in value.clone().object_fields(what)? {
        let Some(field) = fields.iter().find(|field| field.name == key) else {
            continue;
        };
        if field.references.is_empty() {
            continue;
        }
        let field_what = format!("the {key} of {what}");
        let id = held.string_value(&field_what)?;
        if id.is_empty() {
            if !field.allow_empty {
                let names = field
                    .references
                    .iter()
                    .map(|kind| kind.name())
                    .collect::<Vec<_>>()
                    .join(" or ");
                return Err(format!("{field_what} holds no {names} id"));
            }
            continue;
        }
        crate::check_reference_id(field.references, &id, &field_what)?;
        if !field
            .references
            .iter()
            .any(|kind| scene.holds_reference(*kind, &id))
        {
            let names = field
                .references
                .iter()
                .map(|kind| kind.name())
                .collect::<Vec<_>>()
                .join(" or ");
            return Err(format!(
                "{field_what} names the {names} {id}, which the scene does not hold"
            ));
        }
    }
    Ok(())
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
    let node_defaults = Toml::object([
        ("transform", transform_defaults()),
        ("overrides", Toml::array(Vec::new())),
        ("additions", Toml::array(Vec::new())),
        ("removals", Toml::array(Vec::new())),
    ]);
    vec![
        described_object(
            "scene.node",
            &SCENE_NODE_FIELDS,
            &NODE_REQUIRED,
            node_defaults,
        ),
        described_object(
            "scene.transform",
            &SCENE_TRANSFORM_FIELDS,
            &TRANSFORM_FIELDS,
            empty_object(),
        ),
        described_object(
            "scene.override",
            &SCENE_OVERRIDE_FIELDS,
            &OVERRIDE_FIELDS,
            empty_object(),
        ),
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
        for (_, value) in defaults {
            assert!(value.array_items("a default").unwrap().is_empty());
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
        assert_eq!(list(field(&transform, "required_fields")), TRANSFORM_FIELDS);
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

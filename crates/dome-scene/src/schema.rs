use crate::folder::Folder;
use crate::scene::FORMAT;
use dome_toml::Toml;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnumDomain {
    pub name: &'static str,
    pub values: &'static [&'static str],
}

const FORMAT_FIELDS: [&str; 10] = [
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
];
const REQUIRED: [&str; 5] = ["format", "images", "meshes", "materials", "nodes"];
const OPTIONAL: [&str; 5] = ["models", "sounds", "environments", "animations", "graphs"];
const NODE_FIELDS: [&str; 8] = [
    "id",
    "parent",
    "transform",
    "prefab",
    "model",
    "overrides",
    "additions",
    "removals",
];
const NODE_REQUIRED: [&str; 1] = ["id"];
const TRANSFORM_FIELDS: [&str; 3] = ["translation", "rotation", "scale"];
const OVERRIDE_FIELDS: [&str; 3] = ["node", "path", "value"];
const SCENE_OBJECTS: [&str; 3] = ["scene.node", "scene.transform", "scene.override"];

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

fn object(name: &str, fields: &[&str], required: &[&str], defaults: Toml) -> Toml {
    Toml::object([
        ("name", Toml::string(name)),
        ("fields", strings(fields)),
        ("required_fields", strings(required)),
        ("defaults", defaults),
        ("one_of", Toml::array(Vec::new())),
    ])
}

fn format_schema(format: &str) -> Vec<(&'static str, Toml)> {
    vec![
        ("format", Toml::string(format)),
        ("fields", strings(&FORMAT_FIELDS)),
        ("required_fields", strings(&REQUIRED)),
        ("optional_fields", strings(&OPTIONAL)),
        ("defaults", section_defaults()),
        ("objects", strings(&SCENE_OBJECTS)),
    ]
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
        object("scene.node", &NODE_FIELDS, &NODE_REQUIRED, node_defaults),
        object(
            "scene.transform",
            &TRANSFORM_FIELDS,
            &TRANSFORM_FIELDS,
            empty_object(),
        ),
        object(
            "scene.override",
            &OVERRIDE_FIELDS,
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
        assert_eq!(list(field(&node, "fields")), NODE_FIELDS);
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
}

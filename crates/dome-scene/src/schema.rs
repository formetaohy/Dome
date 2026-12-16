use crate::folder::Folder;
use crate::scene::FORMAT;
use dome_toml::Toml;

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
const TRANSFORM_FIELDS: [&str; 3] = ["translation", "rotation", "scale"];
const OVERRIDE_FIELDS: [&str; 3] = ["node", "path", "value"];

fn strings(values: &[&str]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::string(*value)).collect())
}

pub fn scene_schema() -> Toml {
    let folders = Folder::ALL
        .into_iter()
        .map(|folder| Toml::string(folder.name()))
        .collect();
    Toml::object([
        ("format", Toml::string(FORMAT)),
        ("prefab_format", Toml::string(crate::prefab::FORMAT)),
        ("required", strings(&REQUIRED)),
        ("optional", strings(&OPTIONAL)),
        ("node_fields", strings(&NODE_FIELDS)),
        ("transform_fields", strings(&TRANSFORM_FIELDS)),
        ("override_fields", strings(&OVERRIDE_FIELDS)),
        ("folders", Toml::array(folders)),
    ])
}

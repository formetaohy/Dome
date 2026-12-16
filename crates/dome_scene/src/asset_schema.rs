use dome_toml::Toml;

struct Entry {
    name: &'static str,
    required: Option<bool>,
    fields: Vec<String>,
    required_fields: Vec<String>,
    defaults: Vec<(String, Toml)>,
    one_of: Vec<Vec<String>>,
    objects: Vec<String>,
}

impl Entry {
    fn asset(name: &'static str, required: bool) -> Self {
        Self {
            name,
            required: Some(required),
            fields: Vec::new(),
            required_fields: Vec::new(),
            defaults: Vec::new(),
            one_of: Vec::new(),
            objects: Vec::new(),
        }
    }

    fn object(name: &'static str) -> Self {
        Self {
            name,
            required: None,
            fields: Vec::new(),
            required_fields: Vec::new(),
            defaults: Vec::new(),
            one_of: Vec::new(),
            objects: Vec::new(),
        }
    }

    fn fields(mut self, names: &[&str]) -> Self {
        self.fields = names.iter().map(|name| String::from(*name)).collect();
        self
    }

    fn owned_fields(mut self, names: Vec<String>) -> Self {
        self.fields = names;
        self
    }

    fn required_fields(mut self, names: &[&str]) -> Self {
        self.required_fields = names.iter().map(|name| String::from(*name)).collect();
        self
    }

    fn default(mut self, name: impl Into<String>, value: Toml) -> Self {
        self.defaults.push((name.into(), value));
        self
    }

    fn one_of(mut self, groups: &[&[&str]]) -> Self {
        self.one_of = groups
            .iter()
            .map(|group| group.iter().map(|name| String::from(*name)).collect())
            .collect();
        self
    }

    fn objects(mut self, names: &[&str]) -> Self {
        self.objects = names.iter().map(|name| String::from(*name)).collect();
        self
    }

    fn render(self) -> Toml {
        let mut fields = vec![("name", Toml::string(self.name))];
        if let Some(required) = self.required {
            fields.push(("required", Toml::boolean(required)));
        }
        fields.push(("fields", strings(&self.fields)));
        fields.push(("required_fields", strings(&self.required_fields)));
        fields.push(("defaults", Toml::object(self.defaults)));
        fields.push((
            "one_of",
            Toml::array(
                self.one_of
                    .into_iter()
                    .map(|group| strings(&group))
                    .collect(),
            ),
        ));
        if self.required.is_some() {
            fields.push(("objects", strings(&self.objects)));
        }
        Toml::object(fields)
    }
}

fn strings(values: &[String]) -> Toml {
    Toml::array(
        values
            .iter()
            .map(|value| Toml::string(value.as_str()))
            .collect(),
    )
}

fn numbers(values: &[f32]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::from(*value)).collect())
}

fn transform() -> Toml {
    Toml::object([
        ("offset", numbers(&[0.0, 0.0])),
        ("rotation", Toml::from(0.0)),
        ("scale", numbers(&[1.0, 1.0])),
    ])
}

const TEXTURE_SLOTS: [&str; 17] = [
    "base_color",
    "metallic_roughness",
    "normal",
    "occlusion",
    "emissive",
    "specular",
    "specular_color",
    "clearcoat",
    "clearcoat_roughness",
    "clearcoat_normal",
    "sheen_color",
    "sheen_roughness",
    "anisotropy",
    "transmission",
    "thickness",
    "iridescence",
    "iridescence_thickness",
];

fn material_entry() -> Entry {
    let mut fields = vec![
        String::from("id"),
        String::from("base_color"),
        String::from("alpha"),
        String::from("alpha_mode"),
        String::from("alpha_cutoff"),
        String::from("double_sided"),
        String::from("metallic"),
        String::from("roughness"),
        String::from("normal_scale"),
        String::from("occlusion_strength"),
        String::from("emissive"),
        String::from("emissive_strength"),
        String::from("dielectric"),
        String::from("unlit"),
        String::from("clearcoat"),
        String::from("clearcoat_roughness"),
        String::from("clearcoat_normal_scale"),
        String::from("specular"),
        String::from("specular_color"),
        String::from("sheen_color"),
        String::from("sheen_roughness"),
        String::from("anisotropy"),
        String::from("anisotropy_rotation"),
        String::from("ior"),
        String::from("transmission"),
        String::from("thickness"),
        String::from("attenuation_color"),
        String::from("attenuation_distance"),
        String::from("iridescence"),
        String::from("iridescence_ior"),
        String::from("iridescence_thickness_minimum"),
        String::from("iridescence_thickness_maximum"),
        String::from("dispersion"),
    ];
    for slot in TEXTURE_SLOTS {
        for suffix in ["_image", "_coordinate", "_transform"] {
            fields.push(format!("{slot}{suffix}"));
        }
    }
    let mut entry = Entry::asset("materials", true)
        .owned_fields(fields)
        .required_fields(&[
            "id",
            "base_color",
            "alpha",
            "alpha_mode",
            "alpha_cutoff",
            "metallic",
            "roughness",
            "normal_scale",
            "occlusion_strength",
            "emissive",
        ])
        .default("double_sided", Toml::boolean(false))
        .default("emissive_strength", Toml::from(1.0))
        .default("dielectric", Toml::from(0.04))
        .default("unlit", Toml::boolean(false))
        .default("clearcoat", Toml::from(0.0))
        .default("clearcoat_roughness", Toml::from(0.0))
        .default("clearcoat_normal_scale", Toml::from(1.0))
        .default("specular", Toml::from(1.0))
        .default("specular_color", numbers(&[1.0, 1.0, 1.0]))
        .default("sheen_color", numbers(&[0.0, 0.0, 0.0]))
        .default("sheen_roughness", Toml::from(0.0))
        .default("anisotropy", Toml::from(0.0))
        .default("anisotropy_rotation", Toml::from(0.0))
        .default("ior", Toml::from(1.5))
        .default("transmission", Toml::from(0.0))
        .default("thickness", Toml::from(0.0))
        .default("attenuation_color", numbers(&[1.0, 1.0, 1.0]))
        .default("attenuation_distance", Toml::infinite())
        .default("iridescence", Toml::from(0.0))
        .default("iridescence_ior", Toml::from(1.3))
        .default("iridescence_thickness_minimum", Toml::from(100.0))
        .default("iridescence_thickness_maximum", Toml::from(400.0))
        .default("dispersion", Toml::from(0.0))
        .objects(&["material.texture_transform"]);
    for slot in TEXTURE_SLOTS {
        entry = entry
            .default(format!("{slot}_coordinate"), Toml::string("first"))
            .default(format!("{slot}_transform"), transform());
    }
    entry
}

fn entries() -> Vec<Entry> {
    vec![
        Entry::asset("models", false)
            .fields(&["id", "path"])
            .required_fields(&["id", "path"]),
        Entry::asset("images", true)
            .fields(&[
                "id",
                "path",
                "model",
                "image",
                "min_filter",
                "mag_filter",
                "mip_filter",
                "wrap_u",
                "wrap_v",
            ])
            .required_fields(&[
                "id",
                "min_filter",
                "mag_filter",
                "mip_filter",
                "wrap_u",
                "wrap_v",
            ])
            .one_of(&[&["path"], &["model", "image"]]),
        Entry::asset("sounds", false)
            .fields(&["id", "path", "stream"])
            .required_fields(&["id", "path"])
            .default("stream", Toml::boolean(false)),
        Entry::asset("environments", false)
            .fields(&["id", "path", "atmosphere", "capture"])
            .required_fields(&["id"])
            .default("capture", Toml::boolean(false))
            .one_of(&[&["path"], &["atmosphere"], &["capture"]])
            .objects(&["environment.atmosphere"]),
        Entry::asset("meshes", true)
            .fields(&["id", "shape", "vertices", "model", "mesh", "primitive"])
            .required_fields(&["id"])
            .one_of(&[&["shape"], &["vertices"], &["model", "mesh", "primitive"]])
            .objects(&["mesh.vertex"]),
        material_entry(),
        Entry::asset("animations", false)
            .fields(&["id", "model", "animation", "targets"])
            .required_fields(&["id", "model", "animation", "targets"]),
        Entry::asset("graphs", false)
            .fields(&["id", "entry", "parameters", "states", "transitions"])
            .required_fields(&["id", "entry", "states"])
            .default("parameters", Toml::array(Vec::new()))
            .default("transitions", Toml::array(Vec::new()))
            .objects(&[
                "graph.parameter",
                "graph.state",
                "graph.transition",
                "graph.condition",
            ]),
    ]
}

fn objects() -> Vec<Entry> {
    vec![
        Entry::object("mesh.vertex")
            .fields(&["position", "normal", "uv", "uv1", "color", "tangent"])
            .required_fields(&["position", "normal", "uv"])
            .default("uv1", numbers(&[0.0, 0.0]))
            .default("color", numbers(&[1.0, 1.0, 1.0, 1.0]))
            .default("tangent", numbers(&[0.0, 0.0, 0.0, 0.0])),
        Entry::object("material.texture_transform")
            .fields(&["offset", "rotation", "scale"])
            .default("offset", numbers(&[0.0, 0.0]))
            .default("rotation", Toml::from(0.0))
            .default("scale", numbers(&[1.0, 1.0])),
        Entry::object("environment.atmosphere")
            .fields(&[
                "sun_elevation",
                "sun_azimuth",
                "sun_intensity",
                "rayleigh",
                "mie",
                "mie_anisotropy",
                "ozone",
                "ground_albedo",
                "altitude",
            ])
            .required_fields(&[
                "sun_elevation",
                "sun_azimuth",
                "sun_intensity",
                "rayleigh",
                "mie",
                "mie_anisotropy",
                "ozone",
                "ground_albedo",
                "altitude",
            ]),
        Entry::object("graph.parameter")
            .fields(&["name", "number", "boolean"])
            .required_fields(&["name"])
            .one_of(&[&["number"], &["boolean"]]),
        Entry::object("graph.state")
            .fields(&["id", "clip", "speed", "looped"])
            .required_fields(&["id", "clip", "speed", "looped"]),
        Entry::object("graph.transition")
            .fields(&["from", "to", "fade", "exit", "conditions"])
            .required_fields(&["from", "to", "fade", "exit"])
            .default("conditions", Toml::array(Vec::new())),
        Entry::object("graph.condition")
            .fields(&["parameter", "comparison", "number", "boolean"])
            .required_fields(&["parameter", "comparison"])
            .one_of(&[&["number"], &["boolean"]]),
    ]
}

pub fn asset_schema() -> Toml {
    Toml::array(entries().into_iter().map(Entry::render).collect())
}

pub fn object_schema() -> Toml {
    Toml::array(objects().into_iter().map(Entry::render).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_name(items: Toml) -> Vec<(String, Vec<(String, Toml)>)> {
        items
            .array_items("the schema")
            .unwrap()
            .into_iter()
            .map(|item| {
                let fields = item.object_fields("an entry").unwrap();
                let name = fields
                    .iter()
                    .find(|(name, _)| name == "name")
                    .unwrap()
                    .1
                    .clone()
                    .string_value("name")
                    .unwrap();
                (name, fields)
            })
            .collect()
    }

    #[test]
    fn every_asset_section_is_described() {
        let names = by_name(asset_schema())
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "models",
                "images",
                "sounds",
                "environments",
                "meshes",
                "materials",
                "animations",
                "graphs"
            ]
        );
        let objects = by_name(object_schema())
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        assert_eq!(
            objects,
            [
                "mesh.vertex",
                "material.texture_transform",
                "environment.atmosphere",
                "graph.parameter",
                "graph.state",
                "graph.transition",
                "graph.condition"
            ]
        );
    }

    #[test]
    fn material_defaults_and_required_fields_are_listed() {
        let entries = by_name(asset_schema());
        let (_, material) = entries
            .iter()
            .find(|(name, _)| name == "materials")
            .expect("the schema describes materials");
        let field = |key: &str| {
            material
                .iter()
                .find(|(name, _)| name == key)
                .unwrap_or_else(|| panic!("materials hold {key}"))
                .1
                .clone()
        };
        let required = field("required_fields")
            .array_items("required fields")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("required field").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            required,
            [
                "id",
                "base_color",
                "alpha",
                "alpha_mode",
                "alpha_cutoff",
                "metallic",
                "roughness",
                "normal_scale",
                "occlusion_strength",
                "emissive"
            ]
        );
        let defaults = field("defaults").object_fields("defaults").unwrap();
        let default = |key: &str| {
            defaults
                .iter()
                .find(|(name, _)| name == key)
                .unwrap_or_else(|| panic!("defaults hold {key}"))
                .1
                .clone()
        };
        assert!(
            !default("double_sided")
                .boolean_value("double sided")
                .unwrap()
        );
        assert_eq!(default("ior").f32_value("ior").unwrap(), 1.5);
        assert!(default("attenuation_distance").is_infinite());
        assert_eq!(
            default("specular_color")
                .array_items("specular color")
                .unwrap()
                .len(),
            3
        );
        let fields = field("fields")
            .array_items("fields")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("field").unwrap())
            .collect::<Vec<_>>();
        for slot in TEXTURE_SLOTS {
            for suffix in ["_image", "_coordinate", "_transform"] {
                assert!(fields.contains(&format!("{slot}{suffix}")));
            }
        }
        assert_eq!(TEXTURE_SLOTS.len(), crate::TEXTURE_SLOTS);
    }

    #[test]
    fn one_of_groups_describe_alternative_sources() {
        let entries = by_name(asset_schema());
        let images = entries
            .iter()
            .find(|(name, _)| name == "images")
            .expect("images");
        let variants = images
            .1
            .iter()
            .find(|(name, _)| name == "one_of")
            .unwrap()
            .1
            .clone()
            .array_items("one_of")
            .unwrap();
        assert_eq!(variants.len(), 2);
    }
}

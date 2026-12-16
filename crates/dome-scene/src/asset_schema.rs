use crate::component::ReferenceKind;
use crate::field_schema::{
    FieldMetadata, FieldRange, FieldType, LengthRange, VectorSize, field_maps,
};
use crate::schema::EnumDomain;
use dome_toml::Toml;
use std::sync::LazyLock;

const MODEL_REF: &[ReferenceKind] = &[ReferenceKind::Model];
const IMAGE_REF: &[ReferenceKind] = &[ReferenceKind::Image];
const ANIMATION_REF: &[ReferenceKind] = &[ReferenceKind::Animation];
const ANIMATION_TARGET_REFS: &[ReferenceKind] = &[ReferenceKind::Node, ReferenceKind::Material];

struct AssetField {
    name: String,
    kind: FieldType,
    range: Option<FieldRange>,
    domain: Option<&'static str>,
    references: &'static [ReferenceKind],
}

impl AssetField {
    fn new(name: impl Into<String>, kind: FieldType) -> Self {
        Self {
            name: name.into(),
            kind,
            range: None,
            domain: None,
            references: &[],
        }
    }
}

struct Entry {
    name: &'static str,
    required: Option<bool>,
    fields: Vec<AssetField>,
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

    fn schema_object(name: &'static str) -> Self {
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

    fn push(mut self, field: AssetField) -> Self {
        self.fields.push(field);
        self
    }

    fn text(self, name: &str) -> Self {
        self.push(AssetField::new(name, FieldType::Text))
    }

    fn enum_text(self, name: &str, domain: &'static str) -> Self {
        let mut field = AssetField::new(name, FieldType::Text);
        field.domain = Some(domain);
        self.push(field)
    }

    fn reference_text(self, name: &str, references: &'static [ReferenceKind]) -> Self {
        let mut field = AssetField::new(name, FieldType::Text);
        field.references = references;
        self.push(field)
    }

    fn number(self, name: &str, range: FieldRange) -> Self {
        let mut field = AssetField::new(name, FieldType::Number);
        field.range = Some(range);
        self.push(field)
    }

    fn whole(self, name: &str) -> Self {
        self.push(AssetField::new(name, FieldType::Whole))
    }

    fn boolean(self, name: &str) -> Self {
        self.push(AssetField::new(name, FieldType::Bool))
    }

    fn vector(self, name: &str, range: FieldRange, size: VectorSize) -> Self {
        let mut field = AssetField::new(name, FieldType::Vector(size));
        field.range = Some(range);
        self.push(field)
    }

    fn texts(self, name: &str, length: LengthRange) -> Self {
        self.push(AssetField::new(name, FieldType::Texts(length)))
    }

    fn object(self, name: &str) -> Self {
        self.push(AssetField::new(name, FieldType::Object))
    }

    fn object_list(self, name: &str, length: LengthRange) -> Self {
        self.push(AssetField::new(name, FieldType::Objects(length)))
    }

    fn references(mut self, name: &str, references: &'static [ReferenceKind]) -> Self {
        self.field_mut(name).references = references;
        self
    }

    fn field_mut(&mut self, name: &str) -> &mut AssetField {
        self.fields
            .iter_mut()
            .find(|field| field.name == name)
            .unwrap_or_else(|| panic!("the schema entry {} holds no field {name}", self.name))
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

    fn nested_objects(mut self, names: &[&str]) -> Self {
        self.objects = names.iter().map(|name| String::from(*name)).collect();
        self
    }

    fn render(&self) -> Toml {
        let names = self
            .fields
            .iter()
            .map(|field| field.name.clone())
            .collect::<Vec<_>>();
        let one_of = self.one_of.iter().map(|group| strings(group)).collect();
        let mut fields = vec![("name", Toml::string(self.name))];
        if let Some(required) = self.required {
            fields.push(("required", Toml::boolean(required)));
        }
        fields.push(("fields", strings(&names)));
        fields.push(("required_fields", strings(&self.required_fields)));
        fields.push(("defaults", Toml::object(self.defaults.clone())));
        fields.push(("one_of", Toml::array(one_of)));
        fields.extend(field_maps(self.fields.iter().map(|field| FieldMetadata {
            name: field.name.as_str(),
            kind: field.kind,
            range: field.range,
            domain: field.domain,
            references: field.references,
            allow_empty: false,
        })));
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

fn material_entry() -> Entry {
    let mut entry = Entry::asset("materials", true)
        .text("id")
        .vector("base_color", FieldRange::unit(), VectorSize::Three)
        .number("alpha", FieldRange::unit())
        .enum_text("alpha_mode", "alpha_mode")
        .number("alpha_cutoff", FieldRange::unit())
        .boolean("double_sided")
        .number("metallic", FieldRange::unit())
        .number("roughness", FieldRange::unit())
        .number("normal_scale", FieldRange::finite())
        .number("occlusion_strength", FieldRange::unit())
        .vector("emissive", FieldRange::unit(), VectorSize::Three)
        .number("emissive_strength", FieldRange::non_negative())
        .number("dielectric", FieldRange::unit())
        .boolean("unlit")
        .number("clearcoat", FieldRange::unit())
        .number("clearcoat_roughness", FieldRange::unit())
        .number("clearcoat_normal_scale", FieldRange::finite())
        .number("specular", FieldRange::unit())
        .vector(
            "specular_color",
            FieldRange::non_negative(),
            VectorSize::Three,
        )
        .vector("sheen_color", FieldRange::unit(), VectorSize::Three)
        .number("sheen_roughness", FieldRange::unit())
        .number("anisotropy", FieldRange::unit())
        .number("anisotropy_rotation", FieldRange::finite())
        .number("ior", FieldRange::at_least(1.0))
        .number("transmission", FieldRange::unit())
        .number("thickness", FieldRange::non_negative())
        .vector("attenuation_color", FieldRange::unit(), VectorSize::Three)
        .number(
            "attenuation_distance",
            FieldRange::positive().infinite_allowed(),
        )
        .number("iridescence", FieldRange::unit())
        .number("iridescence_ior", FieldRange::at_least(1.0))
        .number("iridescence_thickness_minimum", FieldRange::non_negative())
        .number("iridescence_thickness_maximum", FieldRange::non_negative())
        .number("dispersion", FieldRange::non_negative())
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
        .nested_objects(&["material.texture_transform"]);
    for slot in crate::TEXTURE_SLOT_NAMES {
        let image = format!("{slot}_image");
        let coordinate = format!("{slot}_coordinate");
        let held = format!("{slot}_transform");
        entry = entry
            .reference_text(&image, IMAGE_REF)
            .enum_text(&coordinate, "texture_coordinate")
            .object(&held)
            .default(coordinate, Toml::string("first"))
            .default(held, transform());
    }
    entry
}

fn entries() -> Vec<Entry> {
    vec![
        Entry::asset("models", false)
            .text("id")
            .text("path")
            .required_fields(&["id", "path"]),
        Entry::asset("images", true)
            .text("id")
            .text("path")
            .reference_text("model", MODEL_REF)
            .whole("image")
            .enum_text("min_filter", "filter_mode")
            .enum_text("mag_filter", "filter_mode")
            .enum_text("mip_filter", "mip_filter")
            .enum_text("wrap_u", "address_mode")
            .enum_text("wrap_v", "address_mode")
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
            .text("id")
            .text("path")
            .boolean("stream")
            .required_fields(&["id", "path"])
            .default("stream", Toml::boolean(false)),
        Entry::asset("environments", false)
            .text("id")
            .text("path")
            .object("atmosphere")
            .boolean("capture")
            .required_fields(&["id"])
            .default("capture", Toml::boolean(false))
            .one_of(&[&["path"], &["atmosphere"], &["capture"]])
            .nested_objects(&["environment.atmosphere"]),
        Entry::asset("meshes", true)
            .text("id")
            .enum_text("shape", "mesh_shape")
            .object_list("vertices", LengthRange::at_least(3).multiple_of(3))
            .reference_text("model", MODEL_REF)
            .whole("mesh")
            .whole("primitive")
            .required_fields(&["id"])
            .one_of(&[&["shape"], &["vertices"], &["model", "mesh", "primitive"]])
            .nested_objects(&["mesh.vertex"]),
        material_entry(),
        Entry::asset("animations", false)
            .text("id")
            .reference_text("model", MODEL_REF)
            .whole("animation")
            .texts("targets", LengthRange::at_least(1))
            .references("targets", ANIMATION_TARGET_REFS)
            .required_fields(&["id", "model", "animation", "targets"]),
        Entry::asset("graphs", false)
            .text("id")
            .text("entry")
            .object_list("parameters", LengthRange::any())
            .object_list("states", LengthRange::at_least(1))
            .object_list("transitions", LengthRange::any())
            .required_fields(&["id", "entry", "states"])
            .default("parameters", Toml::array(Vec::new()))
            .default("transitions", Toml::array(Vec::new()))
            .nested_objects(&[
                "graph.parameter",
                "graph.state",
                "graph.transition",
                "graph.condition",
            ]),
    ]
}

fn objects() -> Vec<Entry> {
    vec![
        Entry::schema_object("mesh.vertex")
            .vector("position", FieldRange::finite(), VectorSize::Three)
            .vector("normal", FieldRange::finite(), VectorSize::Three)
            .vector("uv", FieldRange::finite(), VectorSize::Two)
            .vector("uv1", FieldRange::finite(), VectorSize::Two)
            .vector("color", FieldRange::finite(), VectorSize::Four)
            .vector("tangent", FieldRange::finite(), VectorSize::Four)
            .required_fields(&["position", "normal", "uv"])
            .default("uv1", numbers(&[0.0, 0.0]))
            .default("color", numbers(&[1.0, 1.0, 1.0, 1.0]))
            .default("tangent", numbers(&[0.0, 0.0, 0.0, 0.0])),
        Entry::schema_object("material.texture_transform")
            .vector("offset", FieldRange::finite(), VectorSize::Two)
            .number("rotation", FieldRange::finite())
            .vector("scale", FieldRange::finite(), VectorSize::Two)
            .default("offset", numbers(&[0.0, 0.0]))
            .default("rotation", Toml::from(0.0))
            .default("scale", numbers(&[1.0, 1.0])),
        Entry::schema_object("environment.atmosphere")
            .number("sun_elevation", FieldRange::between(-90.0, 90.0))
            .number("sun_azimuth", FieldRange::finite())
            .number("sun_intensity", FieldRange::positive())
            .number("rayleigh", FieldRange::non_negative())
            .number("mie", FieldRange::non_negative())
            .number("mie_anisotropy", FieldRange::exclusive_between(-1.0, 1.0))
            .number("ozone", FieldRange::non_negative())
            .vector("ground_albedo", FieldRange::unit(), VectorSize::Three)
            .number(
                "altitude",
                FieldRange::at_least(0.0)
                    .with_max_exclusive(dome_render::abi::ATMOSPHERE_THICKNESS * 1000.0),
            )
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
        Entry::schema_object("graph.parameter")
            .text("name")
            .number("number", FieldRange::finite())
            .boolean("boolean")
            .required_fields(&["name"])
            .one_of(&[&["number"], &["boolean"]]),
        Entry::schema_object("graph.state")
            .text("id")
            .reference_text("clip", ANIMATION_REF)
            .number("speed", FieldRange::finite())
            .boolean("looped")
            .required_fields(&["id", "clip", "speed", "looped"]),
        Entry::schema_object("graph.transition")
            .text("from")
            .text("to")
            .number("fade", FieldRange::non_negative())
            .number("exit", FieldRange::unit())
            .object_list("conditions", LengthRange::any())
            .required_fields(&["from", "to", "fade", "exit"])
            .default("conditions", Toml::array(Vec::new())),
        Entry::schema_object("graph.condition")
            .text("parameter")
            .enum_text("comparison", "comparison")
            .number("number", FieldRange::finite())
            .boolean("boolean")
            .required_fields(&["parameter", "comparison"])
            .one_of(&[&["number"], &["boolean"]]),
    ]
}

static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(entries);
static OBJECTS: LazyLock<Vec<Entry>> = LazyLock::new(objects);

fn entry_of(name: &str) -> &'static Entry {
    ENTRIES
        .iter()
        .chain(OBJECTS.iter())
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("the schema holds no entry {name}"))
}

pub fn entry_fields(name: &str) -> Vec<FieldMetadata<'static>> {
    entry_of(name)
        .fields
        .iter()
        .map(|field| FieldMetadata {
            name: field.name.as_str(),
            kind: field.kind,
            range: field.range,
            domain: field.domain,
            references: field.references,
            allow_empty: false,
        })
        .collect()
}

fn field_of(entry: &str, field: &str) -> &'static AssetField {
    entry_of(entry)
        .fields
        .iter()
        .find(|held| held.name == field)
        .unwrap_or_else(|| panic!("the schema entry {entry} holds no field {field}"))
}

fn enum_values(domain: &str) -> &'static [&'static str] {
    ENUM_DOMAINS
        .iter()
        .find(|held| held.name == domain)
        .map(|held| held.values)
        .unwrap_or_else(|| panic!("the schema declares no enum domain {domain}"))
}

fn check_domain_value(domain: &str, value: &str, what: &str) -> Result<(), String> {
    if enum_values(domain).contains(&value) {
        Ok(())
    } else {
        Err(format!("{what} holds {value}, which is no {domain}"))
    }
}

fn check_field_domain(field: &AssetField, value: &Toml, what: &str) -> Result<(), String> {
    let Some(domain) = field.domain else {
        return Ok(());
    };
    match field.kind {
        FieldType::Text => {
            let name = value.clone().string_value(what)?;
            check_domain_value(domain, &name, what)
        }
        FieldType::Texts(_) => {
            for item in value.clone().array_items(what)? {
                let name = item.string_value(what)?;
                check_domain_value(domain, &name, what)?;
            }
            Ok(())
        }
        _ => panic!(
            "the schema field {} bounds the enum domain {domain} on no text field",
            field.name
        ),
    }
}

pub(crate) fn default_value(entry: &str, field: &str) -> Option<Toml> {
    entry_of(entry)
        .defaults
        .iter()
        .find(|(name, _)| name == field)
        .map(|(_, value)| value.clone())
}

pub(crate) fn take_or_default(
    fields: &mut dome_toml::Fields,
    entry: &str,
    field: &str,
) -> Option<Toml> {
    fields.take(field).or_else(|| default_value(entry, field))
}

pub(crate) fn check_required(entry: &str, value: &Toml, what: &str) -> Result<(), String> {
    let held = entry_of(entry);
    let present = value.clone().object_fields(what)?;
    for field in &held.required_fields {
        if !present.iter().any(|(name, _)| name == field) {
            return Err(format!("{what} holds no {field}"));
        }
    }
    Ok(())
}

pub(crate) fn check_entry_complete(entry: &str, value: &Toml, what: &str) -> Result<(), String> {
    check_entry(entry, value, what)?;
    check_required(entry, value, what)
}

fn same_value(first: &Toml, second: &Toml) -> bool {
    if first.is_number() && second.is_number() {
        first.clone().f32_value("a value").ok() == second.clone().f32_value("a value").ok()
    } else {
        first == second
    }
}

pub(crate) fn choose_one_of(entry_name: &str, value: &Toml, what: &str) -> Result<usize, String> {
    let entry = entry_of(entry_name);
    assert!(
        !entry.one_of.is_empty(),
        "the schema entry {entry_name} declares no one_of",
    );
    let fields = value.clone().object_fields(what)?;
    let active = |name: &str| -> bool {
        let Some((_, held)) = fields.iter().find(|(key, _)| key == name) else {
            return false;
        };
        match entry.defaults.iter().find(|(key, _)| key == name) {
            Some((_, default)) => !same_value(held, default),
            None => true,
        }
    };
    let mut selected = None;
    for (at, group) in entry.one_of.iter().enumerate() {
        if group.iter().all(|name| active(name)) {
            if selected.is_some() {
                return Err(format!("{what} holds more than one of its alternatives"));
            }
            selected = Some(at);
        }
    }
    let Some(selected) = selected else {
        let alternatives = entry
            .one_of
            .iter()
            .map(|group| group.join("+"))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!("{what} holds no single one of {alternatives}"));
    };
    for (at, group) in entry.one_of.iter().enumerate() {
        if at == selected {
            continue;
        }
        if let Some(stray) = group.iter().find(|name| active(name)) {
            return Err(format!(
                "{what} holds {stray} beside its selected alternative"
            ));
        }
    }
    Ok(selected)
}

pub(crate) fn check_entry(name: &str, value: &Toml, what: &str) -> Result<(), String> {
    let entry = entry_of(name);
    for (key, held) in value.clone().object_fields(what)? {
        let Some(field) = entry.fields.iter().find(|field| field.name == key) else {
            continue;
        };
        let field_what = format!("the {key} of {what}");
        field.kind.check_value(&held, field.range, &field_what)?;
        check_field_domain(field, &held, &field_what)?;
    }
    Ok(())
}

pub(crate) fn parse_enum<T>(
    entry: &str,
    field: &str,
    value: Toml,
    what: &str,
    convert: impl Fn(&str) -> Option<T>,
) -> Result<T, String> {
    let held = field_of(entry, field);
    let domain = held
        .domain
        .unwrap_or_else(|| panic!("the schema field {entry}.{field} declares no enum domain"));
    let name = value.string_value(what)?;
    check_domain_value(domain, &name, what)?;
    match convert(&name) {
        Some(value) => Ok(value),
        None => panic!("the schema domain {domain} lists {name} which its parser rejects"),
    }
}

pub(crate) fn parse_reference(
    entry: &str,
    field: &str,
    value: Toml,
    what: &str,
) -> Result<String, String> {
    let held = field_of(entry, field);
    assert!(
        !held.references.is_empty(),
        "the schema field {entry}.{field} declares no references"
    );
    let id = value.string_value(what)?;
    if !crate::valid_id(&id) {
        let names = held
            .references
            .iter()
            .map(|kind| kind.name())
            .collect::<Vec<_>>()
            .join(" or ");
        return Err(format!("{what} holds the {names} id {id}"));
    }
    Ok(id)
}

pub(crate) fn check_references(
    scene: &crate::scene::Scene,
    entry: &str,
    value: &Toml,
    what: &str,
) -> Result<(), String> {
    for (key, held) in value.clone().object_fields(what)? {
        let Some(field) = entry_of(entry)
            .fields
            .iter()
            .find(|field| field.name == key)
        else {
            continue;
        };
        if field.references.is_empty() {
            continue;
        }
        let field_what = format!("the {key} of {what}");
        let ids = match field.kind {
            FieldType::Text => vec![held.string_value(&field_what)?],
            FieldType::Texts(_) => held
                .array_items(&field_what)?
                .into_iter()
                .map(|item| item.string_value(&field_what))
                .collect::<Result<Vec<_>, String>>()?,
            _ => panic!("the schema field {entry}.{key} declares references on no text field"),
        };
        for id in ids {
            if !crate::valid_id(&id) {
                return Err(format!("{field_what} holds the id {id}"));
            }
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
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn reference_fields(entry: &str) -> Vec<&'static str> {
    entry_of(entry)
        .fields
        .iter()
        .filter(|field| !field.references.is_empty())
        .map(|field| field.name.as_str())
        .collect()
}

pub fn asset_schema() -> Toml {
    Toml::array(ENTRIES.iter().map(Entry::render).collect())
}

static ENUM_DOMAINS: &[EnumDomain] = &[
    EnumDomain {
        name: "filter_mode",
        values: crate::image::FILTER_NAMES,
    },
    EnumDomain {
        name: "mip_filter",
        values: crate::image::MIP_FILTER_NAMES,
    },
    EnumDomain {
        name: "address_mode",
        values: crate::image::ADDRESS_NAMES,
    },
    EnumDomain {
        name: "alpha_mode",
        values: dome_render::AlphaMode::NAMES,
    },
    EnumDomain {
        name: "texture_coordinate",
        values: dome_render::TextureCoordinate::NAMES,
    },
    EnumDomain {
        name: "mesh_shape",
        values: crate::shape::Shape::NAMES,
    },
    EnumDomain {
        name: "comparison",
        values: dome_animation::Comparison::NAMES,
    },
];

pub fn enum_domains() -> &'static [EnumDomain] {
    ENUM_DOMAINS
}

pub fn object_schema() -> Toml {
    Toml::array(OBJECTS.iter().map(Entry::render).collect())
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
        for slot in crate::TEXTURE_SLOT_NAMES {
            for suffix in ["_image", "_coordinate", "_transform"] {
                assert!(fields.contains(&format!("{slot}{suffix}")));
            }
        }
        assert_eq!(crate::TEXTURE_SLOT_NAMES.len(), crate::TEXTURE_SLOTS);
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

    fn entry_field<'a>(entry: &'a [(String, Toml)], name: &str) -> Option<&'a Toml> {
        entry
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    #[test]
    fn asset_entries_declare_their_enum_domains() {
        let entries = by_name(asset_schema());
        let entry = |name: &str| {
            entries
                .iter()
                .find(|(held, _)| held == name)
                .unwrap_or_else(|| panic!("the schema describes {name}"))
                .1
                .clone()
        };
        let images = entry("images");
        let enums = entry_field(&images, "enums")
            .expect("images list their enums")
            .clone()
            .object_fields("image enums")
            .unwrap();
        let domain = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("the enums hold {name}"))
                .1
                .clone()
                .string_value(name)
                .unwrap()
        };
        assert_eq!(domain(&enums, "min_filter"), "filter_mode");
        assert_eq!(domain(&enums, "mag_filter"), "filter_mode");
        assert_eq!(domain(&enums, "mip_filter"), "mip_filter");
        assert_eq!(domain(&enums, "wrap_u"), "address_mode");
        assert_eq!(domain(&enums, "wrap_v"), "address_mode");
        let materials = entry("materials");
        let enums = entry_field(&materials, "enums")
            .expect("materials list their enums")
            .clone()
            .object_fields("material enums")
            .unwrap();
        assert_eq!(domain(&enums, "alpha_mode"), "alpha_mode");
        for slot in crate::TEXTURE_SLOT_NAMES {
            assert_eq!(
                domain(&enums, &format!("{slot}_coordinate")),
                "texture_coordinate"
            );
        }
        let meshes = entry("meshes");
        let enums = entry_field(&meshes, "enums")
            .expect("meshes list their enums")
            .clone()
            .object_fields("mesh enums")
            .unwrap();
        assert_eq!(domain(&enums, "shape"), "mesh_shape");
        let objects = by_name(object_schema());
        let condition = objects
            .iter()
            .find(|(name, _)| name == "graph.condition")
            .expect("graph conditions")
            .1
            .clone();
        let enums = entry_field(&condition, "enums")
            .expect("graph conditions list their enums")
            .clone()
            .object_fields("condition enums")
            .unwrap();
        assert_eq!(domain(&enums, "comparison"), "comparison");
    }

    #[test]
    fn enum_domains_match_the_parsers_of_their_values() {
        let domains = super::enum_domains();
        let domain = |name: &str| {
            domains
                .iter()
                .find(|domain| domain.name == name)
                .unwrap_or_else(|| panic!("the schema declares {name}"))
                .values
        };
        assert_eq!(domain("filter_mode"), crate::image::FILTER_NAMES);
        assert_eq!(domain("mip_filter"), crate::image::MIP_FILTER_NAMES);
        assert_eq!(domain("address_mode"), crate::image::ADDRESS_NAMES);
        assert_eq!(domain("alpha_mode"), dome_render::AlphaMode::NAMES);
        assert_eq!(
            domain("texture_coordinate"),
            dome_render::TextureCoordinate::NAMES
        );
        assert_eq!(domain("mesh_shape"), crate::shape::Shape::NAMES);
        assert_eq!(domain("comparison"), dome_animation::Comparison::NAMES);
        for name in crate::image::FILTER_NAMES {
            assert!(crate::image::filter_of(name).is_some(), "{name}");
        }
        for name in crate::image::MIP_FILTER_NAMES {
            assert!(crate::image::mip_of(name).is_some(), "{name}");
        }
        for name in crate::image::ADDRESS_NAMES {
            assert!(crate::image::address_of(name).is_some(), "{name}");
        }
        for name in dome_render::AlphaMode::NAMES {
            assert!(dome_render::AlphaMode::of(name).is_some(), "{name}");
        }
        for name in dome_render::TextureCoordinate::NAMES {
            assert!(dome_render::TextureCoordinate::of(name).is_some(), "{name}");
        }
        for name in crate::shape::Shape::NAMES {
            assert!(crate::shape::Shape::from_name(name).is_some(), "{name}");
        }
        for name in dome_animation::Comparison::NAMES {
            assert!(dome_animation::Comparison::of(name).is_some(), "{name}");
        }
        let mut names = domains.iter().map(|domain| domain.name).collect::<Vec<_>>();
        let total = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), total, "every enum domain has one name");
        for domain in domains {
            assert!(!domain.values.is_empty(), "{} lists values", domain.name);
        }
    }

    #[test]
    fn asset_fields_declare_types_ranges_and_references() {
        let known = ReferenceKind::ALL
            .iter()
            .map(|kind| kind.name())
            .collect::<Vec<_>>();
        for (name, fields) in by_name(asset_schema())
            .into_iter()
            .chain(by_name(object_schema()))
        {
            let list = |key: &str| {
                fields
                    .iter()
                    .find(|(name, _)| name == key)
                    .unwrap_or_else(|| panic!("{name} holds {key}"))
                    .1
                    .clone()
            };
            let names = list("fields")
                .array_items("fields")
                .unwrap()
                .into_iter()
                .map(|item| item.string_value("field").unwrap())
                .collect::<Vec<_>>();
            let types = list("types").object_fields("types").unwrap();
            assert_eq!(
                types
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>(),
                names.iter().map(String::as_str).collect::<Vec<_>>(),
                "{name} types every field",
            );
            for (_, kind) in types {
                let kind = kind.string_value("type").unwrap();
                assert!(
                    [
                        "number", "whole", "boolean", "text", "vector", "numbers", "texts",
                        "object", "objects"
                    ]
                    .contains(&kind.as_str()),
                    "{name} declares the type {kind}",
                );
            }
            let types = list("types").object_fields("types").unwrap();
            let ranges = list("ranges").object_fields("ranges").unwrap();
            for (key, _) in &ranges {
                assert!(names.contains(key), "{name} ranges listed field {key}");
            }
            for (key, kind) in &types {
                let kind = kind.clone().string_value("type").unwrap();
                if ["number", "vector", "numbers"].contains(&kind.as_str()) {
                    assert!(
                        ranges.iter().any(|(held, _)| held == key),
                        "{name} ranges its {kind} field {key}",
                    );
                }
            }
            let references = list("references").object_fields("references").unwrap();
            for (key, kinds) in references {
                assert!(names.contains(&key), "{name} references listed field {key}");
                for kind in kinds.array_items("reference kinds").unwrap() {
                    let kind = kind.string_value("kind").unwrap();
                    assert!(known.contains(&kind.as_str()), "{name} names kind {kind}");
                }
            }
        }
    }

    #[test]
    fn material_fields_declare_their_types_ranges_and_references() {
        let entries = by_name(asset_schema());
        let material = entries
            .iter()
            .find(|(name, _)| name == "materials")
            .unwrap()
            .1
            .clone();
        let field = |key: &str| {
            material
                .iter()
                .find(|(name, _)| name == key)
                .unwrap()
                .1
                .clone()
        };
        let types = field("types").object_fields("types").unwrap();
        let kind = |name: &str| {
            types
                .iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
                .string_value("type")
                .unwrap()
        };
        assert_eq!(kind("base_color"), "vector");
        assert_eq!(kind("alpha"), "number");
        assert_eq!(kind("double_sided"), "boolean");
        assert_eq!(kind("alpha_mode"), "text");
        assert_eq!(kind("base_color_image"), "text");
        assert_eq!(kind("base_color_transform"), "object");
        let ranges = field("ranges").object_fields("ranges").unwrap();
        let range = |name: &str| {
            ranges
                .iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("materials range {name}"))
                .1
                .clone()
                .object_fields("range")
                .unwrap()
        };
        let bound = |fields: &[(String, Toml)], key: &str| {
            fields
                .iter()
                .find(|(name, _)| name == key)
                .unwrap()
                .1
                .clone()
                .f32_value(key)
                .unwrap()
        };
        let unit = range("alpha");
        assert_eq!(bound(&unit, "min"), 0.0);
        assert_eq!(bound(&unit, "max"), 1.0);
        let ior = range("ior");
        assert_eq!(bound(&ior, "min"), 1.0);
        let distance = range("attenuation_distance");
        assert_eq!(bound(&distance, "min"), 0.0);
        assert!(
            !distance
                .iter()
                .find(|(key, _)| key == "finite")
                .unwrap()
                .1
                .clone()
                .boolean_value("finite")
                .unwrap()
        );
        assert!(
            distance
                .iter()
                .find(|(key, _)| key == "min_exclusive")
                .unwrap()
                .1
                .clone()
                .boolean_value("min_exclusive")
                .unwrap()
        );
        let references = field("references").object_fields("references").unwrap();
        for slot in crate::TEXTURE_SLOT_NAMES {
            let held = references
                .iter()
                .find(|(name, _)| name == &format!("{slot}_image"))
                .unwrap();
            let kinds = held
                .1
                .clone()
                .array_items("reference kinds")
                .unwrap()
                .into_iter()
                .map(|item| item.string_value("kind").unwrap())
                .collect::<Vec<_>>();
            assert_eq!(kinds, ["image"]);
        }
    }

    #[test]
    fn asset_entries_declare_their_references() {
        let entries = by_name(asset_schema());
        let entry = |name: &str| {
            entries
                .iter()
                .find(|(held, _)| held == name)
                .unwrap()
                .1
                .clone()
        };
        let references = |entry: &[(String, Toml)]| {
            entry
                .iter()
                .find(|(key, _)| key == "references")
                .unwrap()
                .1
                .clone()
                .object_fields("references")
                .unwrap()
        };
        let kinds = |fields: &[(String, Toml)], name: &str| {
            fields
                .iter()
                .find(|(key, _)| key == name)
                .unwrap_or_else(|| panic!("references hold {name}"))
                .1
                .clone()
                .array_items("kinds")
                .unwrap()
                .into_iter()
                .map(|item| item.string_value("kind").unwrap())
                .collect::<Vec<_>>()
        };
        let images = references(&entry("images"));
        assert_eq!(kinds(&images, "model"), ["model"]);
        let meshes = references(&entry("meshes"));
        assert_eq!(kinds(&meshes, "model"), ["model"]);
        let animations = references(&entry("animations"));
        assert_eq!(kinds(&animations, "model"), ["model"]);
        assert_eq!(kinds(&animations, "targets"), ["node", "material"]);
        let objects = by_name(object_schema());
        let state = objects
            .iter()
            .find(|(name, _)| name == "graph.state")
            .unwrap()
            .1
            .clone();
        let state_references = references(&state);
        assert_eq!(kinds(&state_references, "clip"), ["animation"]);
    }

    #[test]
    fn checking_an_entry_rejects_out_of_range_and_mistyped_fields() {
        assert!(
            check_entry(
                "materials",
                &Toml::object([("alpha", Toml::from(0.5))]),
                "m"
            )
            .is_ok()
        );
        assert!(
            check_entry(
                "materials",
                &Toml::object([("alpha", Toml::from(1.5))]),
                "m"
            )
            .is_err()
        );
        assert!(
            check_entry(
                "materials",
                &Toml::object([("alpha", Toml::string("half"))]),
                "m",
            )
            .is_err()
        );
        assert!(
            check_entry(
                "materials",
                &Toml::object([("base_color", numbers(&[1.0, 0.2, 0.3]))]),
                "m",
            )
            .is_ok()
        );
        assert!(
            check_entry(
                "materials",
                &Toml::object([("base_color", numbers(&[2.0, 0.2, 0.3]))]),
                "m",
            )
            .is_err()
        );
        assert!(
            check_entry(
                "graphs",
                &Toml::object([("states", Toml::array(Vec::new()))]),
                "g",
            )
            .is_err()
        );
        assert!(
            check_entry(
                "graphs",
                &Toml::object([("states", Toml::string("idle"))]),
                "g",
            )
            .is_err()
        );
    }

    #[test]
    fn vector_dimensions_and_length_bounds_are_declared_and_enforced() {
        let value = |fields: &[(String, Toml)], key: &str| {
            entry_field(fields, key)
                .unwrap_or_else(|| panic!("the entry holds {key}"))
                .clone()
        };
        let entries = by_name(asset_schema());
        let entry = |name: &str| {
            entries
                .iter()
                .find(|(held, _)| held == name)
                .unwrap()
                .1
                .clone()
        };
        let objects = by_name(object_schema());
        let object = |name: &str| {
            objects
                .iter()
                .find(|(held, _)| held == name)
                .unwrap()
                .1
                .clone()
        };
        let map = |fields: &[(String, Toml)], key: &str| {
            entry_field(fields, key)
                .unwrap_or_else(|| panic!("the entry holds {key}"))
                .clone()
                .object_fields(key)
                .unwrap()
        };
        let dimensions = map(&entry("materials"), "dimensions");
        assert_eq!(
            value(&dimensions, "base_color")
                .u64_value("dimension")
                .unwrap(),
            3
        );
        let vertex = map(&object("mesh.vertex"), "dimensions");
        let dimension = |name: &str| value(&vertex, name).u64_value("dimension").unwrap();
        assert_eq!(dimension("position"), 3);
        assert_eq!(dimension("normal"), 3);
        assert_eq!(dimension("uv"), 2);
        assert_eq!(dimension("uv1"), 2);
        assert_eq!(dimension("color"), 4);
        assert_eq!(dimension("tangent"), 4);
        let transform = map(&object("material.texture_transform"), "dimensions");
        assert_eq!(
            value(&transform, "offset").u64_value("dimension").unwrap(),
            2
        );
        assert_eq!(
            value(&transform, "scale").u64_value("dimension").unwrap(),
            2
        );
        let mesh_lengths = map(&entry("meshes"), "lengths");
        let vertices = value(&mesh_lengths, "vertices")
            .object_fields("vertices bounds")
            .unwrap();
        assert_eq!(value(&vertices, "min").u64_value("minimum").unwrap(), 3);
        assert_eq!(
            value(&vertices, "multiple_of")
                .u64_value("multiple")
                .unwrap(),
            3
        );
        let graph_lengths = map(&entry("graphs"), "lengths");
        let states = value(&graph_lengths, "states")
            .object_fields("states bounds")
            .unwrap();
        assert_eq!(value(&states, "min").u64_value("minimum").unwrap(), 1);
        let animation_lengths = map(&entry("animations"), "lengths");
        let targets = value(&animation_lengths, "targets")
            .object_fields("targets bounds")
            .unwrap();
        assert_eq!(value(&targets, "min").u64_value("minimum").unwrap(), 1);

        assert!(
            check_entry(
                "mesh.vertex",
                &Toml::object([("position", numbers(&[1.0, 2.0]))]),
                "v",
            )
            .is_err()
        );
        assert!(
            check_entry(
                "mesh.vertex",
                &Toml::object([("position", numbers(&[1.0, 2.0, 3.0]))]),
                "v",
            )
            .is_ok()
        );
        let vertex = Toml::object([("position", numbers(&[1.0, 2.0, 3.0]))]);
        assert!(
            check_entry(
                "meshes",
                &Toml::object([(
                    "vertices",
                    Toml::array(vec![vertex.clone(), vertex.clone()])
                )]),
                "m",
            )
            .is_err()
        );
        assert!(
            check_entry(
                "meshes",
                &Toml::object([(
                    "vertices",
                    Toml::array(vec![vertex.clone(), vertex.clone(), vertex])
                )]),
                "m",
            )
            .is_ok()
        );
        assert!(
            check_entry(
                "animations",
                &Toml::object([("targets", Toml::array(Vec::new()))]),
                "a",
            )
            .is_err()
        );
        assert!(
            check_entry(
                "animations",
                &Toml::object([("targets", Toml::array(vec![Toml::string("node")]))]),
                "a",
            )
            .is_ok()
        );
    }

    #[test]
    fn enum_domains_and_references_drive_asset_parsing() {
        for (entry, field, value) in [
            ("materials", "alpha_mode", "opaque"),
            ("materials", "base_color_coordinate", "first"),
            ("images", "min_filter", "linear"),
            ("images", "mip_filter", "nearest"),
            ("images", "wrap_u", "clamp"),
            ("meshes", "shape", "cube"),
            ("graph.condition", "comparison", "equal"),
        ] {
            let valid = Toml::object([(field, Toml::string(value))]);
            assert!(check_entry(entry, &valid, entry).is_ok(), "{entry}.{field}");
            let invalid = Toml::object([(field, Toml::string("outside"))]);
            let error = check_entry(entry, &invalid, entry)
                .expect_err("an enum field rejects a value outside its domain");
            assert!(error.contains(field), "{error}");
        }
        assert_eq!(
            parse_reference(
                "animations",
                "targets",
                Toml::string("target"),
                "the target",
            )
            .unwrap(),
            "target"
        );
        assert!(
            parse_reference(
                "animations",
                "targets",
                Toml::string("bad id"),
                "the target",
            )
            .is_err()
        );
        assert_eq!(
            reference_fields("materials").len(),
            crate::TEXTURE_SLOT_NAMES.len()
        );
    }

    #[test]
    fn material_schema_lists_texture_slots_in_backend_order() {
        let entries = by_name(asset_schema());
        let material = entries
            .iter()
            .find(|(name, _)| name == "materials")
            .expect("materials")
            .1
            .clone();
        let fields = material
            .iter()
            .find(|(name, _)| name == "fields")
            .unwrap()
            .1
            .clone()
            .array_items("fields")
            .unwrap()
            .into_iter()
            .map(|item| item.string_value("field").unwrap())
            .collect::<Vec<_>>();
        let images = fields
            .iter()
            .filter_map(|field| field.strip_suffix("_image"))
            .collect::<Vec<_>>();
        assert_eq!(
            images,
            crate::TEXTURE_SLOT_NAMES.to_vec(),
            "the schema lists the material textures in backend slot order",
        );
    }

    #[test]
    fn required_fields_and_one_of_drive_asset_parsing() {
        let missing = Toml::object([
            ("id", Toml::string("m")),
            ("base_color", numbers(&[1.0, 1.0, 1.0])),
        ]);
        let error = check_entry_complete("materials", &missing, "m").unwrap_err();
        assert!(error.contains("alpha"), "{error}");
        let sound = Toml::object([("id", Toml::string("s"))]);
        let error = check_entry_complete("sounds", &sound, "s").unwrap_err();
        assert!(error.contains("path"), "{error}");
        let sound = Toml::object([("id", Toml::string("s")), ("path", Toml::string("a.wav"))]);
        check_entry_complete("sounds", &sound, "s").expect("a sound holds its required fields");
        let image = |fields: Vec<(&str, Toml)>| Toml::object(fields);
        let valid_path = image(vec![("path", Toml::string("a.png"))]);
        assert_eq!(choose_one_of("images", &valid_path, "i").unwrap(), 0);
        let embedded = image(vec![
            ("model", Toml::string("m")),
            ("image", Toml::whole(0)),
        ]);
        assert_eq!(choose_one_of("images", &embedded, "i").unwrap(), 1);
        let stray = image(vec![
            ("path", Toml::string("a.png")),
            ("model", Toml::string("m")),
        ]);
        assert!(choose_one_of("images", &stray, "i").is_err());
        let both = image(vec![
            ("path", Toml::string("a.png")),
            ("model", Toml::string("m")),
            ("image", Toml::whole(0)),
        ]);
        assert!(choose_one_of("images", &both, "i").is_err());
        let empty = image(vec![]);
        assert!(choose_one_of("images", &empty, "i").is_err());
        let panorama = image(vec![
            ("path", Toml::string("sky.png")),
            ("capture", Toml::boolean(false)),
        ]);
        assert_eq!(choose_one_of("environments", &panorama, "e").unwrap(), 0);
        let capture = image(vec![("capture", Toml::boolean(true))]);
        assert_eq!(choose_one_of("environments", &capture, "e").unwrap(), 2);
        let neither = image(vec![("capture", Toml::boolean(false))]);
        assert!(choose_one_of("environments", &neither, "e").is_err());
        let number = image(vec![
            ("name", Toml::string("speed")),
            ("number", Toml::from(1.0)),
        ]);
        assert_eq!(choose_one_of("graph.parameter", &number, "p").unwrap(), 0);
        let ambiguous = image(vec![
            ("name", Toml::string("speed")),
            ("number", Toml::from(1.0)),
            ("boolean", Toml::boolean(true)),
        ]);
        assert!(choose_one_of("graph.parameter", &ambiguous, "p").is_err());
        let missing = image(vec![("name", Toml::string("speed"))]);
        assert!(choose_one_of("graph.parameter", &missing, "p").is_err());
    }
}

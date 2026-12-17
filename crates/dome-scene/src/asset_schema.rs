use crate::component::ReferenceKind;
use crate::field_schema::{
    FieldMetadata, FieldRange, FieldType, LengthRange, VectorSize, field_maps,
};
use crate::object::ObjectSpec;
use crate::schema::EnumDomain;
use dome_material::default as shared;
use dome_material::{FACTORS, FactorDefault, FactorSpec, TextureSlot};
use dome_toml::Toml;
use std::sync::LazyLock;

const MODEL_REF: &[ReferenceKind] = &[ReferenceKind::Model];
const IMAGE_REF: &[ReferenceKind] = &[ReferenceKind::Image];
const ANIMATION_REF: &[ReferenceKind] = &[ReferenceKind::Animation];
const ANIMATION_TARGET_REFS: &[ReferenceKind] = &[ReferenceKind::Node, ReferenceKind::Material];

static ENUM_DOMAINS: [EnumDomain; 8] = [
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
        values: dome_material::AlphaMode::NAMES,
    },
    EnumDomain {
        name: "texture_coordinate",
        values: dome_material::TextureCoordinate::NAMES,
    },
    EnumDomain {
        name: "mesh_shape",
        values: crate::shape::Shape::NAMES,
    },
    EnumDomain {
        name: "comparison",
        values: dome_animation::Comparison::NAMES,
    },
    EnumDomain {
        name: "view_layout",
        values: crate::view::ViewLayout::NAMES,
    },
];

const fn field(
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

const fn text(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Text, None, None, &[])
}

const fn enum_text(name: &'static str, domain: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Text, None, Some(domain), &[])
}

const fn reference_text(
    name: &'static str,
    references: &'static [ReferenceKind],
) -> FieldMetadata<'static> {
    field(name, FieldType::Text, None, None, references)
}

const fn number(name: &'static str, range: FieldRange) -> FieldMetadata<'static> {
    field(name, FieldType::Number, Some(range), None, &[])
}

const fn whole(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Whole, None, None, &[])
}

const fn boolean(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Bool, None, None, &[])
}

const fn vector(name: &'static str, range: FieldRange, size: VectorSize) -> FieldMetadata<'static> {
    field(name, FieldType::Vector(size), Some(range), None, &[])
}

const fn texts(
    name: &'static str,
    length: LengthRange,
    references: &'static [ReferenceKind],
) -> FieldMetadata<'static> {
    field(name, FieldType::Texts(length), None, None, references)
}

const fn object(name: &'static str) -> FieldMetadata<'static> {
    field(name, FieldType::Object, None, None, &[])
}

const fn objects(name: &'static str, length: LengthRange) -> FieldMetadata<'static> {
    field(name, FieldType::Objects(length), None, None, &[])
}

fn empty_defaults() -> Toml {
    Toml::object(std::iter::empty::<(&str, Toml)>())
}

fn numbers(values: &[f32]) -> Toml {
    Toml::array(values.iter().map(|value| Toml::from(*value)).collect())
}

fn strings<'a>(values: impl IntoIterator<Item = &'a str>) -> Toml {
    Toml::array(values.into_iter().map(Toml::string).collect())
}

fn transform() -> Toml {
    Toml::object([
        ("offset", numbers(&shared::TRANSFORM_OFFSET.to_array())),
        ("rotation", Toml::from(shared::TRANSFORM_ROTATION)),
        ("scale", numbers(&shared::TRANSFORM_SCALE.to_array())),
    ])
}

fn factor_range(range: dome_material::FactorRange) -> FieldRange {
    use dome_material::FactorRange as Source;
    match range {
        Source::Finite => FieldRange::finite(),
        Source::Unit => FieldRange::unit(),
        Source::NonNegative => FieldRange::non_negative(),
        Source::Positive => FieldRange::positive(),
        Source::PositiveInfinite => FieldRange::positive().infinite_allowed(),
        Source::AtLeastOne => FieldRange::at_least(1.0),
    }
}

fn factor_metadata(spec: &FactorSpec) -> FieldMetadata<'static> {
    let name = spec.field.name();
    match spec.kind {
        dome_material::FactorKind::Number => number(
            name,
            factor_range(spec.range.expect("a number factor bounds its range")),
        ),
        dome_material::FactorKind::Vector3 => vector(
            name,
            factor_range(spec.range.expect("a vector factor bounds its range")),
            VectorSize::Three,
        ),
        dome_material::FactorKind::Bool => boolean(name),
        dome_material::FactorKind::Mode => enum_text(name, "alpha_mode"),
    }
}

fn static_name(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

static MATERIAL_FIELDS: LazyLock<Vec<FieldMetadata<'static>>> = LazyLock::new(|| {
    let mut fields = vec![text("id")];
    fields.extend(FACTORS.iter().map(factor_metadata));
    for slot in TextureSlot::NAMES {
        let image = static_name(format!("{slot}_image"));
        let coordinate = static_name(format!("{slot}_coordinate"));
        let held = static_name(format!("{slot}_transform"));
        fields.push(reference_text(image, IMAGE_REF));
        fields.push(enum_text(coordinate, "texture_coordinate"));
        fields.push(object(held));
    }
    fields
});

fn factor_default(default: FactorDefault) -> Toml {
    match default {
        FactorDefault::Number(value) if value.is_finite() => Toml::from(value),
        FactorDefault::Number(_) => Toml::infinite(),
        FactorDefault::Vector3(value) => numbers(&value.to_array()),
        FactorDefault::Bool(value) => Toml::boolean(value),
        FactorDefault::Mode(mode) => Toml::string(mode.name()),
    }
}

fn material_defaults() -> Toml {
    let mut entries = Vec::new();
    for spec in FACTORS {
        entries.push((
            String::from(spec.field.name()),
            factor_default(spec.default),
        ));
    }
    for slot in TextureSlot::NAMES {
        entries.push((
            format!("{slot}_coordinate"),
            Toml::string(shared::TEXTURE_COORDINATE),
        ));
        entries.push((format!("{slot}_transform"), transform()));
    }
    Toml::object(entries)
}

fn sound_defaults() -> Toml {
    Toml::object([("stream", Toml::boolean(false))])
}

fn environment_defaults() -> Toml {
    Toml::object([("capture", Toml::boolean(false))])
}

fn graph_defaults() -> Toml {
    Toml::object([
        ("parameters", Toml::array(Vec::new())),
        ("transitions", Toml::array(Vec::new())),
    ])
}

fn transition_defaults() -> Toml {
    Toml::object([("conditions", Toml::array(Vec::new()))])
}

fn vertex_defaults() -> Toml {
    Toml::object([
        ("uv1", numbers(&[0.0, 0.0])),
        ("color", numbers(&[1.0, 1.0, 1.0, 1.0])),
        ("tangent", numbers(&[0.0, 0.0, 0.0, 0.0])),
    ])
}

fn transform_defaults() -> Toml {
    transform()
}

fn atmosphere_defaults() -> Toml {
    let held = dome_render::environment::Atmosphere::default();
    Toml::object([
        ("sun_elevation", Toml::from(held.sun_elevation)),
        ("sun_azimuth", Toml::from(held.sun_azimuth)),
        ("sun_intensity", Toml::from(held.sun_intensity)),
        ("rayleigh", Toml::from(held.rayleigh)),
        ("mie", Toml::from(held.mie)),
        ("mie_anisotropy", Toml::from(held.mie_anisotropy)),
        ("ozone", Toml::from(held.ozone)),
        ("ground_albedo", numbers(&held.ground_albedo.to_array())),
        ("altitude", Toml::from(held.altitude)),
    ])
}

static MODEL_FIELDS: [FieldMetadata<'static>; 2] = [text("id"), text("path")];
static MODELS: ObjectSpec = ObjectSpec {
    fields: &MODEL_FIELDS,
    required: &["id", "path"],
    defaults: empty_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: Some(false),
};

static IMAGE_FIELDS: [FieldMetadata<'static>; 9] = [
    text("id"),
    text("path"),
    reference_text("model", MODEL_REF),
    whole("image"),
    enum_text("min_filter", "filter_mode"),
    enum_text("mag_filter", "filter_mode"),
    enum_text("mip_filter", "mip_filter"),
    enum_text("wrap_u", "address_mode"),
    enum_text("wrap_v", "address_mode"),
];
static IMAGES: ObjectSpec = ObjectSpec {
    fields: &IMAGE_FIELDS,
    required: &[
        "id",
        "min_filter",
        "mag_filter",
        "mip_filter",
        "wrap_u",
        "wrap_v",
    ],
    defaults: empty_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[&["path"], &["model", "image"]],
    objects: &[],
    scene_section: Some(true),
};

static SOUND_FIELDS: [FieldMetadata<'static>; 3] = [text("id"), text("path"), boolean("stream")];
static SOUNDS: ObjectSpec = ObjectSpec {
    fields: &SOUND_FIELDS,
    required: &["id", "path"],
    defaults: sound_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: Some(false),
};

static ENVIRONMENT_FIELDS: [FieldMetadata<'static>; 4] = [
    text("id"),
    text("path"),
    object("atmosphere"),
    boolean("capture"),
];
static ENVIRONMENTS: ObjectSpec = ObjectSpec {
    fields: &ENVIRONMENT_FIELDS,
    required: &["id"],
    defaults: environment_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[&["path"], &["atmosphere"], &["capture"]],
    objects: &["environment.atmosphere"],
    scene_section: Some(false),
};

static MESH_FIELDS: [FieldMetadata<'static>; 6] = [
    text("id"),
    enum_text("shape", "mesh_shape"),
    objects("vertices", LengthRange::at_least(3).multiple_of(3)),
    reference_text("model", MODEL_REF),
    whole("mesh"),
    whole("primitive"),
];
static MESHES: ObjectSpec = ObjectSpec {
    fields: &MESH_FIELDS,
    required: &["id"],
    defaults: empty_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[&["shape"], &["vertices"], &["model", "mesh", "primitive"]],
    objects: &["mesh.vertex"],
    scene_section: Some(true),
};

static MATERIAL: LazyLock<ObjectSpec> = LazyLock::new(|| ObjectSpec {
    fields: Box::leak(MATERIAL_FIELDS.clone().into_boxed_slice()),
    required: &["id"],
    defaults: material_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &["material.texture_transform"],
    scene_section: Some(true),
});

static ANIMATION_FIELDS: [FieldMetadata<'static>; 4] = [
    text("id"),
    reference_text("model", MODEL_REF),
    whole("animation"),
    texts("targets", LengthRange::at_least(1), ANIMATION_TARGET_REFS),
];
static ANIMATIONS: ObjectSpec = ObjectSpec {
    fields: &ANIMATION_FIELDS,
    required: &["id", "model", "animation", "targets"],
    defaults: empty_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: Some(false),
};

static GRAPH_FIELDS: [FieldMetadata<'static>; 5] = [
    text("id"),
    text("entry"),
    objects("parameters", LengthRange::any()),
    objects("states", LengthRange::at_least(1)),
    objects("transitions", LengthRange::any()),
];
static GRAPHS: ObjectSpec = ObjectSpec {
    fields: &GRAPH_FIELDS,
    required: &["id", "entry", "states"],
    defaults: graph_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[
        "graph.parameter",
        "graph.state",
        "graph.transition",
        "graph.condition",
    ],
    scene_section: Some(false),
};

static VERTEX_FIELDS: [FieldMetadata<'static>; 6] = [
    vector("position", FieldRange::finite(), VectorSize::Three),
    vector("normal", FieldRange::finite(), VectorSize::Three),
    vector("uv", FieldRange::finite(), VectorSize::Two),
    vector("uv1", FieldRange::finite(), VectorSize::Two),
    vector("color", FieldRange::finite(), VectorSize::Four),
    vector("tangent", FieldRange::finite(), VectorSize::Four),
];
static MESH_VERTEX: ObjectSpec = ObjectSpec {
    fields: &VERTEX_FIELDS,
    required: &["position", "normal", "uv"],
    defaults: vertex_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static TEXTURE_TRANSFORM_FIELDS: [FieldMetadata<'static>; 3] = [
    vector("offset", FieldRange::finite(), VectorSize::Two),
    number("rotation", FieldRange::finite()),
    vector("scale", FieldRange::finite(), VectorSize::Two),
];
static TEXTURE_TRANSFORM: ObjectSpec = ObjectSpec {
    fields: &TEXTURE_TRANSFORM_FIELDS,
    required: &[],
    defaults: transform_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static ATMOSPHERE_FIELDS: [FieldMetadata<'static>; 9] = [
    number("sun_elevation", FieldRange::between(-90.0, 90.0)),
    number("sun_azimuth", FieldRange::finite()),
    number("sun_intensity", FieldRange::positive()),
    number("rayleigh", FieldRange::non_negative()),
    number("mie", FieldRange::non_negative()),
    number("mie_anisotropy", FieldRange::exclusive_between(-1.0, 1.0)),
    number("ozone", FieldRange::non_negative()),
    vector("ground_albedo", FieldRange::unit(), VectorSize::Three),
    number(
        "altitude",
        FieldRange::at_least(0.0)
            .with_max_exclusive(dome_render::abi::ATMOSPHERE_THICKNESS * 1000.0),
    ),
];
static ENVIRONMENT_ATMOSPHERE: ObjectSpec = ObjectSpec {
    fields: &ATMOSPHERE_FIELDS,
    required: &[],
    defaults: atmosphere_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static PARAMETER_FIELDS: [FieldMetadata<'static>; 3] = [
    text("name"),
    number("number", FieldRange::finite()),
    boolean("boolean"),
];
static GRAPH_PARAMETER: ObjectSpec = ObjectSpec {
    fields: &PARAMETER_FIELDS,
    required: &["name"],
    defaults: empty_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[&["number"], &["boolean"]],
    objects: &[],
    scene_section: None,
};

static STATE_FIELDS: [FieldMetadata<'static>; 4] = [
    text("id"),
    reference_text("clip", ANIMATION_REF),
    number("speed", FieldRange::finite()),
    boolean("looped"),
];
static GRAPH_STATE: ObjectSpec = ObjectSpec {
    fields: &STATE_FIELDS,
    required: &["id", "clip", "speed", "looped"],
    defaults: empty_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static TRANSITION_FIELDS: [FieldMetadata<'static>; 5] = [
    text("from"),
    text("to"),
    number("fade", FieldRange::non_negative()),
    number("exit", FieldRange::unit()),
    objects("conditions", LengthRange::any()),
];
static GRAPH_TRANSITION: ObjectSpec = ObjectSpec {
    fields: &TRANSITION_FIELDS,
    required: &["from", "to", "fade", "exit"],
    defaults: transition_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[],
    objects: &[],
    scene_section: None,
};

static CONDITION_FIELDS: [FieldMetadata<'static>; 4] = [
    text("parameter"),
    enum_text("comparison", "comparison"),
    number("number", FieldRange::finite()),
    boolean("boolean"),
];
static GRAPH_CONDITION: ObjectSpec = ObjectSpec {
    fields: &CONDITION_FIELDS,
    required: &["parameter", "comparison"],
    defaults: empty_defaults,
    domains: &ENUM_DOMAINS,
    format: None,
    one_of: &[&["number"], &["boolean"]],
    objects: &[],
    scene_section: None,
};

struct Schema {
    entries: Vec<(&'static str, &'static ObjectSpec)>,
    objects: Vec<(&'static str, &'static ObjectSpec)>,
}

impl Schema {
    fn all(&self) -> impl Iterator<Item = (&'static str, &'static ObjectSpec)> {
        self.entries
            .iter()
            .copied()
            .chain(self.objects.iter().copied())
    }

    fn spec(&self, name: &str) -> &'static ObjectSpec {
        self.all()
            .find(|(held, _)| *held == name)
            .map(|(_, spec)| spec)
            .unwrap_or_else(|| panic!("the schema holds no entry {name}"))
    }
}

static SCHEMA: LazyLock<Schema> = LazyLock::new(|| {
    let entries = vec![
        ("models", &MODELS),
        ("images", &IMAGES),
        ("sounds", &SOUNDS),
        ("environments", &ENVIRONMENTS),
        ("meshes", &MESHES),
        ("materials", &*MATERIAL),
        ("animations", &ANIMATIONS),
        ("graphs", &GRAPHS),
    ];
    let objects = vec![
        ("mesh.vertex", &MESH_VERTEX),
        ("material.texture_transform", &TEXTURE_TRANSFORM),
        ("environment.atmosphere", &ENVIRONMENT_ATMOSPHERE),
        ("graph.parameter", &GRAPH_PARAMETER),
        ("graph.state", &GRAPH_STATE),
        ("graph.transition", &GRAPH_TRANSITION),
        ("graph.condition", &GRAPH_CONDITION),
    ];
    let schema = Schema { entries, objects };
    validate_schema(&schema);
    schema
});

fn validate_schema(schema: &Schema) {
    let mut names = Vec::new();
    for (name, spec) in schema.all() {
        assert!(
            !names.contains(&name),
            "the schema declares the entry {name} twice"
        );
        names.push(name);
        let mut fields = Vec::new();
        for field in spec.fields {
            assert!(
                !field.name.is_empty(),
                "the schema entry {name} holds an unnamed field"
            );
            assert!(
                !fields.contains(&field.name),
                "the schema entry {name} lists the field {} twice",
                field.name
            );
            fields.push(field.name);
        }
        for required in spec.required {
            spec.field(required);
        }
        let defaults = (spec.defaults)()
            .object_fields(&format!("the defaults of {name}"))
            .unwrap_or_else(|error| panic!("{error}"));
        for (field_name, value) in &defaults {
            let field = spec.field(field_name);
            crate::check_field_value(
                field,
                value,
                spec.domains,
                &format!("the default {field_name} of the schema entry {name}"),
            )
            .unwrap_or_else(|error| panic!("{error}"));
        }
        for group in spec.one_of {
            assert!(
                !group.is_empty(),
                "the schema entry {name} holds an empty alternative"
            );
            for field_name in *group {
                spec.field(field_name);
            }
        }
        for object in spec.objects {
            assert!(
                schema.all().any(|(held, _)| held == *object),
                "the schema entry {name} names the object {object}, which it does not declare"
            );
        }
    }
}

pub fn entry_fields(name: &str) -> Vec<FieldMetadata<'static>> {
    spec(name).fields.to_vec()
}

pub(crate) fn spec(name: &str) -> &'static ObjectSpec {
    SCHEMA.spec(name)
}

pub(crate) fn access(name: &str) -> crate::object::ObjectAccess {
    let spec = spec(name);
    crate::object::ObjectAccess::new(spec.fields.to_vec(), spec.domains, spec.required)
}

#[cfg(test)]
pub(crate) fn declared_fields(name: &str) -> Vec<&'static str> {
    spec(name).fields.iter().map(|field| field.name).collect()
}

#[cfg(test)]
pub(crate) fn default_value(entry: &str, field_name: &str) -> Option<Toml> {
    let defaults = (spec(entry).defaults)()
        .object_fields(&format!("the defaults of {entry}"))
        .unwrap_or_else(|error| panic!("{error}"));
    defaults
        .into_iter()
        .find(|(name, _)| name == field_name)
        .map(|(_, value)| value)
}

#[cfg(test)]
pub(crate) fn check_required(entry: &str, value: &Toml, what: &str) -> Result<(), String> {
    let present = value.clone().object_fields(what)?;
    for field_name in spec(entry).required {
        if !present.iter().any(|(name, _)| name == field_name) {
            return Err(format!("{what} holds no {field_name}"));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn check_entry_complete(entry: &str, value: &Toml, what: &str) -> Result<(), String> {
    check_entry(entry, value, what)?;
    check_required(entry, value, what)
}

#[cfg(test)]
pub(crate) fn choose_one_of(entry_name: &str, value: &Toml, what: &str) -> Result<usize, String> {
    spec(entry_name).choose_one_of(value, what)
}

#[cfg(test)]
pub(crate) fn check_entry(name: &str, value: &Toml, what: &str) -> Result<(), String> {
    let spec = spec(name);
    crate::check_object_fields(spec.fields, value, spec.domains, what)
}

#[cfg(test)]
pub(crate) fn parse_reference(
    entry: &str,
    field_name: &str,
    value: Toml,
    what: &str,
) -> Result<String, String> {
    let held = spec(entry).field(field_name);
    assert!(
        !held.references.is_empty(),
        "the schema field {entry}.{field_name} declares no references"
    );
    crate::parse_reference_field(spec(entry).fields, field_name, value, what)
}

#[cfg(test)]
pub(crate) fn reference_fields(entry: &str) -> Vec<&'static str> {
    spec(entry)
        .fields
        .iter()
        .filter(|field| !field.references.is_empty())
        .map(|field| field.name)
        .collect()
}

fn render(name: &str, spec: &ObjectSpec) -> Toml {
    let names = spec.fields.iter().map(|field| field.name);
    let one_of = spec
        .one_of
        .iter()
        .map(|group| strings(group.iter().copied()))
        .collect();
    let mut fields = vec![("name", Toml::string(name))];
    if let Some(required) = spec.scene_section {
        fields.push(("required", Toml::boolean(required)));
    }
    fields.push(("fields", strings(names)));
    fields.push(("required_fields", strings(spec.required.iter().copied())));
    fields.push(("defaults", (spec.defaults)()));
    fields.push(("one_of", Toml::array(one_of)));
    fields.extend(field_maps(spec.fields.iter().copied()));
    if spec.scene_section.is_some() {
        fields.push(("objects", strings(spec.objects.iter().copied())));
    }
    Toml::object(fields)
}

pub fn asset_schema() -> Toml {
    Toml::array(
        SCHEMA
            .entries
            .iter()
            .map(|(name, spec)| render(name, spec))
            .collect(),
    )
}

pub fn enum_domains() -> &'static [EnumDomain] {
    &ENUM_DOMAINS
}

pub fn object_schema() -> Toml {
    Toml::array(
        SCHEMA
            .objects
            .iter()
            .map(|(name, spec)| render(name, spec))
            .collect(),
    )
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
        assert_eq!(required, ["id"]);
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
            dome_material::TextureCoordinate::NAMES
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
        for name in dome_material::TextureCoordinate::NAMES {
            assert!(
                dome_material::TextureCoordinate::of(name).is_some(),
                "{name}"
            );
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
    fn material_defaults_match_the_shared_table() {
        use dome_material::default as shared;
        let default = |name: &str| {
            super::default_value("materials", name)
                .unwrap_or_else(|| panic!("the materials schema defaults {name}"))
        };
        assert_eq!(
            default("base_color")
                .array_items("base color")
                .unwrap()
                .into_iter()
                .map(|item| item.f32_value("base color").unwrap())
                .collect::<Vec<_>>(),
            shared::BASE_COLOR.to_array()
        );
        assert_eq!(
            default("roughness").f32_value("roughness").unwrap(),
            shared::ROUGHNESS
        );
        assert_eq!(
            default("metallic").f32_value("metallic").unwrap(),
            shared::METALLIC
        );
        assert_eq!(
            default("alpha_mode").string_value("alpha_mode").unwrap(),
            shared::ALPHA_MODE
        );
        assert_eq!(default("ior").f32_value("ior").unwrap(), shared::IOR);
        assert!(default("attenuation_distance").is_infinite());
        assert_eq!(
            default("base_color_coordinate")
                .string_value("coordinate")
                .unwrap(),
            shared::TEXTURE_COORDINATE
        );
        let transform = default("base_color_transform")
            .object_fields("transform")
            .unwrap();
        let offset = transform
            .iter()
            .find(|(name, _)| name == "offset")
            .unwrap()
            .1
            .clone()
            .array_items("offset")
            .unwrap()
            .into_iter()
            .map(|item| item.f32_value("offset").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(offset, shared::TRANSFORM_OFFSET.to_array());
    }

    #[test]
    fn required_fields_and_one_of_drive_asset_parsing() {
        let missing = Toml::object([("base_color", numbers(&[1.0, 1.0, 1.0]))]);
        let error = check_entry_complete("materials", &missing, "m").unwrap_err();
        assert!(error.contains("id"), "{error}");
        let minimal = Toml::object([("id", Toml::string("m"))]);
        check_entry_complete("materials", &minimal, "m").expect("a material names only its id");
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

use crate::component::ReferenceKind;
use crate::field_schema::{FieldMetadata, FieldType};
use crate::scene::Scene;
use crate::schema::EnumDomain;
use dome_toml::{Fields, Toml};

pub fn enum_values<'a>(domains: &'a [EnumDomain], domain: &str) -> &'a [&'static str] {
    domains
        .iter()
        .find(|held| held.name == domain)
        .map(|held| held.values)
        .unwrap_or_else(|| panic!("the schema declares no enum domain {domain}"))
}

pub fn check_domain_value(
    values: &[&str],
    domain: &str,
    value: &str,
    what: &str,
) -> Result<(), String> {
    if values.contains(&value) {
        Ok(())
    } else {
        Err(format!("{what} holds {value}, which is no {domain}"))
    }
}

pub fn check_reference_id(
    references: &[ReferenceKind],
    id: &str,
    what: &str,
) -> Result<(), String> {
    if crate::valid_id(id) {
        return Ok(());
    }
    let names = references
        .iter()
        .map(|kind| kind.name())
        .collect::<Vec<_>>()
        .join(" or ");
    Err(format!("{what} holds the {names} id {id}"))
}

fn check_text(
    field: &FieldMetadata<'_>,
    value: &str,
    domains: &[EnumDomain],
    what: &str,
) -> Result<(), String> {
    if !field.allow_empty && value.trim().is_empty() {
        return Err(format!("{what} holds no text"));
    }
    if let Some(domain) = field.domain {
        let values = enum_values(domains, domain);
        if !(field.allow_empty && value.is_empty()) {
            check_domain_value(values, domain, value, what)?;
        }
    }
    if !field.references.is_empty() {
        if value.is_empty() {
            if !field.allow_empty {
                let names = field
                    .references
                    .iter()
                    .map(|kind| kind.name())
                    .collect::<Vec<_>>()
                    .join(" or ");
                return Err(format!("{what} holds no {names} id"));
            }
        } else {
            check_reference_id(field.references, value, what)?;
        }
    }
    Ok(())
}

pub fn check_field_value(
    field: &FieldMetadata<'_>,
    value: &Toml,
    domains: &[EnumDomain],
    what: &str,
) -> Result<(), String> {
    field.kind.check_value(value, field.range, what)?;
    match field.kind {
        FieldType::Text => {
            let text = value.clone().string_value(what)?;
            check_text(field, &text, domains, what)?;
        }
        FieldType::Texts(_) => {
            for item in value.clone().array_items(what)? {
                let text = item.string_value(what)?;
                check_text(field, &text, domains, what)?;
            }
        }
        _ => {
            assert!(
                field.domain.is_none(),
                "the schema field {} bounds the enum domain on no text field",
                field.name,
            );
            assert!(
                field.references.is_empty(),
                "the schema field {} declares references on no text field",
                field.name,
            );
            assert!(
                !field.allow_empty,
                "the schema field {} allows empty text on no text field",
                field.name,
            );
        }
    }
    Ok(())
}

pub fn check_field_references(
    scene: &Scene,
    field: &FieldMetadata<'_>,
    value: &Toml,
    domains: &[EnumDomain],
    what: &str,
) -> Result<(), String> {
    check_field_value(field, value, domains, what)?;
    if field.references.is_empty() {
        return Ok(());
    }
    let ids = match field.kind {
        FieldType::Text => vec![value.clone().string_value(what)?],
        FieldType::Texts(_) => value
            .clone()
            .array_items(what)?
            .into_iter()
            .map(|item| item.string_value(what))
            .collect::<Result<Vec<_>, String>>()?,
        _ => panic!(
            "the schema field {} declares references on no text field",
            field.name
        ),
    };
    for id in ids {
        if id.is_empty() {
            continue;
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
                "{what} names the {names} {id}, which the scene does not hold"
            ));
        }
    }
    Ok(())
}

pub fn check_object_fields(
    fields: &[FieldMetadata<'_>],
    value: &Toml,
    domains: &[EnumDomain],
    what: &str,
) -> Result<(), String> {
    for (key, held) in value.clone().object_fields(what)? {
        let Some(field) = fields.iter().find(|field| field.name == key) else {
            continue;
        };
        let field_what = format!("the {key} of {what}");
        check_field_value(field, &held, domains, &field_what)?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    Bool(bool),
    Whole(u64),
    Number(f32),
    Text(String),
    Texts(Vec<String>),
    Vector(Vec<f32>),
    Object,
    Objects(usize),
    Value(crate::Value),
}

impl FieldValue {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Bool(_) => "boolean",
            Self::Whole(_) => "whole",
            Self::Number(_) => "number",
            Self::Text(_) => "text",
            Self::Texts(_) => "texts",
            Self::Vector(_) => "vector",
            Self::Object => "object",
            Self::Objects(_) => "objects",
            Self::Value(_) => "value",
        }
    }
}

fn check_number_value(
    range: Option<crate::field_schema::FieldRange>,
    value: f32,
    what: &str,
) -> Result<(), String> {
    match range {
        Some(range) if !range.contains(value) => {
            Err(format!("{what} holds {value} outside its range"))
        }
        None if !value.is_finite() => Err(format!("{what} holds {value} outside its range")),
        _ => Ok(()),
    }
}

pub fn check_field_typed(
    field: &FieldMetadata<'_>,
    value: &FieldValue,
    domains: &[EnumDomain],
    what: &str,
) -> Result<(), String> {
    match (field.kind, value) {
        (FieldType::Bool, FieldValue::Bool(_)) => Ok(()),
        (FieldType::Whole, FieldValue::Whole(number)) => {
            check_number_value(field.range, *number as f32, what)
        }
        (FieldType::Number, FieldValue::Number(number)) => {
            check_number_value(field.range, *number, what)
        }
        (FieldType::Text, FieldValue::Text(text)) => check_text(field, text, domains, what),
        (FieldType::Texts(length), FieldValue::Texts(items)) => {
            length.check(items.len(), what)?;
            for item in items {
                check_text(field, item, domains, what)?;
            }
            Ok(())
        }
        (FieldType::Vector(size), FieldValue::Vector(values)) => {
            if values.len() != size.count() {
                return Err(format!(
                    "{what} holds {} numbers where a vector of {} stands",
                    values.len(),
                    size.count(),
                ));
            }
            for value in values {
                check_number_value(field.range, *value, what)?;
            }
            Ok(())
        }
        (FieldType::Object, FieldValue::Object) => Ok(()),
        (FieldType::Objects(length), FieldValue::Objects(items)) => length.check(*items, what),
        (FieldType::Value, FieldValue::Value(_)) | (FieldType::Any, _) => Ok(()),
        (kind, value) => Err(format!(
            "{what} holds a {} where a {} stands",
            value.kind(),
            kind.name(),
        )),
    }
}

pub fn check_field_scene(
    scene: &Scene,
    field: &FieldMetadata<'_>,
    value: &FieldValue,
    domains: &[EnumDomain],
    what: &str,
) -> Result<(), String> {
    check_field_typed(field, value, domains, what)?;
    if field.references.is_empty() {
        return Ok(());
    }
    let ids: Vec<&str> = match value {
        FieldValue::Text(text) => vec![text.as_str()],
        FieldValue::Texts(items) => items.iter().map(String::as_str).collect(),
        _ => panic!(
            "the schema field {} declares references on no text field",
            field.name,
        ),
    };
    for id in ids {
        if id.is_empty() {
            continue;
        }
        if !field
            .references
            .iter()
            .any(|kind| scene.holds_reference(*kind, id))
        {
            let names = field
                .references
                .iter()
                .map(|kind| kind.name())
                .collect::<Vec<_>>()
                .join(" or ");
            return Err(format!(
                "{what} names the {names} {id}, which the scene does not hold"
            ));
        }
    }
    Ok(())
}

pub struct ObjectAccess {
    fields: Vec<FieldMetadata<'static>>,
    required: &'static [&'static str],
    domains: &'static [EnumDomain],
}

impl ObjectAccess {
    pub fn new(
        fields: Vec<FieldMetadata<'static>>,
        domains: &'static [EnumDomain],
        required: &'static [&'static str],
    ) -> Self {
        for field in fields.iter() {
            assert!(
                !field.name.is_empty(),
                "an object schema field holds a name",
            );
        }
        for name in required {
            assert!(
                fields.iter().any(|field| field.name == *name),
                "the object schema requires no field named {name}",
            );
        }
        Self {
            fields,
            required,
            domains,
        }
    }

    pub fn field(&self, name: &str) -> &FieldMetadata<'static> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .unwrap_or_else(|| panic!("the object schema holds no field {name}"))
    }

    pub fn required(&self) -> &'static [&'static str] {
        self.required
    }

    pub fn check(&self, field: &str, value: &FieldValue, what: &str) -> Result<(), String> {
        check_field_typed(self.field(field), value, self.domains, what)
    }

    pub fn check_scene(
        &self,
        scene: &Scene,
        field: &str,
        value: &FieldValue,
        what: &str,
    ) -> Result<(), String> {
        check_field_scene(scene, self.field(field), value, self.domains, what)
    }
}

pub trait StructuredEntry {
    const SCHEMA: &'static str;

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>);
}

pub fn structured_fields<T: StructuredEntry>(entry: &T) -> Vec<(&'static str, FieldValue)> {
    let mut fields = Vec::new();
    entry.visit_fields(&mut fields);
    let metadata = crate::asset_schema::entry_fields(T::SCHEMA);
    assert_eq!(
        fields.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        metadata.iter().map(|field| field.name).collect::<Vec<_>>(),
        "the {} visitor lists its schema fields once in order",
        T::SCHEMA,
    );
    fields
}

pub fn check_structured(
    scene: &Scene,
    access: &ObjectAccess,
    entry: &impl StructuredEntry,
    what: &str,
) -> Result<(), String> {
    let mut fields = Vec::new();
    entry.visit_fields(&mut fields);
    for name in access.required() {
        assert!(
            access.fields.iter().any(|field| field.name == *name),
            "the object schema requires an undeclared field {name}",
        );
        if !fields.iter().any(|(held, _)| held == name) {
            return Err(format!("{what} holds no {name}"));
        }
    }
    for (name, value) in fields {
        let field_what = format!("the {name} of {what}");
        access.check_scene(scene, name, &value, &field_what)?;
    }
    Ok(())
}

pub struct ObjectSpec {
    pub fields: &'static [FieldMetadata<'static>],
    pub required: &'static [&'static str],
    pub defaults: fn() -> Toml,
    pub domains: &'static [EnumDomain],
    pub format: Option<&'static str>,
    pub one_of: &'static [&'static [&'static str]],
    pub objects: &'static [&'static str],
    pub scene_section: Option<bool>,
}

fn same_value(first: &Toml, second: &Toml) -> bool {
    if first.is_number() && second.is_number() {
        first.clone().f32_value("a value").ok() == second.clone().f32_value("a value").ok()
    } else {
        first == second
    }
}

impl ObjectSpec {
    pub fn field(&self, name: &str) -> &'static FieldMetadata<'static> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .unwrap_or_else(|| panic!("the object schema holds no field {name}"))
    }

    pub fn choose_one_of(&self, value: &Toml, what: &str) -> Result<usize, String> {
        assert!(
            !self.one_of.is_empty(),
            "the object schema declares no one_of",
        );
        let defaults = (self.defaults)().object_fields(what)?;
        let fields = value.clone().object_fields(what)?;
        let active = |name: &str| -> bool {
            let Some((_, held)) = fields.iter().find(|(key, _)| key == name) else {
                return false;
            };
            match defaults.iter().find(|(key, _)| key == name) {
                Some((_, default)) => !same_value(held, default),
                None => true,
            }
        };
        let mut selected = None;
        for (at, group) in self.one_of.iter().enumerate() {
            if group.iter().all(|name| active(name)) {
                if selected.is_some() {
                    return Err(format!("{what} holds more than one of its alternatives"));
                }
                selected = Some(at);
            }
        }
        let Some(selected) = selected else {
            let alternatives = self
                .one_of
                .iter()
                .map(|group| group.join("+"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("{what} holds no single one of {alternatives}"));
        };
        for (at, group) in self.one_of.iter().enumerate() {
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
}

#[derive(Clone, Copy)]
enum SchemaRef {
    Object(&'static ObjectSpec),
    Component(&'static crate::component::ComponentSpec),
}

impl SchemaRef {
    fn metadata(self, name: &str) -> FieldMetadata<'static> {
        match self {
            Self::Object(spec) => *spec.field(name),
            Self::Component(spec) => spec
                .field(name)
                .unwrap_or_else(|| panic!("the {} component spec holds no field {name}", spec.name))
                .metadata(),
        }
    }

    fn domains(self) -> &'static [EnumDomain] {
        match self {
            Self::Object(spec) => spec.domains,
            Self::Component(spec) => spec.domains,
        }
    }

    fn names(self) -> Vec<&'static str> {
        match self {
            Self::Object(spec) => spec.fields.iter().map(|field| field.name).collect(),
            Self::Component(spec) => spec.fields.iter().map(|field| field.name).collect(),
        }
    }

    fn required(self, name: &str) -> bool {
        match self {
            Self::Object(spec) => spec.required.contains(&name),
            Self::Component(spec) => spec
                .field(name)
                .is_some_and(|field| field.default.is_none()),
        }
    }

    fn defaults(self, what: &str) -> Result<Vec<(String, Toml)>, String> {
        match self {
            Self::Object(spec) => (spec.defaults)().object_fields(what),
            Self::Component(spec) => Ok(spec
                .fields
                .iter()
                .filter_map(|field| {
                    field
                        .default
                        .map(|default| (String::from(field.name), default.toml()))
                })
                .collect()),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Object(spec) => spec.format.unwrap_or("object"),
            Self::Component(spec) => spec.name,
        }
    }
}

pub struct ObjectFields {
    schema: SchemaRef,
    what: String,
    fields: Fields,
    defaults: Vec<(String, Toml)>,
    taken: Vec<&'static str>,
}

impl ObjectFields {
    pub fn of(
        spec: &'static ObjectSpec,
        value: Toml,
        what: impl Into<String>,
    ) -> Result<Self, String> {
        for required in spec.required {
            spec.field(required);
        }
        Self::open(SchemaRef::Object(spec), value, what)
    }

    pub fn of_component(
        spec: &'static crate::component::ComponentSpec,
        value: Toml,
        what: impl Into<String>,
    ) -> Result<Self, String> {
        Self::open(SchemaRef::Component(spec), value, what)
    }

    fn open(schema: SchemaRef, value: Toml, what: impl Into<String>) -> Result<Self, String> {
        let what = what.into();
        let defaults = schema.defaults(what.as_str())?;
        for (name, default) in &defaults {
            let field = schema.metadata(name);
            crate::check_field_value(
                &field,
                default,
                schema.domains(),
                &format!("the default {name} of {what}"),
            )?;
        }
        let fields = Fields::of(value, what.as_str())?;
        Ok(Self {
            schema,
            what,
            fields,
            defaults,
            taken: Vec::new(),
        })
    }

    fn validate(&mut self, name: &str, value: &Toml) -> Result<Toml, String> {
        let field = self.schema.metadata(name);
        assert!(
            !self.taken.contains(&field.name),
            "the {} parser reads the field {name} twice",
            self.what,
        );
        let field_what = format!("the {name} of {}", self.what);
        check_field_value(&field, value, self.schema.domains(), &field_what)?;
        if let SchemaRef::Component(spec) = self.schema
            && let Some(binding) = spec.object_binding(name)
        {
            assert!(
                matches!(field.kind, FieldType::Objects(_)),
                "the {} component binds an object schema to the {} field, which is no objects field",
                spec.name,
                name,
            );
            let items = value.clone().array_items(&field_what)?;
            let mut canonical = Vec::with_capacity(items.len());
            for (at, item) in items.into_iter().enumerate() {
                let item_what = format!("{name} {at} of {}", self.what);
                let fields = ObjectFields::of(binding.spec, item, &item_what)?;
                canonical.push(fields.canonical()?);
            }
            self.taken.push(field.name);
            return Ok(Toml::array(canonical));
        }
        self.taken.push(field.name);
        Ok(value.clone())
    }

    fn field_what(&self, name: &str) -> String {
        format!("the {name} of {}", self.what)
    }

    pub fn holds(&self, name: &str) -> bool {
        self.schema.metadata(name);
        self.fields.contains(name)
    }

    pub fn take(&mut self, name: &str) -> Result<Toml, String> {
        if let Some(value) = self.fields.take(name) {
            return self.validate(name, &value);
        }
        if let Some((_, value)) = self.defaults.iter().find(|(held, _)| held == name) {
            let value = value.clone();
            return self.validate(name, &value);
        }
        self.schema.metadata(name);
        Err(format!("{} holds no `{name}`", self.what))
    }

    pub fn take_optional(&mut self, name: &str) -> Result<Option<Toml>, String> {
        if let Some(value) = self.fields.take(name) {
            return self.validate(name, &value).map(Some);
        }
        if let Some((_, value)) = self.defaults.iter().find(|(held, _)| held == name) {
            let value = value.clone();
            return self.validate(name, &value).map(Some);
        }
        if self.schema.required(name) {
            return Err(format!("{} holds no `{name}`", self.what));
        }
        let field = self.schema.metadata(name);
        assert!(
            !self.taken.contains(&field.name),
            "the {} parser reads the field {name} twice",
            self.what,
        );
        self.taken.push(field.name);
        Ok(None)
    }

    pub fn take_text(&mut self, name: &str) -> Result<String, String> {
        let value = self.take(name)?;
        let what = self.field_what(name);
        value.string_value(&what)
    }

    pub fn take_optional_text(&mut self, name: &str) -> Result<Option<String>, String> {
        let value = self.take_optional(name)?;
        let what = self.field_what(name);
        value.map(|value| value.string_value(&what)).transpose()
    }

    pub fn take_bool(&mut self, name: &str) -> Result<bool, String> {
        let value = self.take(name)?;
        let what = self.field_what(name);
        value.boolean_value(&what)
    }

    pub fn take_optional_bool(&mut self, name: &str) -> Result<Option<bool>, String> {
        let value = self.take_optional(name)?;
        let what = self.field_what(name);
        value.map(|value| value.boolean_value(&what)).transpose()
    }

    pub fn take_number(&mut self, name: &str) -> Result<f32, String> {
        let value = self.take(name)?;
        let what = self.field_what(name);
        value.f32_unbounded(&what)
    }

    pub fn take_optional_number(&mut self, name: &str) -> Result<Option<f32>, String> {
        let value = self.take_optional(name)?;
        let what = self.field_what(name);
        value.map(|value| value.f32_unbounded(&what)).transpose()
    }

    pub fn take_whole(&mut self, name: &str) -> Result<u64, String> {
        let value = self.take(name)?;
        let what = self.field_what(name);
        value.u64_value(&what)
    }

    pub fn take_optional_whole(&mut self, name: &str) -> Result<Option<u64>, String> {
        let value = self.take_optional(name)?;
        let what = self.field_what(name);
        value.map(|value| value.u64_value(&what)).transpose()
    }

    pub fn take_vector<const N: usize>(&mut self, name: &str) -> Result<[f32; N], String> {
        assert_eq!(
            self.schema.metadata(name).kind.dimension(),
            Some(N),
            "the {} field {name} holds no {N} numbers",
            self.schema.name(),
        );
        let value = self.take(name)?;
        let what = self.field_what(name);
        dome_toml::floats::<N>(value, &what)
    }

    pub fn take_optional_vector<const N: usize>(
        &mut self,
        name: &str,
    ) -> Result<Option<[f32; N]>, String> {
        let Some(value) = self.take_optional(name)? else {
            return Ok(None);
        };
        assert_eq!(
            self.schema.metadata(name).kind.dimension(),
            Some(N),
            "the {} field {name} holds no {N} numbers",
            self.schema.name(),
        );
        let what = self.field_what(name);
        dome_toml::floats::<N>(value, &what).map(Some)
    }

    pub fn take_numbers(&mut self, name: &str) -> Result<Vec<f32>, String> {
        let value = self.take(name)?;
        let what = self.field_what(name);
        value
            .array_items(&what)?
            .into_iter()
            .map(|item| item.f32_value(&what))
            .collect()
    }

    pub fn take_texts(&mut self, name: &str) -> Result<Vec<String>, String> {
        let value = self.take(name)?;
        let what = self.field_what(name);
        value
            .array_items(&what)?
            .into_iter()
            .map(|item| item.string_value(&what))
            .collect()
    }

    pub fn take_array(&mut self, name: &str) -> Result<Vec<Toml>, String> {
        let value = self.take(name)?;
        let what = self.field_what(name);
        value.array_items(&what)
    }

    pub fn take_optional_array(&mut self, name: &str) -> Result<Option<Vec<Toml>>, String> {
        let value = self.take_optional(name)?;
        let what = self.field_what(name);
        value.map(|value| value.array_items(&what)).transpose()
    }

    pub fn take_enum<T>(
        &mut self,
        name: &str,
        convert: impl Fn(&str) -> Option<T>,
    ) -> Result<T, String> {
        let metadata = self.schema.metadata(name);
        let value = self.take(name)?;
        let what = self.field_what(name);
        parse_enum_field(
            core::slice::from_ref(&metadata),
            self.schema.domains(),
            name,
            value,
            &what,
            convert,
        )
    }

    pub fn take_optional_enum<T>(
        &mut self,
        name: &str,
        convert: impl Fn(&str) -> Option<T>,
    ) -> Result<Option<T>, String> {
        let metadata = self.schema.metadata(name);
        let Some(value) = self.take_optional(name)? else {
            return Ok(None);
        };
        let what = self.field_what(name);
        parse_optional_enum_field(
            core::slice::from_ref(&metadata),
            self.schema.domains(),
            name,
            value,
            &what,
            convert,
        )
    }

    pub fn take_reference(&mut self, name: &str) -> Result<String, String> {
        let metadata = self.schema.metadata(name);
        let value = self.take(name)?;
        let what = self.field_what(name);
        parse_reference_field(core::slice::from_ref(&metadata), name, value, &what)
    }

    pub fn take_optional_reference(&mut self, name: &str) -> Result<Option<String>, String> {
        let metadata = self.schema.metadata(name);
        let Some(value) = self.take_optional(name)? else {
            return Ok(None);
        };
        let what = self.field_what(name);
        let id = parse_reference_field(core::slice::from_ref(&metadata), name, value, &what)?;
        Ok((!id.is_empty()).then_some(id))
    }

    pub fn take_references(&mut self, name: &str) -> Result<Vec<String>, String> {
        let field = self.schema.metadata(name);
        assert!(
            matches!(field.kind, FieldType::Texts(_)),
            "the schema field {name} holds no text list"
        );
        assert!(
            !field.references.is_empty(),
            "the schema field {name} declares no references"
        );
        let value = self.take(name)?;
        let what = self.field_what(name);
        let mut ids = Vec::new();
        for item in value.array_items(&what)? {
            let id = item.string_value(&what)?;
            if !(field.allow_empty && id.is_empty()) {
                check_reference_id(field.references, &id, &what)?;
            }
            ids.push(id);
        }
        Ok(ids)
    }

    pub fn take_enums<T>(
        &mut self,
        name: &str,
        convert: impl Fn(&str) -> Option<T>,
    ) -> Result<Vec<T>, String> {
        let field = self.schema.metadata(name);
        assert!(
            matches!(field.kind, FieldType::Texts(_)),
            "the schema field {name} holds no text list"
        );
        let domain = field
            .domain
            .unwrap_or_else(|| panic!("the schema field {name} declares no enum domain"));
        let values = enum_values(self.schema.domains(), domain);
        let value = self.take(name)?;
        let what = self.field_what(name);
        let mut items = Vec::new();
        for item in value.array_items(&what)? {
            let text = item.string_value(&what)?;
            if !(field.allow_empty && text.is_empty()) {
                check_domain_value(values, domain, &text, &what)?;
                items.push(convert(&text).unwrap_or_else(|| {
                    panic!("the schema domain {domain} lists {text} which its parser rejects")
                }));
            }
        }
        Ok(items)
    }

    pub fn take_value(&mut self, name: &str) -> Result<crate::Value, String> {
        assert!(
            matches!(self.schema.metadata(name).kind, FieldType::Value),
            "the schema field {name} holds no value",
        );
        let wildcard = self.take(name)?;
        let what = self.field_what(name);
        crate::Value::parse(wildcard, &what)
    }

    fn assert_taken(&self) {
        if let Some(name) = self
            .schema
            .names()
            .into_iter()
            .find(|name| !self.taken.contains(name))
        {
            panic!("the {} parser leaves the field {name} unread", self.what);
        }
    }

    pub fn done(self) -> Result<(), String> {
        self.assert_taken();
        self.fields.done()
    }

    pub fn into_extensions(self) -> Result<Vec<(String, Toml)>, String> {
        self.assert_taken();
        Ok(self.fields.into_pairs())
    }

    pub fn canonical(mut self) -> Result<Toml, String> {
        let names = self.schema.names();
        let mut entries = Vec::with_capacity(names.len());
        for name in names {
            if let Some(value) = self.take_optional(name)? {
                entries.push((name, value));
            }
        }
        self.done()?;
        Ok(Toml::object(entries))
    }
}

pub fn parse_enum_field<T>(
    fields: &[FieldMetadata<'_>],
    domains: &[EnumDomain],
    field_name: &str,
    value: Toml,
    what: &str,
    convert: impl Fn(&str) -> Option<T>,
) -> Result<T, String> {
    let field = fields
        .iter()
        .find(|field| field.name == field_name)
        .unwrap_or_else(|| panic!("the object schema holds no field {field_name}"));
    let domain = field
        .domain
        .unwrap_or_else(|| panic!("the schema field {field_name} declares no enum domain"));
    let values = enum_values(domains, domain);
    let name = value.string_value(what)?;
    check_domain_value(values, domain, &name, what)?;
    convert(&name)
        .ok_or_else(|| panic!("the schema domain {domain} lists {name} which its parser rejects"))
}

pub fn parse_optional_enum_field<T>(
    fields: &[FieldMetadata<'_>],
    domains: &[EnumDomain],
    field_name: &str,
    value: Toml,
    what: &str,
    convert: impl Fn(&str) -> Option<T>,
) -> Result<Option<T>, String> {
    let field = fields
        .iter()
        .find(|field| field.name == field_name)
        .unwrap_or_else(|| panic!("the object schema holds no field {field_name}"));
    let domain = field
        .domain
        .unwrap_or_else(|| panic!("the schema field {field_name} declares no enum domain"));
    let values = enum_values(domains, domain);
    let name = value.string_value(what)?;
    if field.allow_empty && name.is_empty() {
        return Ok(None);
    }
    check_domain_value(values, domain, &name, what)?;
    convert(&name)
        .map(Some)
        .ok_or_else(|| panic!("the schema domain {domain} lists {name} which its parser rejects"))
}

pub fn parse_reference_field(
    fields: &[FieldMetadata<'_>],
    field_name: &str,
    value: Toml,
    what: &str,
) -> Result<String, String> {
    let field = fields
        .iter()
        .find(|field| field.name == field_name)
        .unwrap_or_else(|| panic!("the object schema holds no field {field_name}"));
    assert!(
        !field.references.is_empty(),
        "the schema field {field_name} declares no references"
    );
    let id = value.string_value(what)?;
    if id.is_empty() {
        if field.allow_empty {
            return Ok(id);
        }
        let names = field
            .references
            .iter()
            .map(|kind| kind.name())
            .collect::<Vec<_>>()
            .join(" or ");
        return Err(format!("{what} holds no {names} id"));
    }
    check_reference_id(field.references, &id, what)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn text(name: &'static str, allow_empty: bool) -> FieldMetadata<'static> {
        FieldMetadata {
            name,
            kind: FieldType::Text,
            range: None,
            domain: None,
            references: &[],
            allow_empty,
        }
    }

    static FIELDS: [FieldMetadata<'static>; 3] = [
        text("format", false),
        text("name", false),
        FieldMetadata {
            name: "target",
            kind: FieldType::Text,
            range: None,
            domain: None,
            references: ReferenceKind::Node.slice(),
            allow_empty: true,
        },
    ];

    static REQUIRED: [&str; 2] = ["format", "name"];

    fn no_defaults() -> Toml {
        Toml::object(std::iter::empty::<(&str, Toml)>())
    }

    static SPEC: ObjectSpec = ObjectSpec {
        fields: &FIELDS,
        required: &REQUIRED,
        defaults: no_defaults,
        domains: &[],
        format: None,
        one_of: &[],
        objects: &[],
        scene_section: None,
    };

    #[test]
    fn object_fields_apply_required_and_default_metadata() {
        let value = Toml::parse("format = \"sample\"\nname = \"held\"\n", "the sample").unwrap();
        let mut fields = ObjectFields::of(&SPEC, value, "the sample").unwrap();
        assert_eq!(
            fields
                .take("format")
                .unwrap()
                .string_value("format")
                .unwrap(),
            "sample",
        );
        assert_eq!(
            fields.take("name").unwrap().string_value("name").unwrap(),
            "held",
        );
        assert_eq!(fields.take_optional("target").unwrap(), None);
        fields.done().unwrap();

        let missing = Toml::parse("format = \"sample\"\n", "the sample").unwrap();
        let mut fields = ObjectFields::of(&SPEC, missing, "the sample").unwrap();
        let _ = fields.take("format").unwrap();
        let error = fields.take("name").unwrap_err();
        assert!(error.contains("name"), "{error}");
    }

    #[test]
    fn text_metadata_bounds_empty_values_without_enum_domains() {
        let value = Toml::object([("name", Toml::string("   "))]);
        let error = check_object_fields(&FIELDS, &value, &[], "the sample").unwrap_err();
        assert!(error.contains("name"), "{error}");
        let value = Toml::object([("target", Toml::string(""))]);
        check_object_fields(&FIELDS, &value, &[], "the sample")
            .expect("a nullable reference allows the empty id");
        let value = Toml::object([("format", Toml::string(""))]);
        assert!(check_object_fields(&FIELDS, &value, &[], "the sample").is_err());
    }
}

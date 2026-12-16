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

pub struct ObjectSpec {
    pub fields: &'static [FieldMetadata<'static>],
    pub required: &'static [&'static str],
    pub defaults: fn() -> Toml,
    pub domains: &'static [EnumDomain],
    pub format: Option<&'static str>,
}

impl ObjectSpec {
    pub fn field(&self, name: &str) -> &'static FieldMetadata<'static> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .unwrap_or_else(|| panic!("the object schema holds no field {name}"))
    }
}

pub struct ObjectFields {
    spec: &'static ObjectSpec,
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
        let what = what.into();
        let defaults = (spec.defaults)().object_fields(what.as_str())?;
        for required in spec.required {
            spec.field(required);
        }
        for (name, default) in &defaults {
            let field = spec.field(name);
            crate::check_field_value(
                field,
                default,
                spec.domains,
                &format!("the default {name} of {}", what),
            )?;
        }
        let fields = Fields::of(value, what.as_str())?;
        Ok(Self {
            spec,
            what,
            fields,
            defaults,
            taken: Vec::new(),
        })
    }

    fn validate(&mut self, name: &str, value: &Toml) -> Result<Toml, String> {
        let field = self.spec.field(name);
        assert!(
            !self.taken.contains(&field.name),
            "the {} parser reads the field {name} twice",
            self.what,
        );
        let field_what = format!("the {name} of {}", self.what);
        check_field_value(field, value, self.spec.domains, &field_what)?;
        self.taken.push(field.name);
        Ok(value.clone())
    }

    pub fn take(&mut self, name: &str) -> Result<Toml, String> {
        if let Some(value) = self.fields.take(name) {
            return self.validate(name, &value);
        }
        if let Some((_, value)) = self.defaults.iter().find(|(held, _)| held == name) {
            let value = value.clone();
            return self.validate(name, &value);
        }
        self.spec.field(name);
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
        if self.spec.required.contains(&name) {
            return Err(format!("{} holds no `{name}`", self.what));
        }
        let field = self.spec.field(name);
        assert!(
            !self.taken.contains(&field.name),
            "the {} parser reads the field {name} twice",
            self.what,
        );
        self.taken.push(field.name);
        Ok(None)
    }

    pub fn done(self) -> Result<(), String> {
        if let Some(field) = self
            .spec
            .fields
            .iter()
            .find(|field| !self.taken.contains(&field.name))
        {
            panic!(
                "the {} parser leaves the field {} unread",
                self.what, field.name,
            );
        }
        self.fields.done()
    }

    pub fn canonical(mut self) -> Result<Toml, String> {
        let mut entries = Vec::with_capacity(self.spec.fields.len());
        for field in self.spec.fields {
            if let Some(value) = self.take_optional(field.name)? {
                entries.push((field.name, value));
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

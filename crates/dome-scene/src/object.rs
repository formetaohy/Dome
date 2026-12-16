use crate::component::ReferenceKind;
use crate::field_schema::{FieldMetadata, FieldType};
use crate::schema::EnumDomain;
use dome_toml::Toml;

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
    if id.is_empty() || crate::valid_id(id) {
        return Ok(());
    }
    let names = references
        .iter()
        .map(|kind| kind.name())
        .collect::<Vec<_>>()
        .join(" or ");
    Err(format!("{what} holds the {names} id {id}"))
}

pub fn check_object_fields(
    fields: &[FieldMetadata<'static>],
    value: &Toml,
    domains: &[EnumDomain],
    what: &str,
) -> Result<(), String> {
    for (key, held) in value.clone().object_fields(what)? {
        let Some(field) = fields.iter().find(|field| field.name == key) else {
            continue;
        };
        let field_what = format!("the {key} of {what}");
        field.kind.check_value(&held, field.range, &field_what)?;
        if let Some(domain) = field.domain {
            let values = enum_values(domains, domain);
            match field.kind {
                FieldType::Text => {
                    let value = held.clone().string_value(&field_what)?;
                    if !(field.allow_empty && value.is_empty()) {
                        check_domain_value(values, domain, &value, &field_what)?;
                    }
                }
                FieldType::Texts(_) => {
                    for item in held.clone().array_items(&field_what)? {
                        let value = item.string_value(&field_what)?;
                        if !(field.allow_empty && value.is_empty()) {
                            check_domain_value(values, domain, &value, &field_what)?;
                        }
                    }
                }
                _ => panic!(
                    "the schema field {key} bounds the enum domain {domain} on no text field"
                ),
            }
        }
        if !field.references.is_empty() {
            match field.kind {
                FieldType::Text => {
                    let id = held.clone().string_value(&field_what)?;
                    check_reference_id(field.references, &id, &field_what)?;
                }
                FieldType::Texts(_) => {
                    for item in held.clone().array_items(&field_what)? {
                        let id = item.string_value(&field_what)?;
                        check_reference_id(field.references, &id, &field_what)?;
                    }
                }
                _ => panic!("the schema field {key} declares references on no text field"),
            }
        }
    }
    Ok(())
}

pub fn parse_enum_field<T>(
    fields: &[FieldMetadata<'static>],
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
    fields: &[FieldMetadata<'static>],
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
    fields: &[FieldMetadata<'static>],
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

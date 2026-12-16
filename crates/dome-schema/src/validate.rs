use crate::schema::domain_values;
use dome_scene::field::no_axis;
use dome_scene::{Axis, FieldRange, FieldType, Value};
use dome_toml::Toml;

fn toml_of(value: &Value) -> Toml {
    match value {
        Value::Number(held) => Toml::from(*held),
        Value::Bool(held) => Toml::boolean(*held),
        Value::Text(held) => Toml::string(held.as_str()),
        Value::Vector(held) => Toml::array(held.to_array().into_iter().map(Toml::from).collect()),
        Value::Color(held) => Toml::array(held.to_array().into_iter().map(Toml::from).collect()),
    }
}

fn check_whole(
    kind: FieldType,
    range: Option<FieldRange>,
    value: &Value,
    what: &str,
) -> Result<(), String> {
    let number = value.number()?;
    if !number.is_finite() || number < 0.0 || number.fract() != 0.0 {
        return Err(format!("{what} holds {number}"));
    }
    kind.check_value(&Toml::whole(number as u64), range, what)
}

fn check_vector(
    kind: FieldType,
    range: Option<FieldRange>,
    value: &Value,
    axis: Option<Axis>,
    what: &str,
) -> Result<(), String> {
    let FieldType::Vector(size) = kind else {
        unreachable!("a vector metadata holds a vector size");
    };
    if axis.is_some() {
        if size.count() != 3 {
            return Err(format!("{what} holds no axis"));
        }
        let number = value.number()?;
        return FieldType::Number.check_value(&Toml::from(number), range, what);
    }
    FieldType::Vector(size).check_value(&toml_of(value), range, what)
}

pub(crate) fn check_component_toml(
    spec: &dome_scene::ComponentSpec,
    value: &Toml,
    what: &str,
) -> Result<(), String> {
    for (key, held) in value.clone().object_fields(what)? {
        let Some(field) = spec.field(&key) else {
            continue;
        };
        let field_what = format!("the {key} of {what}");
        field.kind.check_value(&held, field.range, &field_what)?;
        if let Some(domain) = field.domain {
            let values = domain_values(domain);
            match field.kind {
                FieldType::Text => {
                    let name = held.clone().string_value(&field_what)?;
                    if !values.contains(&name.as_str()) {
                        return Err(format!("{field_what} holds {name}, which is no {domain}"));
                    }
                }
                FieldType::Texts(_) => {
                    for item in held.clone().array_items(&field_what)? {
                        let name = item.string_value(&field_what)?;
                        if !values.contains(&name.as_str()) {
                            return Err(format!("{field_what} holds {name}, which is no {domain}"));
                        }
                    }
                }
                _ => panic!(
                    "the schema field {key} bounds the enum domain {domain} on no text field"
                ),
            }
        }
        if !field.references.is_empty() {
            let names = field
                .references
                .iter()
                .map(|kind| kind.name())
                .collect::<Vec<_>>()
                .join(" or ");
            match field.kind {
                FieldType::Text => {
                    let id = held.clone().string_value(&field_what)?;
                    if id.is_empty() {
                        if !field.allow_empty {
                            return Err(format!("{field_what} holds no {names} id"));
                        }
                    } else {
                        check_reference_id(field.references, &id, &field_what)?;
                    }
                }
                FieldType::Texts(_) => {
                    for item in held.clone().array_items(&field_what)? {
                        let id = item.string_value(&field_what)?;
                        if id.is_empty() {
                            if !field.allow_empty {
                                return Err(format!("{field_what} holds no {names} id"));
                            }
                        } else {
                            check_reference_id(field.references, &id, &field_what)?;
                        }
                    }
                }
                _ => panic!("the schema field {key} declares references on no text field"),
            }
        }
    }
    Ok(())
}

fn check_reference_id(
    references: &[dome_scene::ReferenceKind],
    id: &str,
    what: &str,
) -> Result<(), String> {
    dome_scene::check_reference_id(references, id, what)
}

pub(crate) fn check_field(
    field: &dome_scene::FieldMetadata<'static>,
    value: &Value,
    axis: Option<Axis>,
    what: &str,
) -> Result<(), String> {
    let kind = field.kind;
    let range = field.range;
    match kind {
        FieldType::Number => {
            no_axis(axis, what)?;
            FieldType::Number.check_value(&toml_of(value), range, what)?;
        }
        FieldType::Whole => {
            no_axis(axis, what)?;
            check_whole(kind, range, value, what)?;
        }
        FieldType::Vector(_) => check_vector(kind, range, value, axis, what)?,
        FieldType::Bool
        | FieldType::Text
        | FieldType::Numbers(_)
        | FieldType::Texts(_)
        | FieldType::Object
        | FieldType::Objects(_)
        | FieldType::Map(_)
        | FieldType::Union(_)
        | FieldType::Value => {
            no_axis(axis, what)?;
            kind.check_value(&toml_of(value), range, what)?;
        }
    }
    if let Some(domain) = field.domain {
        if !kind.same_kind(FieldType::Text) {
            panic!("the field metadata bounds the domain {domain} on no text field");
        }
        let name = value.text()?;
        if !(field.allow_empty && name.is_empty()) && !domain_values(domain).contains(&name) {
            return Err(format!("{what} holds {name}, which is no {domain}"));
        }
    }
    if !field.references.is_empty() {
        if !kind.same_kind(FieldType::Text) {
            panic!("the field metadata declares references on no text field");
        }
        let id = value.text()?;
        if id.is_empty() {
            if !field.allow_empty {
                let names = field
                    .references
                    .iter()
                    .map(|kind| kind.name())
                    .collect::<Vec<_>>()
                    .join(" or ");
                return Err(format!("{what} holds no {names} id"));
            }
        } else if !dome_scene::valid_id(id) {
            let names = field
                .references
                .iter()
                .map(|kind| kind.name())
                .collect::<Vec<_>>()
                .join(" or ");
            return Err(format!("{what} holds the {names} id {id}"));
        }
    }
    Ok(())
}

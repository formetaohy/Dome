use dome_scene::field::no_axis;
use dome_scene::{Axis, EnumDomain, FieldMetadata, FieldType, Value};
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
        dome_scene::check_field_value(&field.metadata(), &held, spec.domains, &field_what)?;
    }
    Ok(())
}

pub(crate) fn check_field(
    field: &FieldMetadata<'static>,
    domains: &[EnumDomain],
    value: &Value,
    axis: Option<Axis>,
    what: &str,
) -> Result<(), String> {
    match field.kind {
        FieldType::Whole => {
            no_axis(axis, what)?;
            let number = value.number()?;
            if !number.is_finite() || number < 0.0 || number.fract() != 0.0 {
                return Err(format!("{what} holds {number}"));
            }
            dome_scene::check_field_value(field, &Toml::whole(number as u64), domains, what)
        }
        FieldType::Vector(size) if axis.is_some() => {
            if size.count() != 3 {
                return Err(format!("{what} holds no axis"));
            }
            let scalar = FieldMetadata {
                kind: FieldType::Number,
                ..*field
            };
            let number = value.number()?;
            dome_scene::check_field_value(&scalar, &Toml::from(number), domains, what)
        }
        _ => {
            no_axis(axis, what)?;
            dome_scene::check_field_value(field, &toml_of(value), domains, what)
        }
    }
}

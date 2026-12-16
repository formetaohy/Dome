use super::{GraphAsset, GraphCondition, GraphEntry, GraphParameter, GraphState, GraphTransition};
use crate::reference::AnimationId;
use crate::reference::valid_id;
use dome_animation::{Comparison, Parameter};
use dome_toml::{Fields, Toml};

fn defaulted(fields: &mut Fields, entry: &str, name: &str) -> Toml {
    crate::asset_schema::take_or_default(fields, entry, name)
        .unwrap_or_else(|| panic!("the schema entry {entry} defaults no {name}"))
}

pub(crate) fn parse(value: Toml, what: &str) -> Result<GraphEntry, String> {
    crate::asset_schema::check_entry_complete("graphs", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let entry = fields
        .need("entry")?
        .string_value(&format!("the entry of {what}"))?;
    let parameters = defaulted(&mut fields, "graphs", "parameters")
        .array_items(&format!("the parameters of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, value)| parameter_of(value, &format!("parameter {index} of {what}")))
        .collect::<Result<Vec<_>, String>>()?;
    let states = fields
        .need("states")?
        .array_items(&format!("the states of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, value)| state_of(value, &format!("state {index} of {what}")))
        .collect::<Result<Vec<_>, String>>()?;
    let transitions = defaulted(&mut fields, "graphs", "transitions")
        .array_items(&format!("the transitions of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, value)| transition_of(value, &format!("transition {index} of {what}")))
        .collect::<Result<Vec<_>, String>>()?;
    fields.done()?;
    if !valid_id(&id) {
        return Err(format!("the graph id {id} holds no letter, digit, _ or -"));
    }
    Ok(GraphEntry::new(
        id,
        GraphAsset::new(entry, parameters, states, transitions),
    ))
}

fn parameter_of(value: Toml, what: &str) -> Result<GraphParameter, String> {
    crate::asset_schema::check_entry_complete("graph.parameter", &value, what)?;
    let variant = crate::asset_schema::choose_one_of("graph.parameter", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let name = fields
        .need("name")?
        .string_value(&format!("the name of {what}"))?;
    let default = parameter_value(&mut fields, variant, what)?;
    fields.done()?;
    Ok(GraphParameter { name, default })
}

fn parameter_value(fields: &mut Fields, variant: usize, what: &str) -> Result<Parameter, String> {
    match variant {
        0 => Ok(Parameter::Number(fields.need("number")?.f32_value(what)?)),
        1 => Ok(Parameter::Boolean(
            fields.need("boolean")?.boolean_value(what)?,
        )),
        _ => unreachable!("the graph schema holds its parameter alternatives"),
    }
}

fn state_of(value: Toml, what: &str) -> Result<GraphState, String> {
    crate::asset_schema::check_entry_complete("graph.state", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let clip = AnimationId::new(crate::asset_schema::parse_reference(
        "graph.state",
        "clip",
        fields.need("clip")?,
        &format!("the clip of {what}"),
    )?);
    let speed = fields
        .need("speed")?
        .f32_value(&format!("the speed of {what}"))?;
    let looped = fields
        .need("looped")?
        .boolean_value(&format!("the loop of {what}"))?;
    fields.done()?;
    GraphState::new(&id, clip, speed, looped)
}

fn transition_of(value: Toml, what: &str) -> Result<GraphTransition, String> {
    crate::asset_schema::check_entry_complete("graph.transition", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let from = fields
        .need("from")?
        .string_value(&format!("the source of {what}"))?;
    let to = fields
        .need("to")?
        .string_value(&format!("the target of {what}"))?;
    let fade = fields
        .need("fade")?
        .f32_value(&format!("the fade of {what}"))?;
    let exit = fields
        .need("exit")?
        .f32_value(&format!("the exit of {what}"))?;
    let conditions = defaulted(&mut fields, "graph.transition", "conditions")
        .array_items(&format!("the conditions of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, value)| condition_of(value, &format!("condition {index} of {what}")))
        .collect::<Result<Vec<_>, String>>()?;
    fields.done()?;
    GraphTransition::new(&from, &to, fade, exit, conditions)
}

fn condition_of(value: Toml, what: &str) -> Result<GraphCondition, String> {
    crate::asset_schema::check_entry_complete("graph.condition", &value, what)?;
    let variant = crate::asset_schema::choose_one_of("graph.condition", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let parameter = fields
        .need("parameter")?
        .string_value(&format!("the parameter of {what}"))?;
    let comparison = crate::asset_schema::parse_enum(
        "graph.condition",
        "comparison",
        fields.need("comparison")?,
        &format!("the comparison of {what}"),
        Comparison::of,
    )?;
    let value = parameter_value(&mut fields, variant, what)?;
    fields.done()?;
    Ok(GraphCondition::new(&parameter, comparison, value))
}

use super::{GraphAsset, GraphCondition, GraphEntry, GraphParameter, GraphState, GraphTransition};
use crate::reference::AnimationId;
use crate::reference::valid_id;
use dome_animation::{Comparison, Parameter};
use dome_toml::Toml;

pub(crate) fn parse(value: Toml, what: &str) -> Result<GraphEntry, String> {
    let mut fields =
        crate::object::ObjectFields::of(crate::asset_schema::spec("graphs"), value, what)?;
    let id = fields.take_text("id")?;
    let entry = fields.take_text("entry")?;
    let parameters = fields
        .take_array("parameters")?
        .into_iter()
        .enumerate()
        .map(|(index, value)| parameter_of(value, &format!("parameter {index} of {what}")))
        .collect::<Result<Vec<_>, String>>()?;
    let states = fields
        .take_array("states")?
        .into_iter()
        .enumerate()
        .map(|(index, value)| state_of(value, &format!("state {index} of {what}")))
        .collect::<Result<Vec<_>, String>>()?;
    let transitions = fields
        .take_array("transitions")?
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
    let spec = crate::asset_schema::spec("graph.parameter");
    let variant = spec.choose_one_of(&value, what)?;
    let mut fields = crate::object::ObjectFields::of(spec, value, what)?;
    let name = fields.take_text("name")?;
    let number = fields.take_optional_number("number")?;
    let boolean = fields.take_optional_bool("boolean")?;
    fields.done()?;
    let default = match variant {
        0 => Parameter::Number(number.expect("the selected parameter holds its number")),
        1 => Parameter::Boolean(boolean.expect("the selected parameter holds its boolean")),
        _ => unreachable!("the graph schema holds its parameter alternatives"),
    };
    Ok(GraphParameter { name, default })
}

fn state_of(value: Toml, what: &str) -> Result<GraphState, String> {
    let mut fields =
        crate::object::ObjectFields::of(crate::asset_schema::spec("graph.state"), value, what)?;
    let id = fields.take_text("id")?;
    let clip = AnimationId::new(fields.take_reference("clip")?);
    let speed = fields.take_number("speed")?;
    let looped = fields.take_bool("looped")?;
    fields.done()?;
    GraphState::new(&id, clip, speed, looped)
}

fn transition_of(value: Toml, what: &str) -> Result<GraphTransition, String> {
    let mut fields = crate::object::ObjectFields::of(
        crate::asset_schema::spec("graph.transition"),
        value,
        what,
    )?;
    let from = fields.take_text("from")?;
    let to = fields.take_text("to")?;
    let fade = fields.take_number("fade")?;
    let exit = fields.take_number("exit")?;
    let conditions = fields
        .take_array("conditions")?
        .into_iter()
        .enumerate()
        .map(|(index, value)| condition_of(value, &format!("condition {index} of {what}")))
        .collect::<Result<Vec<_>, String>>()?;
    fields.done()?;
    GraphTransition::new(&from, &to, fade, exit, conditions)
}

fn condition_of(value: Toml, what: &str) -> Result<GraphCondition, String> {
    let spec = crate::asset_schema::spec("graph.condition");
    let variant = spec.choose_one_of(&value, what)?;
    let mut fields = crate::object::ObjectFields::of(spec, value, what)?;
    let parameter = fields.take_text("parameter")?;
    let comparison = fields.take_enum("comparison", Comparison::of)?;
    let number = fields.take_optional_number("number")?;
    let boolean = fields.take_optional_bool("boolean")?;
    fields.done()?;
    let value = match variant {
        0 => Parameter::Number(number.expect("the selected condition holds its number")),
        1 => Parameter::Boolean(boolean.expect("the selected condition holds its boolean")),
        _ => unreachable!("the graph schema holds its condition alternatives"),
    };
    Ok(GraphCondition::new(&parameter, comparison, value))
}

mod toml;

pub(crate) use toml::parse;

use crate::reference::AnimationId;
use crate::reference::valid_id;
use dome_animation::{Comparison, Parameter};
use dome_ecs::{State, StateHasher};

#[derive(Clone, Debug, PartialEq)]
pub struct GraphEntry {
    pub id: String,
    pub asset: GraphAsset,
}

impl State for GraphEntry {
    fn feed_state(&self, state: &mut StateHasher) {
        crate::digest::feed_graph(state, self);
    }
}

impl GraphEntry {
    pub fn state_hash(&self) -> u64 {
        let mut state = StateHasher::new();
        State::feed_state(self, &mut state);
        state.finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphAsset {
    entry: String,
    parameters: Vec<GraphParameter>,
    states: Vec<GraphState>,
    transitions: Vec<GraphTransition>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphParameter {
    name: String,
    default: Parameter,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphState {
    id: String,
    clip: AnimationId,
    speed: f32,
    looped: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphTransition {
    from: String,
    to: String,
    fade: f32,
    exit: f32,
    conditions: Vec<GraphCondition>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphCondition {
    parameter: String,
    comparison: Comparison,
    value: Parameter,
}

impl GraphEntry {
    pub fn new(id: impl Into<String>, asset: GraphAsset) -> Self {
        let id = id.into();
        assert!(
            valid_id(&id),
            "the graph id {id} holds no letter, digit, _ or -"
        );
        Self { id, asset }
    }
}

impl GraphAsset {
    pub fn new(
        entry: impl Into<String>,
        parameters: Vec<GraphParameter>,
        states: Vec<GraphState>,
        transitions: Vec<GraphTransition>,
    ) -> Self {
        assert!(!states.is_empty(), "an animation graph holds no state");
        Self {
            entry: entry.into(),
            parameters,
            states,
            transitions,
        }
    }

    pub fn entry(&self) -> &str {
        &self.entry
    }

    pub fn parameters(&self) -> &[GraphParameter] {
        &self.parameters
    }

    pub fn parameter(&self, name: &str) -> Option<&GraphParameter> {
        self.parameters.iter().find(|held| held.name == name)
    }

    pub fn states(&self) -> &[GraphState] {
        &self.states
    }

    pub fn state(&self, id: &str) -> Option<&GraphState> {
        self.states.iter().find(|held| held.id == id)
    }

    pub(crate) fn rebased(&self, prefix: &str) -> Self {
        let mut held = self.clone();
        for state in &mut held.states {
            state.clip = AnimationId::new(format!("{prefix}{}", state.clip.as_str()));
        }
        held
    }

    pub fn transitions(&self) -> &[GraphTransition] {
        &self.transitions
    }

    pub fn validate(&self, scene: &crate::scene::Scene) -> Result<(), String> {
        if self.state(&self.entry).is_none() {
            return Err(format!(
                "the animation graph enters {}, which it does not hold",
                self.entry,
            ));
        }
        let mut parameters = Vec::new();
        for parameter in &self.parameters {
            if !valid_id(&parameter.name) {
                return Err(format!(
                    "the animation graph parameter {} holds no letter, digit, _ or -",
                    parameter.name,
                ));
            }
            if parameters.contains(&parameter.name.as_str()) {
                return Err(format!(
                    "the animation graph holds the parameter {} twice",
                    parameter.name,
                ));
            }
            parameters.push(parameter.name.as_str());
        }
        if self.states.is_empty() {
            return Err(String::from("the animation graph holds no state"));
        }
        let mut states = Vec::new();
        for state in &self.states {
            if !valid_id(&state.id) {
                return Err(format!(
                    "the animation state {} holds no letter, digit, _ or -",
                    state.id,
                ));
            }
            if states.contains(&state.id.as_str()) {
                return Err(format!(
                    "the animation graph holds the state {} twice",
                    state.id,
                ));
            }
            states.push(state.id.as_str());
            crate::asset_schema::access("graph.state").check_scene(
                scene,
                "clip",
                &crate::FieldValue::Text(String::from(state.clip.as_str())),
                &format!("the clip of the animation state {}", state.id),
            )?;
        }
        for transition in &self.transitions {
            if !states.contains(&transition.from.as_str()) {
                return Err(format!(
                    "the animation transition leaves {}, which the graph does not hold",
                    transition.from,
                ));
            }
            if !states.contains(&transition.to.as_str()) {
                return Err(format!(
                    "the animation transition enters {}, which the graph does not hold",
                    transition.to,
                ));
            }
            if transition.from == transition.to {
                return Err(format!(
                    "the animation transition leaves {} for itself",
                    transition.from,
                ));
            }
            if !transition.fade.is_finite() || transition.fade < 0.0 {
                return Err(format!(
                    "the animation transition {} to {} fades over {}",
                    transition.from, transition.to, transition.fade,
                ));
            }
            if !transition.exit.is_finite() || !(0.0..=1.0).contains(&transition.exit) {
                return Err(format!(
                    "the animation transition {} to {} exits at {}",
                    transition.from, transition.to, transition.exit,
                ));
            }
            if transition.conditions.is_empty() && transition.exit <= 0.0 {
                return Err(format!(
                    "the animation transition {} to {} holds no condition and no exit time",
                    transition.from, transition.to,
                ));
            }
            for condition in &transition.conditions {
                let Some(parameter) = self.parameter(&condition.parameter) else {
                    return Err(format!(
                        "the animation transition {} to {} conditions the parameter {}, which the graph does not hold",
                        transition.from, transition.to, condition.parameter,
                    ));
                };
                if !parameter.default.shares_kind(condition.value) {
                    return Err(format!(
                        "the animation transition {} to {} compares the {} parameter {} with a {}",
                        transition.from,
                        transition.to,
                        parameter.default.name(),
                        condition.parameter,
                        condition.value.name(),
                    ));
                }
                if matches!(parameter.default, Parameter::Boolean(_))
                    && !matches!(
                        condition.comparison,
                        Comparison::Equal | Comparison::NotEqual
                    )
                {
                    return Err(format!(
                        "the animation transition {} to {} compares the boolean parameter {} with {}",
                        transition.from,
                        transition.to,
                        condition.parameter,
                        condition.comparison.name(),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl GraphParameter {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn default(&self) -> Parameter {
        self.default
    }
}

impl GraphState {
    pub fn new(id: &str, clip: AnimationId, speed: f32, looped: bool) -> Result<Self, String> {
        if !speed.is_finite() {
            return Err(format!("the animation state {id} holds {speed}"));
        }
        Ok(Self {
            id: String::from(id),
            clip,
            speed,
            looped,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn clip(&self) -> &AnimationId {
        &self.clip
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn looped(&self) -> bool {
        self.looped
    }
}

impl GraphTransition {
    fn new(
        from: &str,
        to: &str,
        fade: f32,
        exit: f32,
        conditions: Vec<GraphCondition>,
    ) -> Result<Self, String> {
        if !fade.is_finite() || fade < 0.0 {
            return Err(format!(
                "the animation transition {from} to {to} fades over {fade}"
            ));
        }
        if from == to {
            return Err(format!("the animation transition leaves {from} for itself"));
        }
        if !(0.0..=1.0).contains(&exit) {
            return Err(format!(
                "the animation transition {from} to {to} exits at {exit}"
            ));
        }
        Ok(Self {
            from: String::from(from),
            to: String::from(to),
            fade,
            exit,
            conditions,
        })
    }

    pub fn from(&self) -> &str {
        &self.from
    }

    pub fn to(&self) -> &str {
        &self.to
    }

    pub fn fade(&self) -> f32 {
        self.fade
    }

    pub fn exit(&self) -> f32 {
        self.exit
    }

    pub fn conditions(&self) -> &[GraphCondition] {
        &self.conditions
    }
}

impl GraphCondition {
    fn new(parameter: &str, comparison: Comparison, value: Parameter) -> Self {
        Self {
            parameter: String::from(parameter),
            comparison,
            value,
        }
    }

    pub fn parameter(&self) -> &str {
        &self.parameter
    }

    pub fn comparison(&self) -> Comparison {
        self.comparison
    }

    pub fn value(&self) -> Parameter {
        self.value
    }
}

impl crate::table::Identified for GraphEntry {
    fn id(&self) -> &str {
        &self.id
    }
}

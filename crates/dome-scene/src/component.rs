use crate::field::Axis;
use crate::model::ModelEntry;
use crate::node::Node;
use crate::scene::Scene;
use crate::value::{Effect, Value};
use dome_toml::Toml;
use std::any::Any;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReferenceKind {
    Node,
    Mesh,
    Material,
    Image,
    Model,
    Skin,
    Animation,
    Sound,
    Graph,
    AudioBus,
    Environment,
}

impl ReferenceKind {
    pub const ALL: [Self; 11] = [
        Self::Node,
        Self::Mesh,
        Self::Material,
        Self::Image,
        Self::Model,
        Self::Skin,
        Self::Animation,
        Self::Sound,
        Self::Graph,
        Self::AudioBus,
        Self::Environment,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Mesh => "mesh",
            Self::Material => "material",
            Self::Image => "image",
            Self::Model => "model",
            Self::Skin => "skin",
            Self::Animation => "animation",
            Self::Sound => "sound",
            Self::Graph => "graph",
            Self::AudioBus => "audio_bus",
            Self::Environment => "environment",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    None,
    Node,
    World,
}

impl Reach {
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Node => "node",
            Self::World => "world",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeAccess {
    ReadOnly,
    Writable,
}

impl RuntimeAccess {
    pub const fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Writable => "writable",
        }
    }

    pub const fn writable(self) -> bool {
        matches!(self, Self::Writable)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeField {
    pub pattern: &'static str,
    pub access: RuntimeAccess,
}

impl RuntimeField {
    pub const fn writable(pattern: &'static str) -> Self {
        Self {
            pattern,
            access: RuntimeAccess::Writable,
        }
    }

    pub const fn read_only(pattern: &'static str) -> Self {
        Self {
            pattern,
            access: RuntimeAccess::ReadOnly,
        }
    }

    pub fn matches(&self, field: &str) -> bool {
        match self.pattern.strip_suffix(".*") {
            Some(prefix) => field
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.') && rest.len() > 1),
            None => self.pattern == field,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservedBranch {
    pub value: &'static str,
    pub fields: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservedCondition {
    pub field: &'static str,
    pub branches: &'static [ObservedBranch],
}

pub struct ComponentSpec {
    pub name: &'static str,
    pub required: bool,
    pub fields: &'static [&'static str],
    pub runtime_fields: &'static [RuntimeField],
    pub observed_fields: &'static [&'static str],
    pub observed_conditions: &'static [ObservedCondition],
    pub reach: Reach,
}

impl ComponentSpec {
    pub fn runtime_field(&self, field: &str) -> Option<&'static RuntimeField> {
        self.runtime_fields.iter().find(|held| held.matches(field))
    }

    pub fn runtime_names(&self, access: RuntimeAccess) -> Vec<&'static str> {
        self.runtime_fields
            .iter()
            .filter(|held| held.access == access)
            .map(|held| held.pattern)
            .collect()
    }
}

pub trait Component: Send + Sync {
    fn name(&self) -> &'static str;

    fn clone_box(&self) -> Box<dyn Component>;

    fn equals(&self, other: &dyn Component) -> bool;

    fn read(&self, field: &str) -> Option<Value>;

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String>;

    fn observed(&self) -> Toml;

    fn runtime(&self) -> Toml;

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String>;

    fn as_any(&self) -> &dyn Any;

    fn as_any_mut(&mut self) -> &mut dyn Any;

    fn references(&self, kind: ReferenceKind, id: &str) -> bool;

    fn binds<'a>(&'a self, _scene: &'a Scene) -> Vec<&'a str> {
        Vec::new()
    }

    fn remap(&mut self, prefix: &str);
}

pub trait Schema: Send + Sync {
    fn specs(&self) -> &[&'static ComponentSpec];

    fn spec(&self, name: &str) -> Option<&'static ComponentSpec>;

    fn parse(&self, name: &str, value: Toml, what: &str) -> Result<Box<dyn Component>, String>;

    fn create(&self, scene: &Scene, name: &str) -> Result<Box<dyn Component>, String>;

    fn expand_nodes(&self, nodes: Vec<Node>) -> Result<Vec<Node>, String> {
        Ok(nodes)
    }

    fn expand_model(
        &self,
        _instance: &Node,
        model: &ModelEntry,
        _held: &dome_gltf::Model,
    ) -> Result<crate::model::ModelExpansion, String> {
        Err(format!(
            "the scene holds the model {} which its schema expands into no node",
            model.id,
        ))
    }

    fn validate(&self, _scene: &Scene) -> Result<(), String> {
        Ok(())
    }
}

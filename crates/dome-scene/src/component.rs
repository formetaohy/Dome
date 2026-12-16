use crate::field::Axis;
use crate::field_schema::{FieldMetadata, FieldRange, FieldType, LengthRange, VectorSize};
use crate::model::ModelEntry;
use crate::node::Node;
use crate::scene::Scene;
use crate::schema::EnumDomain;
use crate::value::{Effect, Value};
use dome_math::Vec3;
use dome_toml::{Fields, Toml};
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

    pub const fn slice(self) -> &'static [Self] {
        match self {
            Self::Node => &[Self::Node],
            Self::Mesh => &[Self::Mesh],
            Self::Material => &[Self::Material],
            Self::Image => &[Self::Image],
            Self::Model => &[Self::Model],
            Self::Skin => &[Self::Skin],
            Self::Animation => &[Self::Animation],
            Self::Sound => &[Self::Sound],
            Self::Graph => &[Self::Graph],
            Self::AudioBus => &[Self::AudioBus],
            Self::Environment => &[Self::Environment],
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RuntimeField {
    pub pattern: &'static str,
    pub access: RuntimeAccess,
    pub kind: FieldType,
    pub range: Option<FieldRange>,
    pub domain: Option<&'static str>,
    pub references: &'static [ReferenceKind],
    pub allow_empty: bool,
}

impl RuntimeField {
    const fn number(pattern: &'static str, access: RuntimeAccess, range: FieldRange) -> Self {
        Self {
            pattern,
            access,
            kind: FieldType::Number,
            range: Some(range),
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }

    const fn whole(pattern: &'static str, access: RuntimeAccess, range: FieldRange) -> Self {
        Self {
            pattern,
            access,
            kind: FieldType::Whole,
            range: Some(range),
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }

    const fn boolean(pattern: &'static str, access: RuntimeAccess) -> Self {
        Self {
            pattern,
            access,
            kind: FieldType::Bool,
            range: None,
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }

    const fn text(pattern: &'static str, access: RuntimeAccess) -> Self {
        Self {
            pattern,
            access,
            kind: FieldType::Text,
            range: None,
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }

    const fn vector(
        pattern: &'static str,
        access: RuntimeAccess,
        range: FieldRange,
        size: VectorSize,
    ) -> Self {
        Self {
            pattern,
            access,
            kind: FieldType::Vector(size),
            range: Some(range),
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }

    const fn value(pattern: &'static str, access: RuntimeAccess) -> Self {
        Self {
            pattern,
            access,
            kind: FieldType::Value,
            range: None,
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }

    const fn union(
        pattern: &'static str,
        access: RuntimeAccess,
        kinds: &'static [FieldType],
    ) -> Self {
        Self {
            pattern,
            access,
            kind: FieldType::Union(kinds),
            range: None,
            domain: None,
            references: &[],
            allow_empty: false,
        }
    }

    pub const fn writable_number(pattern: &'static str, range: FieldRange) -> Self {
        Self::number(pattern, RuntimeAccess::Writable, range)
    }

    pub const fn read_only_number(pattern: &'static str, range: FieldRange) -> Self {
        Self::number(pattern, RuntimeAccess::ReadOnly, range)
    }

    pub const fn writable_whole(pattern: &'static str, range: FieldRange) -> Self {
        Self::whole(pattern, RuntimeAccess::Writable, range)
    }

    pub const fn read_only_whole(pattern: &'static str, range: FieldRange) -> Self {
        Self::whole(pattern, RuntimeAccess::ReadOnly, range)
    }

    pub const fn writable_boolean(pattern: &'static str) -> Self {
        Self::boolean(pattern, RuntimeAccess::Writable)
    }

    pub const fn read_only_boolean(pattern: &'static str) -> Self {
        Self::boolean(pattern, RuntimeAccess::ReadOnly)
    }

    pub const fn writable_text(pattern: &'static str) -> Self {
        Self::text(pattern, RuntimeAccess::Writable)
    }

    pub const fn read_only_text(pattern: &'static str) -> Self {
        Self::text(pattern, RuntimeAccess::ReadOnly)
    }

    pub const fn writable_vector(
        pattern: &'static str,
        range: FieldRange,
        size: VectorSize,
    ) -> Self {
        Self::vector(pattern, RuntimeAccess::Writable, range, size)
    }

    pub const fn read_only_vector(
        pattern: &'static str,
        range: FieldRange,
        size: VectorSize,
    ) -> Self {
        Self::vector(pattern, RuntimeAccess::ReadOnly, range, size)
    }

    pub const fn writable_value(pattern: &'static str) -> Self {
        Self::value(pattern, RuntimeAccess::Writable)
    }

    pub const fn writable_union(pattern: &'static str, kinds: &'static [FieldType]) -> Self {
        Self::union(pattern, RuntimeAccess::Writable, kinds)
    }

    pub const fn read_only_value(pattern: &'static str) -> Self {
        Self::value(pattern, RuntimeAccess::ReadOnly)
    }

    pub const fn domain(mut self, domain: &'static str) -> Self {
        self.domain = Some(domain);
        self
    }

    pub const fn reference(mut self, kind: ReferenceKind) -> Self {
        self.references = kind.slice();
        self
    }

    pub const fn allow_empty(mut self) -> Self {
        self.allow_empty = true;
        self
    }

    pub fn metadata(&self) -> FieldMetadata<'static> {
        FieldMetadata {
            name: self.pattern,
            kind: self.kind,
            range: self.range,
            domain: self.domain,
            references: self.references,
            allow_empty: self.allow_empty,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldDefault {
    Bool(bool),
    Whole(u64),
    Number(f32),
    Text(&'static str),
    Numbers(&'static [f32]),
    Objects,
}

impl FieldDefault {
    pub fn toml(self) -> Toml {
        match self {
            Self::Bool(value) => Toml::boolean(value),
            Self::Whole(value) => Toml::whole(value),
            Self::Number(value) => Toml::float(value),
            Self::Text(value) => Toml::string(value),
            Self::Numbers(values) => {
                Toml::array(values.iter().map(|value| Toml::float(*value)).collect())
            }
            Self::Objects => Toml::array(Vec::new()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComponentField {
    pub name: &'static str,
    pub default: Option<FieldDefault>,
    pub domain: Option<&'static str>,
    pub kind: FieldType,
    pub range: Option<FieldRange>,
    pub references: &'static [ReferenceKind],
    pub allow_empty: bool,
}

impl ComponentField {
    pub const fn required(name: &'static str) -> Self {
        Self {
            name,
            default: None,
            domain: None,
            kind: FieldType::Text,
            range: None,
            references: &[],
            allow_empty: false,
        }
    }

    pub const fn default(name: &'static str, value: FieldDefault) -> Self {
        let kind = match value {
            FieldDefault::Bool(_) => FieldType::Bool,
            FieldDefault::Whole(_) => FieldType::Whole,
            FieldDefault::Number(_) => FieldType::Number,
            FieldDefault::Text(_) => FieldType::Text,
            FieldDefault::Numbers(_) => FieldType::Numbers(LengthRange::any()),
            FieldDefault::Objects => FieldType::Objects(LengthRange::any()),
        };
        Self {
            name,
            default: Some(value),
            domain: None,
            kind,
            range: None,
            references: &[],
            allow_empty: false,
        }
    }

    pub const fn number(mut self, range: FieldRange) -> Self {
        self.kind = FieldType::Number;
        self.range = Some(range);
        self
    }

    pub const fn whole(mut self, range: FieldRange) -> Self {
        self.kind = FieldType::Whole;
        self.range = Some(range);
        self
    }

    pub const fn boolean(mut self) -> Self {
        self.kind = FieldType::Bool;
        self.range = None;
        self
    }

    pub const fn text(mut self) -> Self {
        self.kind = FieldType::Text;
        self.range = None;
        self
    }

    pub const fn vector(mut self, range: FieldRange, size: VectorSize) -> Self {
        self.kind = FieldType::Vector(size);
        self.range = Some(range);
        self
    }

    pub const fn numbers(mut self, range: FieldRange, length: LengthRange) -> Self {
        self.kind = FieldType::Numbers(length);
        self.range = Some(range);
        self
    }

    pub const fn texts(mut self, length: LengthRange) -> Self {
        self.kind = FieldType::Texts(length);
        self.range = None;
        self
    }

    pub const fn objects(mut self, length: LengthRange) -> Self {
        self.kind = FieldType::Objects(length);
        self.range = None;
        self
    }

    pub const fn value(mut self) -> Self {
        self.kind = FieldType::Value;
        self.range = None;
        self
    }

    pub const fn domain(self, domain: &'static str) -> Self {
        Self {
            name: self.name,
            default: self.default,
            domain: Some(domain),
            kind: self.kind,
            range: self.range,
            references: self.references,
            allow_empty: self.allow_empty,
        }
    }

    pub const fn reference(mut self, kind: ReferenceKind) -> Self {
        self.references = kind.slice();
        self
    }

    pub const fn allow_empty(mut self) -> Self {
        self.allow_empty = true;
        self
    }

    pub fn metadata(&self) -> FieldMetadata<'static> {
        FieldMetadata {
            name: self.name,
            kind: self.kind,
            range: self.range,
            domain: self.domain,
            references: self.references,
            allow_empty: self.allow_empty,
        }
    }
}

pub struct ComponentFields {
    spec: &'static ComponentSpec,
    what: String,
    fields: Fields,
    taken: Vec<&'static str>,
}

impl ComponentFields {
    pub fn of(
        value: Toml,
        what: impl Into<String>,
        spec: &'static ComponentSpec,
    ) -> Result<Self, String> {
        let what = what.into();
        let fields = Fields::of(value, what.as_str())?;
        Ok(Self {
            spec,
            what,
            fields,
            taken: Vec::new(),
        })
    }

    pub fn take(&mut self, name: &str) -> Result<Toml, String> {
        let field = self.spec.field(name).unwrap_or_else(|| {
            panic!(
                "the {} component spec holds no field {name}",
                self.spec.name,
            )
        });
        assert!(
            !self.taken.contains(&field.name),
            "the {} parser reads the field {name} twice",
            self.spec.name,
        );
        if let Some(value) = self.fields.take(name) {
            let value = self.validate_field(field, value)?;
            self.taken.push(field.name);
            return Ok(value);
        }
        match field.default {
            Some(default) => {
                let value = default.toml();
                let value = self.validate_field(field, value)?;
                self.taken.push(field.name);
                Ok(value)
            }
            None => Err(format!("{} holds no `{name}`", self.what)),
        }
    }

    fn validate_field(&self, field: &ComponentField, value: Toml) -> Result<Toml, String> {
        let field_what = format!("the {} of {}", field.name, self.what);
        crate::check_field_value(&field.metadata(), &value, self.spec.domains, &field_what)?;
        let Some(binding) = self.spec.object_binding(field.name) else {
            return Ok(value);
        };
        assert!(
            matches!(field.kind, FieldType::Objects(_)),
            "the {} component binds an object schema to the {} field, which is no objects field",
            self.spec.name,
            field.name,
        );
        let items = value.array_items(&field_what)?;
        let mut canonical = Vec::with_capacity(items.len());
        for (at, item) in items.into_iter().enumerate() {
            let item_what = format!("{} {at} of {}", field.name, self.what);
            let fields = crate::ObjectFields::of(binding.spec, item, &item_what)?;
            canonical.push(fields.canonical()?);
        }
        Ok(Toml::array(canonical))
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
                self.spec.name, field.name,
            );
        }
        self.fields.done()
    }
}

pub struct ObjectBinding {
    pub field: &'static str,
    pub name: &'static str,
    pub spec: &'static crate::object::ObjectSpec,
}

pub struct ComponentSpec {
    pub name: &'static str,
    pub required: bool,
    pub fields: &'static [ComponentField],
    pub domains: &'static [EnumDomain],
    pub objects: &'static [ObjectBinding],
    pub runtime_fields: &'static [RuntimeField],
    pub observed_fields: &'static [&'static str],
    pub observed_derived: &'static [FieldMetadata<'static>],
    pub observed_conditions: &'static [ObservedCondition],
    pub reach: Reach,
}

impl ComponentSpec {
    pub fn field(&self, field: &str) -> Option<&'static ComponentField> {
        self.fields.iter().find(|held| held.name == field)
    }

    pub fn object_binding(&self, field: &str) -> Option<&'static ObjectBinding> {
        self.objects.iter().find(|binding| binding.field == field)
    }

    pub fn field_metadata(&self, field: &ComponentField) -> FieldMetadata<'static> {
        field.metadata()
    }

    fn held(&self, field: &str, kind: FieldType) -> &'static ComponentField {
        let held = self
            .field(field)
            .unwrap_or_else(|| panic!("the {} component spec holds no field {field}", self.name));
        assert!(
            held.kind.same_kind(kind),
            "the {} field {field} is no {}",
            self.name,
            kind.name(),
        );
        held
    }

    pub fn check_number(&self, field: &str, value: f32, what: &str) -> Result<(), String> {
        let held = self.held(field, FieldType::Number);
        let range = held
            .range
            .unwrap_or_else(|| panic!("the {} field {field} declares no range", self.name));
        if range.contains(value) {
            Ok(())
        } else {
            Err(format!("{what} holds the {field} {value}"))
        }
    }

    pub fn check_vector(&self, field: &str, value: Vec3, what: &str) -> Result<(), String> {
        let held = self.held(field, FieldType::Vector(VectorSize::Three));
        assert_eq!(
            held.kind.dimension(),
            Some(3),
            "the {} field {field} holds three numbers",
            self.name,
        );
        let range = held
            .range
            .unwrap_or_else(|| panic!("the {} field {field} declares no range", self.name));
        let values = value.to_array();
        if values.iter().all(|value| range.contains(*value)) {
            Ok(())
        } else {
            Err(format!("{what} holds the {field} {value:?}"))
        }
    }

    pub fn check_numbers(&self, field: &str, values: &[f32], what: &str) -> Result<(), String> {
        let held = self.held(field, FieldType::Numbers(LengthRange::any()));
        let length = held
            .kind
            .length()
            .unwrap_or_else(|| panic!("the {} field {field} bounds no length", self.name));
        if !length.contains(values.len()) {
            return Err(format!(
                "{what} holds {} {field} values outside its bounds",
                values.len(),
            ));
        }
        let range = held
            .range
            .unwrap_or_else(|| panic!("the {} field {field} declares no range", self.name));
        if values.iter().all(|value| range.contains(*value)) {
            Ok(())
        } else {
            Err(format!("{what} holds the {field} {values:?}"))
        }
    }

    pub fn check_whole(&self, field: &str, value: u64, what: &str) -> Result<(), String> {
        let held = self.held(field, FieldType::Whole);
        let range = held
            .range
            .unwrap_or_else(|| panic!("the {} field {field} declares no range", self.name));
        if range.contains(value as f32) {
            Ok(())
        } else {
            Err(format!("{what} holds the {field} {value}"))
        }
    }

    pub fn whole(&self, field: &str, value: &Value, what: &str) -> Result<u16, String> {
        let held = self.held(field, FieldType::Whole);
        let range = held
            .range
            .unwrap_or_else(|| panic!("the {} field {field} declares no range", self.name));
        let number = crate::field::number(value, what)?;
        if number < 0.0 || number.fract() != 0.0 || !range.contains(number) {
            return Err(format!("{what} holds the {field} {number}"));
        }
        Ok(number as u16)
    }

    pub fn check(&self, scene: &Scene, authored: &Toml, what: &str) -> Result<(), String> {
        let fields = authored.clone().object_fields(what)?;
        for field in self.fields {
            let Some((_, value)) = fields.iter().find(|(name, _)| name == field.name) else {
                continue;
            };
            let field_what = format!("the {} of {what}", field.name);
            crate::check_field_references(
                scene,
                &field.metadata(),
                value,
                self.domains,
                &field_what,
            )?;
        }
        Ok(())
    }

    pub fn field_names(&self) -> Vec<&'static str> {
        self.fields.iter().map(|field| field.name).collect()
    }

    pub fn required_fields(&self) -> Vec<&'static str> {
        self.fields
            .iter()
            .filter(|field| field.default.is_none())
            .map(|field| field.name)
            .collect()
    }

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

    pub fn observed_field(&self, name: &str) -> Option<FieldMetadata<'static>> {
        if let Some(held) = self.field(name) {
            return Some(held.metadata());
        }
        if let Some(held) = self.runtime_fields.iter().find(|held| held.pattern == name) {
            return Some(held.metadata());
        }
        self.observed_derived
            .iter()
            .find(|held| held.name == name)
            .copied()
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

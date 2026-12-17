use crate::component::ReferenceKind;
use dome_toml::Toml;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VectorSize {
    Two,
    Three,
    Four,
}

impl VectorSize {
    pub const fn count(self) -> usize {
        match self {
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LengthRange {
    min: Option<usize>,
    max: Option<usize>,
    multiple: Option<usize>,
}

impl LengthRange {
    pub const fn any() -> Self {
        Self {
            min: None,
            max: None,
            multiple: None,
        }
    }

    pub const fn at_least(min: usize) -> Self {
        Self {
            min: Some(min),
            max: None,
            multiple: None,
        }
    }

    pub const fn at_most(max: usize) -> Self {
        Self {
            min: None,
            max: Some(max),
            multiple: None,
        }
    }

    pub const fn between(min: usize, max: usize) -> Self {
        assert!(min <= max, "a length range holds ordered bounds");
        Self {
            min: Some(min),
            max: Some(max),
            multiple: None,
        }
    }

    pub const fn multiple_of(mut self, step: usize) -> Self {
        assert!(step > 0, "a length range holds a positive multiple");
        self.multiple = Some(step);
        self
    }

    pub const fn min(self) -> Option<usize> {
        self.min
    }

    pub const fn max(self) -> Option<usize> {
        self.max
    }

    pub const fn multiple(self) -> Option<usize> {
        self.multiple
    }

    pub fn contains(self, length: usize) -> bool {
        if self.min.is_some_and(|min| length < min) {
            return false;
        }
        if self.max.is_some_and(|max| length > max) {
            return false;
        }
        if self
            .multiple
            .is_some_and(|step| !length.is_multiple_of(step))
        {
            return false;
        }
        true
    }

    pub fn check(self, length: usize, what: &str) -> Result<(), String> {
        if !self.contains(length) {
            return Err(format!("{what} holds {length} items outside its bounds"));
        }
        Ok(())
    }

    pub fn toml(self) -> Toml {
        let mut fields = Vec::new();
        if let Some(min) = self.min {
            fields.push(("min", Toml::from(min)));
        }
        if let Some(max) = self.max {
            fields.push(("max", Toml::from(max)));
        }
        if let Some(multiple) = self.multiple {
            fields.push(("multiple_of", Toml::from(multiple)));
        }
        Toml::object(fields)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldType {
    Number,
    Whole,
    Bool,
    Text,
    Vector(VectorSize),
    Numbers(LengthRange),
    Texts(LengthRange),
    Object,
    Objects(LengthRange),
    Map(&'static [FieldType]),
    Union(&'static [FieldType]),
    Value,
    Any,
}

impl FieldType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Whole => "whole",
            Self::Bool => "boolean",
            Self::Text => "text",
            Self::Vector(_) => "vector",
            Self::Numbers(_) => "numbers",
            Self::Texts(_) => "texts",
            Self::Object => "object",
            Self::Objects(_) => "objects",
            Self::Map(_) => "map",
            Self::Union(_) => "union",
            Self::Value => "value",
            Self::Any => "any",
        }
    }

    pub const fn dimension(self) -> Option<usize> {
        match self {
            Self::Vector(size) => Some(size.count()),
            _ => None,
        }
    }

    pub const fn length(self) -> Option<LengthRange> {
        match self {
            Self::Numbers(length) | Self::Texts(length) | Self::Objects(length) => Some(length),
            _ => None,
        }
    }

    pub const fn values(self) -> Option<&'static [FieldType]> {
        match self {
            Self::Map(values) => Some(values),
            _ => None,
        }
    }

    pub const fn union_values(self) -> Option<&'static [FieldType]> {
        match self {
            Self::Union(values) => Some(values),
            _ => None,
        }
    }

    pub fn same_kind(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    pub fn check_value(
        self,
        value: &Toml,
        range: Option<FieldRange>,
        what: &str,
    ) -> Result<(), String> {
        match self {
            Self::Number => {
                let number = read_number(value, range, what)?;
                check_range(range, number, what)
            }
            Self::Whole => {
                let number = value.clone().u64_value(what)?;
                if let Some(range) = range
                    && !range.contains(number as f32)
                {
                    return Err(format!("{what} holds {number}"));
                }
                Ok(())
            }
            Self::Bool => {
                value.clone().boolean_value(what)?;
                Ok(())
            }
            Self::Text => {
                value.clone().string_value(what)?;
                Ok(())
            }
            Self::Vector(size) => {
                let items = value.clone().array_items(what)?;
                if items.len() != size.count() {
                    return Err(format!(
                        "{what} holds {} numbers where a vector of {} stands",
                        items.len(),
                        size.count(),
                    ));
                }
                for item in items {
                    let number = read_number(&item, range, what)?;
                    check_range(range, number, what)?;
                }
                Ok(())
            }
            Self::Numbers(length) => {
                let items = value.clone().array_items(what)?;
                length.check(items.len(), what)?;
                for item in items {
                    let number = read_number(&item, range, what)?;
                    check_range(range, number, what)?;
                }
                Ok(())
            }
            Self::Texts(length) => {
                let items = value.clone().array_items(what)?;
                length.check(items.len(), what)?;
                for item in items {
                    item.string_value(what)?;
                }
                Ok(())
            }
            Self::Object => {
                value.clone().object_fields(what)?;
                Ok(())
            }
            Self::Objects(length) => {
                let items = value.clone().array_items(what)?;
                length.check(items.len(), what)?;
                for item in items {
                    item.object_fields(what)?;
                }
                Ok(())
            }
            Self::Map(values) => {
                for (name, held) in value.clone().object_fields(what)? {
                    let entry = format!("the {name} of {what}");
                    if !values
                        .iter()
                        .any(|kind| kind.check_value(&held, range, &entry).is_ok())
                    {
                        return Err(format!("{entry} matches no value kind of {what}",));
                    }
                }
                Ok(())
            }
            Self::Union(values) => {
                if values
                    .iter()
                    .any(|kind| kind.check_value(value, range, what).is_ok())
                {
                    Ok(())
                } else {
                    let kinds = values
                        .iter()
                        .map(|kind| kind.name())
                        .collect::<Vec<_>>()
                        .join(" or ");
                    Err(format!("{what} holds no value of {kinds}"))
                }
            }
            Self::Value => {
                crate::value::Value::parse(value.clone(), what)?;
                Ok(())
            }
            Self::Any => check_any(value, what),
        }
    }
}

fn check_any(value: &Toml, what: &str) -> Result<(), String> {
    if value.is_number() {
        value.clone().f32_value(what)?;
        return Ok(());
    }
    if value.is_boolean() || value.is_string() {
        return Ok(());
    }
    if value.is_array() {
        for item in value.clone().array_items(what)? {
            check_any(&item, what)?;
        }
        return Ok(());
    }
    if value.is_table() {
        for (_, item) in value.clone().object_fields(what)? {
            check_any(&item, what)?;
        }
        return Ok(());
    }
    Err(format!("{what} holds {}", value.kind()))
}

fn read_number(value: &Toml, range: Option<FieldRange>, what: &str) -> Result<f32, String> {
    match range {
        Some(range) if !range.finite => value.clone().f32_unbounded(what),
        _ => value.clone().f32_value(what),
    }
}

fn check_range(range: Option<FieldRange>, value: f32, what: &str) -> Result<(), String> {
    match range {
        Some(range) if !range.contains(value) => {
            Err(format!("{what} holds {value} outside its range"))
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FieldMetadata<'a> {
    pub name: &'a str,
    pub kind: FieldType,
    pub range: Option<FieldRange>,
    pub domain: Option<&'a str>,
    pub references: &'a [ReferenceKind],
    pub allow_empty: bool,
}

pub fn field_maps<'a>(
    fields: impl IntoIterator<Item = FieldMetadata<'a>>,
) -> Vec<(&'static str, Toml)> {
    let fields = fields.into_iter().collect::<Vec<_>>();
    let types = fields
        .iter()
        .map(|field| (field.name, Toml::string(field.kind.name())));
    let ranges = fields
        .iter()
        .filter_map(|field| field.range.map(|range| (field.name, range.toml())));
    let dimensions = fields.iter().filter_map(|field| {
        field
            .kind
            .dimension()
            .map(|dimension| (field.name, Toml::from(dimension)))
    });
    let lengths = fields.iter().filter_map(|field| {
        field
            .kind
            .length()
            .map(|length| (field.name, length.toml()))
    });
    let maps = fields.iter().filter_map(|field| {
        field.kind.values().map(|values| {
            let kinds = values
                .iter()
                .map(|kind| Toml::string(kind.name()))
                .collect();
            (field.name, Toml::array(kinds))
        })
    });
    let unions = fields.iter().filter_map(|field| {
        field.kind.union_values().map(|values| {
            let kinds = values
                .iter()
                .map(|kind| Toml::string(kind.name()))
                .collect();
            (field.name, Toml::array(kinds))
        })
    });
    let enums = fields.iter().filter_map(|field| {
        field
            .domain
            .map(|domain| (field.name, Toml::string(domain)))
    });
    let allow_empty = fields
        .iter()
        .filter(|field| field.allow_empty)
        .map(|field| (field.name, Toml::boolean(true)));
    let references = fields
        .iter()
        .filter(|field| !field.references.is_empty())
        .map(|field| {
            let kinds = field
                .references
                .iter()
                .map(|kind| Toml::string(kind.name()))
                .collect();
            (field.name, Toml::array(kinds))
        });
    vec![
        ("types", Toml::object(types)),
        ("ranges", Toml::object(ranges)),
        ("dimensions", Toml::object(dimensions)),
        ("lengths", Toml::object(lengths)),
        ("maps", Toml::object(maps)),
        ("unions", Toml::object(unions)),
        ("enums", Toml::object(enums)),
        ("allow_empty", Toml::object(allow_empty)),
        ("references", Toml::object(references)),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldRange {
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub min_exclusive: bool,
    pub max_exclusive: bool,
    pub finite: bool,
}

impl FieldRange {
    pub const fn finite() -> Self {
        Self {
            min: None,
            max: None,
            min_exclusive: false,
            max_exclusive: false,
            finite: true,
        }
    }

    pub const fn positive() -> Self {
        Self::greater_than(0.0)
    }

    pub const fn non_negative() -> Self {
        Self::at_least(0.0)
    }

    pub const fn unit() -> Self {
        Self::between(0.0, 1.0)
    }

    pub const fn at_least(min: f32) -> Self {
        Self {
            min: Some(min),
            max: None,
            min_exclusive: false,
            max_exclusive: false,
            finite: true,
        }
    }

    pub const fn greater_than(min: f32) -> Self {
        Self {
            min: Some(min),
            max: None,
            min_exclusive: true,
            max_exclusive: false,
            finite: true,
        }
    }

    pub const fn at_most(max: f32) -> Self {
        Self {
            min: None,
            max: Some(max),
            min_exclusive: false,
            max_exclusive: false,
            finite: true,
        }
    }

    pub const fn less_than(max: f32) -> Self {
        Self {
            min: None,
            max: Some(max),
            min_exclusive: false,
            max_exclusive: true,
            finite: true,
        }
    }

    pub const fn between(min: f32, max: f32) -> Self {
        Self {
            min: Some(min),
            max: Some(max),
            min_exclusive: false,
            max_exclusive: false,
            finite: true,
        }
    }

    pub const fn exclusive_between(min: f32, max: f32) -> Self {
        Self {
            min: Some(min),
            max: Some(max),
            min_exclusive: true,
            max_exclusive: true,
            finite: true,
        }
    }

    pub const fn with_max(mut self, max: f32) -> Self {
        self.max = Some(max);
        self.max_exclusive = false;
        self
    }

    pub const fn with_max_exclusive(mut self, max: f32) -> Self {
        self.max = Some(max);
        self.max_exclusive = true;
        self
    }

    pub const fn infinite_allowed(mut self) -> Self {
        self.finite = false;
        self
    }

    pub fn contains(self, value: f32) -> bool {
        if value.is_nan() || (self.finite && !value.is_finite()) {
            return false;
        }
        if let Some(min) = self.min {
            if self.min_exclusive {
                if value <= min {
                    return false;
                }
            } else if value < min {
                return false;
            }
        }
        if let Some(max) = self.max {
            if self.max_exclusive {
                if value >= max {
                    return false;
                }
            } else if value > max {
                return false;
            }
        }
        true
    }

    pub fn toml(self) -> Toml {
        let mut fields = Vec::new();
        if let Some(min) = self.min {
            fields.push(("min", Toml::from(min)));
            if self.min_exclusive {
                fields.push(("min_exclusive", Toml::boolean(true)));
            }
        }
        if let Some(max) = self.max {
            fields.push(("max", Toml::from(max)));
            if self.max_exclusive {
                fields.push(("max_exclusive", Toml::boolean(true)));
            }
        }
        fields.push(("finite", Toml::boolean(self.finite)));
        Toml::object(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_accept_their_bounds_and_reject_the_outside() {
        let positive = FieldRange::positive();
        assert!(positive.contains(0.5));
        assert!(!positive.contains(0.0));
        assert!(!positive.contains(f32::INFINITY));

        let unit = FieldRange::unit();
        assert!(unit.contains(0.0));
        assert!(unit.contains(1.0));
        assert!(!unit.contains(1.1));

        let distance = FieldRange::positive().infinite_allowed();
        assert!(distance.contains(f32::INFINITY));
        assert!(!distance.contains(f32::NEG_INFINITY));
        assert!(!distance.contains(f32::NAN));

        let bounded = FieldRange::greater_than(0.0).with_max(std::f32::consts::FRAC_PI_2);
        assert!(bounded.contains(0.2));
        assert!(!bounded.contains(0.0));
        assert!(bounded.contains(std::f32::consts::FRAC_PI_2));
        assert!(!bounded.contains(2.0));
    }

    #[test]
    fn length_ranges_bound_and_step_array_lengths() {
        assert!(LengthRange::any().contains(0));
        assert!(LengthRange::at_least(1).contains(3));
        assert!(!LengthRange::at_least(1).contains(0));
        assert!(LengthRange::at_most(4).contains(4));
        assert!(!LengthRange::at_most(4).contains(5));
        let triangles = LengthRange::at_least(3).multiple_of(3);
        assert!(triangles.contains(3));
        assert!(triangles.contains(6));
        assert!(!triangles.contains(4));
        assert!(!triangles.contains(0));
        let bounded = LengthRange::between(2, 4);
        assert!(bounded.contains(2));
        assert!(bounded.contains(4));
        assert!(!bounded.contains(1));
        assert!(!bounded.contains(5));
        let toml = triangles.toml();
        let fields = toml.object_fields("length").unwrap();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].1.clone().u64_value("min").unwrap(), 3);
        assert_eq!(fields[1].1.clone().u64_value("multiple_of").unwrap(), 3);
    }

    #[test]
    fn field_types_check_shapes_and_arity() {
        let unit = Some(FieldRange::unit());
        assert!(
            FieldType::Number
                .check_value(&Toml::from(0.5), unit, "x")
                .is_ok()
        );
        assert!(
            FieldType::Number
                .check_value(&Toml::from(2.0), unit, "x")
                .is_err()
        );
        assert!(
            FieldType::Whole
                .check_value(&Toml::whole(3), None, "x")
                .is_ok()
        );
        assert!(
            FieldType::Whole
                .check_value(&Toml::from(0.5), None, "x")
                .is_err()
        );
        assert!(
            FieldType::Bool
                .check_value(&Toml::boolean(true), None, "x")
                .is_ok()
        );
        assert!(
            FieldType::Text
                .check_value(&Toml::string("text"), None, "x")
                .is_ok()
        );
        let vector = Toml::array(vec![Toml::from(0.0), Toml::from(0.5), Toml::from(1.0)]);
        let kind = FieldType::Vector(VectorSize::Three);
        assert!(kind.check_value(&vector, unit, "x").is_ok());
        let outside = Toml::array(vec![Toml::from(0.0), Toml::from(0.5), Toml::from(2.0)]);
        assert!(kind.check_value(&outside, unit, "x").is_err());
        let pair = Toml::array(vec![Toml::from(0.0), Toml::from(0.5)]);
        assert!(kind.check_value(&pair, unit, "x").is_err());
        let pair_kind = FieldType::Vector(VectorSize::Two);
        assert!(pair_kind.check_value(&pair, unit, "x").is_ok());
        assert!(pair_kind.check_value(&vector, unit, "x").is_err());
        let numbers_kind = FieldType::Numbers(LengthRange::at_most(2));
        let three = Toml::array(vec![Toml::from(0.0), Toml::from(0.5), Toml::from(1.0)]);
        assert!(numbers_kind.check_value(&three, unit, "x").is_err());
        assert!(
            FieldType::Numbers(LengthRange::any())
                .check_value(&three, unit, "x")
                .is_ok()
        );
        let texts = Toml::array(vec![Toml::string("a"), Toml::string("b")]);
        assert!(
            FieldType::Texts(LengthRange::at_least(1))
                .check_value(&texts, None, "x")
                .is_ok()
        );
        assert!(
            FieldType::Texts(LengthRange::at_least(3))
                .check_value(&texts, None, "x")
                .is_err()
        );
        let object = Toml::object([("name", Toml::string("value"))]);
        assert!(FieldType::Object.check_value(&object, None, "x").is_ok());
        let objects = Toml::array(vec![object.clone(), object]);
        let objects_kind = FieldType::Objects(LengthRange::between(1, 4));
        assert!(objects_kind.check_value(&objects, None, "x").is_ok());
        assert!(
            FieldType::Objects(LengthRange::at_most(1))
                .check_value(&objects, None, "x")
                .is_err()
        );
        let kinds: &'static [FieldType] = &[FieldType::Number, FieldType::Bool];
        let union = FieldType::Union(kinds);
        assert_eq!(union.name(), "union");
        assert_eq!(union.union_values(), Some(kinds));
        assert!(union.check_value(&Toml::from(1.0), None, "x").is_ok());
        assert!(union.check_value(&Toml::boolean(true), None, "x").is_ok());
        assert!(union.check_value(&Toml::string("text"), None, "x").is_err());
        let metadata = FieldMetadata {
            name: "choice",
            kind: union,
            range: None,
            domain: None,
            references: &[],
            allow_empty: true,
        };
        let maps = field_maps([metadata]);
        let find = |key: &str| {
            maps.iter()
                .find(|(name, _)| *name == key)
                .unwrap_or_else(|| panic!("the field maps hold {key}"))
                .1
                .clone()
        };
        let unions = find("unions").object_fields("unions").unwrap();
        assert_eq!(unions.len(), 1);
        let allowed = unions[0]
            .1
            .clone()
            .array_items("union kinds")
            .unwrap()
            .into_iter()
            .map(|kind| kind.string_value("kind").unwrap())
            .collect::<Vec<_>>();
        assert_eq!(allowed, ["number", "boolean"]);
        let allow_empty = find("allow_empty").object_fields("allow empty").unwrap();
        assert!(
            allow_empty[0]
                .1
                .clone()
                .boolean_value("allow empty")
                .unwrap()
        );
    }
}

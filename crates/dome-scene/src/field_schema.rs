use dome_toml::Toml;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldType {
    Number,
    Whole,
    Bool,
    Text,
    Vector,
    Numbers,
    Texts,
    Object,
    Objects,
}

impl FieldType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Whole => "whole",
            Self::Bool => "boolean",
            Self::Text => "text",
            Self::Vector => "vector",
            Self::Numbers => "numbers",
            Self::Texts => "texts",
            Self::Object => "object",
            Self::Objects => "objects",
        }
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
            Self::Vector => {
                let items = value.clone().array_items(what)?;
                if !(2..=4).contains(&items.len()) {
                    return Err(format!(
                        "{what} holds {} numbers where a vector stands",
                        items.len()
                    ));
                }
                for item in items {
                    let number = read_number(&item, range, what)?;
                    check_range(range, number, what)?;
                }
                Ok(())
            }
            Self::Numbers => {
                for item in value.clone().array_items(what)? {
                    let number = read_number(&item, range, what)?;
                    check_range(range, number, what)?;
                }
                Ok(())
            }
            Self::Texts => {
                for item in value.clone().array_items(what)? {
                    item.string_value(what)?;
                }
                Ok(())
            }
            Self::Object => {
                value.clone().object_fields(what)?;
                Ok(())
            }
            Self::Objects => {
                for item in value.clone().array_items(what)? {
                    item.object_fields(what)?;
                }
                Ok(())
            }
        }
    }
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
    fn field_types_check_the_authored_values() {
        let range = Some(FieldRange::unit());
        assert!(
            FieldType::Number
                .check_value(&Toml::from(0.5), range, "x")
                .is_ok()
        );
        assert!(
            FieldType::Number
                .check_value(&Toml::from(2.0), range, "x")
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
        assert!(FieldType::Vector.check_value(&vector, range, "x").is_ok());
        let outside = Toml::array(vec![Toml::from(0.0), Toml::from(0.5), Toml::from(2.0)]);
        assert!(FieldType::Vector.check_value(&outside, range, "x").is_err());
        let texts = Toml::array(vec![Toml::string("a"), Toml::string("b")]);
        assert!(FieldType::Texts.check_value(&texts, None, "x").is_ok());
        let object = Toml::object([("name", Toml::string("value"))]);
        assert!(FieldType::Object.check_value(&object, None, "x").is_ok());
        let objects = Toml::array(vec![object]);
        assert!(FieldType::Objects.check_value(&objects, None, "x").is_ok());
    }
}

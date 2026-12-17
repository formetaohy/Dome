use dome_toml::Toml;
use std::collections::HashMap;

pub fn validate_observation(schema: &Toml, document: &Toml) -> Result<(), String> {
    let schema_fields = schema
        .clone()
        .object_fields("the schema")
        .map_err(|error| format!("the observation schema holds no fields: {error}"))?;
    let observe = schema_fields
        .iter()
        .find(|(name, _)| name == "observe")
        .ok_or_else(|| String::from("the schema holds no observe section"))?
        .1
        .clone()
        .object_fields("the observe schema")?;
    let context = Context::parse(&schema_fields, &observe)?;
    context.validate_document(document)
}

#[derive(Clone, Debug, Default)]
struct FieldMeta {
    kind: String,
    range: Option<Range>,
    dimension: Option<usize>,
    length: Option<Length>,
    map_kinds: Vec<String>,
    union_kinds: Vec<String>,
    domain: Option<String>,
    allow_empty: bool,
    references: Vec<String>,
    bindings: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
struct Range {
    min: Option<f32>,
    max: Option<f32>,
    min_exclusive: bool,
    max_exclusive: bool,
    finite: bool,
}

impl Range {
    fn contains(self, value: f32) -> bool {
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
}

#[derive(Clone, Copy, Debug)]
struct Length {
    min: usize,
    max: Option<usize>,
    multiple: Option<usize>,
}

impl Length {
    fn check(self, count: usize, what: &str) -> Result<(), String> {
        if count < self.min || self.max.is_some_and(|max| count > max) {
            return Err(format!("{what} holds {count} items outside its bounds"));
        }
        if self
            .multiple
            .is_some_and(|step| !count.is_multiple_of(step))
        {
            return Err(format!("{what} holds {count} items outside its bounds"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct ObjectSchema {
    fields: Vec<String>,
    required: Vec<String>,
    components: Vec<String>,
    meta: HashMap<String, FieldMeta>,
}

#[derive(Clone, Debug)]
struct BranchSchema {
    fields: Vec<String>,
    meta: HashMap<String, FieldMeta>,
}

#[derive(Clone, Debug)]
struct ConditionSchema {
    field: String,
    branches: HashMap<String, BranchSchema>,
}

#[derive(Clone, Debug)]
struct ComponentSchema {
    observed_fields: Vec<String>,
    meta: HashMap<String, FieldMeta>,
    conditions: Vec<ConditionSchema>,
}

struct Context {
    format: String,
    fields: HashMap<String, FieldMeta>,
    required: Vec<String>,
    objects: HashMap<String, ObjectSchema>,
    components: HashMap<String, ComponentSchema>,
    enums: HashMap<String, Vec<String>>,
}

impl Context {
    fn parse(schema_fields: &[(String, Toml)], observe: &[(String, Toml)]) -> Result<Self, String> {
        let format = find(observe, "format")
            .ok_or_else(|| String::from("the observe schema holds no format"))?
            .clone()
            .string_value("the observe format")?;
        let declared = strings(observe, "fields")?;
        let required = strings(observe, "required_fields")?;
        let fields = read_maps(observe, "")?;
        for name in &declared {
            let Some(meta) = fields.get(name) else {
                return Err(format!("the observe schema holds no type for {name}"));
            };
            if meta.kind.is_empty() {
                return Err(format!("the observe schema holds no type for {name}"));
            }
        }
        let objects = parse_objects(schema_fields)?;
        let components = parse_components(schema_fields)?;
        let enums = parse_enums(schema_fields)?;
        Ok(Self {
            format,
            fields,
            required,
            objects,
            components,
            enums,
        })
    }

    fn validate_document(&self, document: &Toml) -> Result<(), String> {
        let fields = document.clone().object_fields("the observation")?;
        for name in &self.required {
            if !fields.iter().any(|(key, _)| key == name) {
                return Err(format!("the observation holds no required field {name}"));
            }
        }
        for (name, value) in &fields {
            let Some(meta) = self.fields.get(name) else {
                return Err(format!("the observation holds the unknown field {name}"));
            };
            if name == "format" {
                let actual = value
                    .clone()
                    .string_value("the format of the observation")?;
                if actual != self.format {
                    return Err(format!(
                        "the observation holds the format {actual} where {} belongs",
                        self.format,
                    ));
                }
            }
            self.check_field(meta, value, &format!("the observation field {name}"))?;
        }
        Ok(())
    }

    fn check_field(&self, meta: &FieldMeta, value: &Toml, what: &str) -> Result<(), String> {
        match meta.kind.as_str() {
            "number" => {
                let number = read_number(value, meta, what)?;
                self.check_range(meta.range, number, what)
            }
            "whole" => {
                let number = value.clone().u64_value(what)?;
                if let Some(range) = meta.range
                    && !range.contains(number as f32)
                {
                    return Err(format!("{what} holds {number} outside its range"));
                }
                Ok(())
            }
            "boolean" => {
                value.clone().boolean_value(what)?;
                Ok(())
            }
            "text" => {
                let text = value.clone().string_value(what)?;
                self.check_text(meta, &text, what)
            }
            "vector" => {
                let items = value.clone().array_items(what)?;
                let dimension = meta.dimension.unwrap_or(items.len());
                if items.len() != dimension {
                    return Err(format!(
                        "{what} holds {} items where a vector holds {dimension}",
                        items.len()
                    ));
                }
                for item in items {
                    let number = read_number(&item, meta, what)?;
                    self.check_range(meta.range, number, what)?;
                }
                Ok(())
            }
            "numbers" => {
                let items = value.clone().array_items(what)?;
                self.check_length(meta.length, items.len(), what)?;
                for item in items {
                    let number = read_number(&item, meta, what)?;
                    self.check_range(meta.range, number, what)?;
                }
                Ok(())
            }
            "texts" => {
                let items = value.clone().array_items(what)?;
                self.check_length(meta.length, items.len(), what)?;
                for item in items {
                    let text = item.string_value(what)?;
                    self.check_text(meta, &text, what)?;
                }
                Ok(())
            }
            "object" => {
                value.clone().object_fields(what)?;
                self.check_object(meta, value, what)
            }
            "objects" => {
                let items = value.clone().array_items(what)?;
                self.check_length(meta.length, items.len(), what)?;
                for item in items {
                    item.clone().object_fields(what)?;
                    self.check_object(meta, &item, what)?;
                }
                Ok(())
            }
            "map" => {
                for (name, held) in value.clone().object_fields(what)? {
                    let entry = format!("the {name} of {what}");
                    if meta.map_kinds.is_empty() {
                        return Err(format!("{what} holds no map metadata"));
                    }
                    let mut valid = false;
                    let mut first_error = None;
                    for kind in &meta.map_kinds {
                        let mut held_meta = meta.clone();
                        held_meta.kind = kind.clone();
                        match self.check_field(&held_meta, &held, &entry) {
                            Ok(()) => {
                                valid = true;
                                break;
                            }
                            Err(error) => {
                                if first_error.is_none() {
                                    first_error = Some(error);
                                }
                            }
                        }
                    }
                    if !valid {
                        return Err(format!(
                            "{entry} matches no kind of {what}: {}",
                            first_error.unwrap_or_default(),
                        ));
                    }
                }
                Ok(())
            }
            "union" => {
                if meta.union_kinds.is_empty() {
                    return Err(format!("{what} holds no union metadata"));
                }
                for kind in &meta.union_kinds {
                    let mut held = meta.clone();
                    held.kind = kind.clone();
                    if self.check_field(&held, value, what).is_ok() {
                        return Ok(());
                    }
                }
                Err(format!("{what} matches no kind of its union"))
            }
            "value" => dome_scene::Value::parse(value.clone(), what).map(|_| ()),
            "any" => check_any(value, what),
            other => Err(format!("{what} holds the unknown kind {other}")),
        }
    }

    fn check_text(&self, meta: &FieldMeta, text: &str, what: &str) -> Result<(), String> {
        if !meta.allow_empty && text.trim().is_empty() {
            return Err(format!("{what} holds no text"));
        }
        if let Some(domain) = &meta.domain {
            let values = self
                .enums
                .get(domain)
                .ok_or_else(|| format!("the schema declares no enum domain {domain}"))?;
            if !(meta.allow_empty && text.is_empty()) && !values.iter().any(|held| held == text) {
                return Err(format!("{what} holds {text}, which is no {domain}"));
            }
        }
        if !meta.references.is_empty() {
            if text.is_empty() {
                if !meta.allow_empty {
                    return Err(format!("{what} holds no reference id"));
                }
            } else if !dome_scene::valid_id(text) {
                return Err(format!("{what} holds the reference id {text}"));
            }
        }
        Ok(())
    }

    fn check_range(&self, range: Option<Range>, number: f32, what: &str) -> Result<(), String> {
        match range {
            Some(range) if !range.contains(number) => {
                Err(format!("{what} holds {number} outside its range"))
            }
            None if !number.is_finite() => Err(format!("{what} holds {number} outside its range")),
            _ => Ok(()),
        }
    }

    fn check_length(&self, length: Option<Length>, count: usize, what: &str) -> Result<(), String> {
        match length {
            Some(length) => length.check(count, what),
            None => Ok(()),
        }
    }

    fn check_object(&self, meta: &FieldMeta, value: &Toml, what: &str) -> Result<(), String> {
        if meta.bindings.is_empty() {
            return Err(format!("{what} binds no object"));
        }
        let mut last = None;
        for name in &meta.bindings {
            let Some(object) = self.objects.get(name) else {
                return Err(format!(
                    "the schema declares no object {name} bound to {what}"
                ));
            };
            match self.validate_object(object, value, what) {
                Ok(()) => return Ok(()),
                Err(error) => last = Some(error),
            }
        }
        Err(last.unwrap_or_else(|| format!("{what} matches no bound object")))
    }

    fn validate_object(
        &self,
        object: &ObjectSchema,
        value: &Toml,
        what: &str,
    ) -> Result<(), String> {
        let fields = value.clone().object_fields(what)?;
        for required in &object.required {
            if !fields.iter().any(|(name, _)| name == required) {
                return Err(format!("{what} holds no required field {required}"));
            }
        }
        for (name, held) in &fields {
            let field_what = format!("the {name} of {what}");
            if object.fields.iter().any(|listed| listed == name) {
                let meta = object
                    .meta
                    .get(name)
                    .ok_or_else(|| format!("the schema types no field {name} of {what}"))?;
                self.check_field(meta, held, &field_what)?;
            } else if object.components.iter().any(|listed| listed == name) {
                let component = self.components.get(name).ok_or_else(|| {
                    format!("the schema describes no component {name} observed by {what}")
                })?;
                self.validate_component(component, held, &field_what)?;
            } else {
                return Err(format!("{what} holds the unknown field {name}"));
            }
        }
        Ok(())
    }

    fn validate_component(
        &self,
        component: &ComponentSchema,
        value: &Toml,
        what: &str,
    ) -> Result<(), String> {
        let fields = value.clone().object_fields(what)?;
        let mut branch_fields = Vec::new();
        let mut branch_meta: HashMap<String, FieldMeta> = HashMap::new();
        for condition in &component.conditions {
            let Some((_, held)) = fields.iter().find(|(name, _)| name == &condition.field) else {
                return Err(format!("{what} holds no {} field", condition.field));
            };
            if let Some(meta) = component.meta.get(&condition.field) {
                self.check_field(meta, held, &format!("the {} of {what}", condition.field))?;
            }
            let selected = held.clone().string_value(&condition.field)?;
            let Some(branch) = condition.branches.get(&selected) else {
                return Err(format!(
                    "the {} of {what} holds {selected}, which matches no observed branch",
                    condition.field,
                ));
            };
            for name in &branch.fields {
                if !branch_fields.contains(name) {
                    branch_fields.push(name.clone());
                }
            }
            for (name, meta) in &branch.meta {
                if branch.fields.contains(name) {
                    branch_meta.insert(name.clone(), meta.clone());
                }
            }
        }
        let mut required = component.observed_fields.clone();
        for name in branch_fields {
            if !required.contains(&name) {
                required.push(name);
            }
        }
        for name in &required {
            if !fields.iter().any(|(key, _)| key == name) {
                return Err(format!("{what} holds no required field {name}"));
            }
        }
        for (name, held) in &fields {
            let field_what = format!("the {name} of {what}");
            if let Some(meta) = component.meta.get(name) {
                self.check_field(meta, held, &field_what)?;
            } else if let Some(meta) = branch_meta.get(name) {
                self.check_field(meta, held, &field_what)?;
            } else {
                return Err(format!("{what} holds the unknown field {name}"));
            }
        }
        Ok(())
    }
}

fn read_number(value: &Toml, meta: &FieldMeta, what: &str) -> Result<f32, String> {
    match meta.range {
        Some(range) if !range.finite => value.clone().f32_unbounded(what),
        _ => value.clone().f32_value(what),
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

fn find<'a>(fields: &'a [(String, Toml)], name: &str) -> Option<&'a Toml> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

fn strings(fields: &[(String, Toml)], key: &str) -> Result<Vec<String>, String> {
    let value = find(fields, key)
        .ok_or_else(|| format!("the schema holds no {key}"))?
        .clone()
        .array_items(key)?;
    value
        .into_iter()
        .map(|item| item.string_value(key))
        .collect()
}

fn optional_strings(fields: &[(String, Toml)], key: &str) -> Result<Vec<String>, String> {
    let Some(value) = find(fields, key) else {
        return Ok(Vec::new());
    };
    value
        .clone()
        .array_items(key)?
        .into_iter()
        .map(|item| item.string_value(key))
        .collect()
}

fn map_entries(fields: &[(String, Toml)], key: &str) -> Result<Vec<(String, Toml)>, String> {
    let Some(value) = find(fields, key) else {
        return Ok(Vec::new());
    };
    value.clone().object_fields(key)
}

fn read_maps(
    fields: &[(String, Toml)],
    prefix: &str,
) -> Result<HashMap<String, FieldMeta>, String> {
    let mut out: HashMap<String, FieldMeta> = HashMap::new();
    for (name, kind) in map_entries(fields, &format!("{prefix}types"))? {
        out.entry(name).or_default().kind = kind.string_value("a type")?;
    }
    for (name, value) in map_entries(fields, &format!("{prefix}ranges"))? {
        out.entry(name).or_default().range = Some(parse_range(&value)?);
    }
    for (name, value) in map_entries(fields, &format!("{prefix}dimensions"))? {
        let dimension = value.u64_value("a dimension")?;
        let dimension = usize::try_from(dimension)
            .map_err(|_| String::from("a dimension outruns this machine"))?;
        out.entry(name).or_default().dimension = Some(dimension);
    }
    for (name, value) in map_entries(fields, &format!("{prefix}lengths"))? {
        out.entry(name).or_default().length = Some(parse_length(&value)?);
    }
    for (name, value) in map_entries(fields, &format!("{prefix}maps"))? {
        let kinds = value
            .array_items("map kinds")?
            .into_iter()
            .map(|kind| kind.string_value("a map kind"))
            .collect::<Result<Vec<_>, String>>()?;
        out.entry(name).or_default().map_kinds = kinds;
    }
    for (name, value) in map_entries(fields, &format!("{prefix}unions"))? {
        let kinds = value
            .array_items("union kinds")?
            .into_iter()
            .map(|kind| kind.string_value("a union kind"))
            .collect::<Result<Vec<_>, String>>()?;
        out.entry(name).or_default().union_kinds = kinds;
    }
    for (name, value) in map_entries(fields, &format!("{prefix}enums"))? {
        out.entry(name).or_default().domain = Some(value.string_value("an enum domain")?);
    }
    for (name, value) in map_entries(fields, &format!("{prefix}allow_empty"))? {
        out.entry(name).or_default().allow_empty = value.boolean_value("allow empty")?;
    }
    for (name, value) in map_entries(fields, &format!("{prefix}references"))? {
        let references = value
            .array_items("references")?
            .into_iter()
            .map(|kind| kind.string_value("a reference kind"))
            .collect::<Result<Vec<_>, String>>()?;
        out.entry(name).or_default().references = references;
    }
    for (name, value) in map_entries(fields, &format!("{prefix}bindings"))? {
        let bindings = value
            .array_items("bindings")?
            .into_iter()
            .map(|object| object.string_value("a binding"))
            .collect::<Result<Vec<_>, String>>()?;
        out.entry(name).or_default().bindings = bindings;
    }
    Ok(out)
}

fn parse_range(value: &Toml) -> Result<Range, String> {
    let fields = value.clone().object_fields("a range")?;
    let number = |name: &str| -> Result<Option<f32>, String> {
        find(&fields, name)
            .map(|held| held.clone().f32_value(name))
            .transpose()
    };
    let flag = |name: &str| -> Result<bool, String> {
        find(&fields, name)
            .map(|held| held.clone().boolean_value(name))
            .transpose()
            .map(|held| held.unwrap_or(false))
    };
    let finite = match find(&fields, "finite") {
        Some(held) => held.clone().boolean_value("finite")?,
        None => true,
    };
    Ok(Range {
        min: number("min")?,
        max: number("max")?,
        min_exclusive: flag("min_exclusive")?,
        max_exclusive: flag("max_exclusive")?,
        finite,
    })
}

fn parse_length(value: &Toml) -> Result<Length, String> {
    let fields = value.clone().object_fields("a length")?;
    let min = match find(&fields, "min") {
        Some(held) => held
            .clone()
            .usize_value("min")
            .map_err(|error| format!("the schema length {error}"))?,
        None => 0,
    };
    let max = find(&fields, "max")
        .map(|held| held.clone().usize_value("max"))
        .transpose()?;
    let multiple = find(&fields, "multiple_of")
        .map(|held| held.clone().usize_value("multiple_of"))
        .transpose()?;
    Ok(Length { min, max, multiple })
}

fn array_entries(fields: &[(String, Toml)], key: &str) -> Result<Vec<Toml>, String> {
    let Some(value) = find(fields, key) else {
        return Ok(Vec::new());
    };
    value.clone().array_items(key)
}

fn parse_objects(schema: &[(String, Toml)]) -> Result<HashMap<String, ObjectSchema>, String> {
    let mut objects = HashMap::new();
    for entry in array_entries(schema, "objects")? {
        let fields = entry.clone().object_fields("an object")?;
        let object_name = find(&fields, "name")
            .ok_or_else(|| String::from("the schema holds an object without a name"))?
            .clone()
            .string_value("an object name")?;
        let listed = optional_strings(&fields, "fields")?;
        let required = optional_strings(&fields, "required_fields")?;
        let components = optional_strings(&fields, "component_fields")?;
        let meta = read_maps(&fields, "")?;
        for field in &listed {
            let Some(held) = meta.get(field) else {
                return Err(format!(
                    "the schema types no field {field} of the object {object_name}"
                ));
            };
            if held.kind.is_empty() {
                return Err(format!(
                    "the schema types no field {field} of the object {object_name}"
                ));
            }
        }
        objects.insert(
            object_name,
            ObjectSchema {
                fields: listed,
                required,
                components,
                meta,
            },
        );
    }
    Ok(objects)
}

fn parse_components(schema: &[(String, Toml)]) -> Result<HashMap<String, ComponentSchema>, String> {
    let mut components = HashMap::new();
    for entry in array_entries(schema, "components")? {
        let fields = entry.clone().object_fields("a component")?;
        let name = find(&fields, "name")
            .ok_or_else(|| String::from("the schema holds a component without a name"))?
            .clone()
            .string_value("a component name")?;
        let observed_fields = optional_strings(&fields, "observed_fields")?;
        let meta = read_maps(&fields, "observed_")?;
        for field in &observed_fields {
            let Some(held) = meta.get(field) else {
                return Err(format!(
                    "the schema observes no field {field} of the component {name}"
                ));
            };
            if held.kind.is_empty() {
                return Err(format!(
                    "the schema observes no field {field} of the component {name}"
                ));
            }
        }
        let mut conditions = Vec::new();
        if let Some(held) = find(&fields, "observed_conditions") {
            for (condition, branches) in held.clone().object_fields("observed conditions")? {
                let mut parsed = HashMap::new();
                for (value, branch) in branches.object_fields("observed branches")? {
                    let branch_fields = branch.clone().object_fields("an observed branch")?;
                    let listed = optional_strings(&branch_fields, "fields")?;
                    let branch_meta = read_maps(&branch_fields, "")?;
                    for field in &listed {
                        let Some(held) = branch_meta.get(field) else {
                            return Err(format!(
                                "the schema observes no branch field {field} of the condition {condition}"
                            ));
                        };
                        if held.kind.is_empty() {
                            return Err(format!(
                                "the schema observes no branch field {field} of the condition {condition}"
                            ));
                        }
                    }
                    parsed.insert(
                        value,
                        BranchSchema {
                            fields: listed,
                            meta: branch_meta,
                        },
                    );
                }
                conditions.push(ConditionSchema {
                    field: condition,
                    branches: parsed,
                });
            }
        }
        components.insert(
            name,
            ComponentSchema {
                observed_fields,
                meta,
                conditions,
            },
        );
    }
    Ok(components)
}

fn parse_enums(schema: &[(String, Toml)]) -> Result<HashMap<String, Vec<String>>, String> {
    let mut enums = HashMap::new();
    for (domain, values) in map_entries(schema, "enums")? {
        let values = values
            .array_items("enum values")?
            .into_iter()
            .map(|value| value.string_value("an enum value"))
            .collect::<Result<Vec<_>, String>>()?;
        enums.insert(domain, values);
    }
    Ok(enums)
}

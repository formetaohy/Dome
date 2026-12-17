use crate::entity::Entity;
use crate::state::StateHasher;
use dome_math::Vec3;
use std::sync::Arc;

const VACANT: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Bool,
    Int,
    Float,
    Text,
    Vector,
    Entity,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
            Self::Float => "float",
            Self::Text => "string",
            Self::Vector => "vec3",
            Self::Entity => "entity",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Scalar(Kind),
    List(Box<Type>),
    Optional(Box<Type>),
    Struct {
        name: Arc<str>,
        fields: Vec<Type>,
    },
    Enum {
        name: Arc<str>,
        variants: Vec<Arc<str>>,
    },
}

impl Type {
    pub fn describe(&self) -> String {
        match self {
            Self::Scalar(kind) => String::from(kind.name()),
            Self::List(element) => format!("list<{}>", element.describe()),
            Self::Optional(inner) => format!("{}?", inner.describe()),
            Self::Struct { name, .. } => String::from(name.as_ref()),
            Self::Enum { name, .. } => String::from(name.as_ref()),
        }
    }

    fn feed_state(&self, state: &mut StateHasher) {
        match self {
            Self::Scalar(kind) => {
                state.feed_u32(0);
                state.feed_u32(match kind {
                    Kind::Bool => 0,
                    Kind::Int => 1,
                    Kind::Float => 2,
                    Kind::Text => 3,
                    Kind::Vector => 4,
                    Kind::Entity => 5,
                });
            }
            Self::List(element) => {
                state.feed_u32(1);
                element.feed_state(state);
            }
            Self::Optional(inner) => {
                state.feed_u32(2);
                inner.feed_state(state);
            }
            Self::Struct { name, fields } => {
                state.feed_u32(3);
                state.feed_text(name);
                state.feed_u64(fields.len() as u64);
                for field in fields {
                    field.feed_state(state);
                }
            }
            Self::Enum { name, variants } => {
                state.feed_u32(4);
                state.feed_text(name);
                state.feed_u64(variants.len() as u64);
                for variant in variants {
                    state.feed_text(variant);
                }
            }
        }
    }
}

impl From<Kind> for Type {
    fn from(kind: Kind) -> Self {
        Self::Scalar(kind)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Arc<str>),
    Vector(Vec3),
    Entity(Entity),
    List(Vec<Value>),
    Optional(Option<Box<Value>>),
    Struct { name: Arc<str>, fields: Vec<Value> },
    Enum { name: Arc<str>, variant: Arc<str> },
}

impl Value {
    fn feed_state(&self, state: &mut StateHasher) {
        match self {
            Self::Bool(value) => {
                state.feed_u32(0);
                state.feed_bool(*value);
            }
            Self::Int(value) => {
                state.feed_u32(1);
                state.feed_u64(*value as u64);
            }
            Self::Float(value) => {
                state.feed_u32(2);
                state.feed_f32(*value as f32);
            }
            Self::Text(value) => {
                state.feed_u32(3);
                state.feed_text(value);
            }
            Self::Vector(value) => {
                state.feed_u32(4);
                state.feed_vec3(*value);
            }
            Self::Entity(value) => {
                state.feed_u32(5);
                state.feed_entity(*value);
            }
            Self::List(items) => {
                state.feed_u32(6);
                state.feed_u64(items.len() as u64);
                for item in items {
                    item.feed_state(state);
                }
            }
            Self::Optional(None) => state.feed_u32(7),
            Self::Optional(Some(item)) => {
                state.feed_u32(8);
                item.feed_state(state);
            }
            Self::Struct { name, fields } => {
                state.feed_u32(9);
                state.feed_text(name);
                state.feed_u64(fields.len() as u64);
                for field in fields {
                    field.feed_state(state);
                }
            }
            Self::Enum { name, variant } => {
                state.feed_u32(10);
                state.feed_text(name);
                state.feed_text(variant);
            }
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Bool(held) => held.to_string(),
            Self::Int(held) => held.to_string(),
            Self::Float(held) => held.to_string(),
            Self::Text(held) => held.to_string(),
            Self::Vector(held) => format!("({}, {}, {})", held.x, held.y, held.z),
            Self::Entity(held) => format!(
                "entity {} of generation {}",
                held.index(),
                held.generation()
            ),
            Self::List(items) => items
                .iter()
                .map(Self::describe)
                .collect::<Vec<_>>()
                .join(", "),
            Self::Optional(None) => String::from("none"),
            Self::Optional(Some(item)) => item.describe(),
            Self::Struct { name, fields } => format!(
                "{name} {{ {} }}",
                fields
                    .iter()
                    .map(Self::describe)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Enum { name, variant } => format!("{name}.{variant}"),
        }
    }

    pub fn holds(&self, ty: &Type) -> bool {
        match (self, ty) {
            (Self::Bool(_), Type::Scalar(Kind::Bool))
            | (Self::Int(_), Type::Scalar(Kind::Int))
            | (Self::Float(_), Type::Scalar(Kind::Float))
            | (Self::Text(_), Type::Scalar(Kind::Text))
            | (Self::Vector(_), Type::Scalar(Kind::Vector))
            | (Self::Entity(_), Type::Scalar(Kind::Entity)) => true,
            (Self::List(items), Type::List(element)) => {
                items.iter().all(|item| item.holds(element))
            }
            (Self::Optional(None), Type::Optional(_)) => true,
            (Self::Optional(Some(item)), Type::Optional(inner)) => item.holds(inner),
            (
                Self::Struct { name, fields },
                Type::Struct {
                    name: expected_name,
                    fields: expected,
                },
            ) => {
                name == expected_name
                    && fields.len() == expected.len()
                    && fields
                        .iter()
                        .zip(expected)
                        .all(|(field, ty)| field.holds(ty))
            }
            (
                Self::Enum { name, variant },
                Type::Enum {
                    name: expected_name,
                    variants,
                },
            ) => {
                name == expected_name
                    && variants
                        .iter()
                        .any(|expected| expected.as_ref() == variant.as_ref())
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    name: String,
    fields: Vec<Type>,
}

impl Layout {
    pub fn new(name: impl Into<String>, fields: Vec<Type>) -> Self {
        let name = name.into();
        assert!(
            !name.is_empty(),
            "a dynamic component holds a name to be declared by",
        );
        Self { name, fields }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn fields(&self) -> &[Type] {
        &self.fields
    }
}

pub struct DynamicColumn {
    layout: Layout,
    entities: Vec<Entity>,
    slots: Vec<u32>,
    values: Vec<Value>,
}

impl DynamicColumn {
    fn new(layout: Layout) -> Self {
        Self {
            layout,
            entities: Vec::new(),
            slots: Vec::new(),
            values: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities.iter().copied()
    }

    pub fn row(&self, entity: Entity) -> Option<u32> {
        self.dense(entity).map(|row| row as u32)
    }

    pub fn read(&self, row: u32, field: u16) -> &Value {
        assert!(
            (row as usize) < self.entities.len() && (field as usize) < self.width(),
            "the {} component holds no field {field} of row {row}",
            self.layout.name(),
        );
        &self.values[row as usize * self.width() + field as usize]
    }

    pub fn read_entity(&self, entity: Entity, field: u16) -> Option<&Value> {
        let row = self.row(entity)?;
        Some(self.read(row, field))
    }

    pub fn write(&mut self, row: u32, field: u16, value: Value) {
        assert!(
            (row as usize) < self.entities.len(),
            "the {} component holds no row {row}",
            self.layout.name(),
        );
        self.check(field, &value);
        let width = self.width();
        self.values[row as usize * width + field as usize] = value;
    }

    pub fn insert(&mut self, entity: Entity, values: &[Value]) {
        assert_eq!(
            values.len(),
            self.width(),
            "the {} component holds {} and {} stand here",
            self.layout.name(),
            self.width(),
            values.len(),
        );
        for (field, value) in values.iter().enumerate() {
            self.check(field as u16, value);
        }
        match self.dense(entity) {
            Some(row) => {
                let width = self.width();
                let at = row * width;
                self.values[at..at + width].clone_from_slice(values);
            }
            None => {
                let row = self.entities.len();
                let slot = entity.index() as usize;
                if self.slots.len() <= slot {
                    self.slots.resize(slot + 1, VACANT);
                }
                self.slots[slot] = row as u32;
                self.entities.push(entity);
                self.values.extend_from_slice(values);
            }
        }
    }

    pub fn remove(&mut self, entity: Entity) -> bool {
        let Some(row) = self.dense(entity) else {
            return false;
        };
        self.swap_remove(row);
        true
    }

    fn swap_remove(&mut self, row: usize) {
        let width = self.width();
        let last = self.entities.len() - 1;
        let removed = self.entities.swap_remove(row);
        self.slots[removed.index() as usize] = VACANT;
        if let Some(moved) = self.entities.get(row) {
            self.slots[moved.index() as usize] = row as u32;
        }
        if row != last {
            for field in 0..width {
                self.values.swap(row * width + field, last * width + field);
            }
        }
        self.values.truncate(last * width);
    }

    fn dense(&self, entity: Entity) -> Option<usize> {
        let row = *self.slots.get(entity.index() as usize)?;
        if row == VACANT {
            return None;
        }
        let row = row as usize;
        (self.entities.get(row) == Some(&entity)).then_some(row)
    }

    fn width(&self) -> usize {
        self.layout.fields.len()
    }

    fn check(&self, field: u16, value: &Value) {
        let ty = self.layout.fields.get(field as usize).unwrap_or_else(|| {
            panic!(
                "the {} component holds no field {field}",
                self.layout.name(),
            )
        });
        assert!(
            value.holds(ty),
            "the {} component holds {} at field {field} where {} belongs",
            self.layout.name(),
            value.describe(),
            ty.describe(),
        );
    }
}

#[derive(Default)]
pub struct Dynamic {
    columns: Vec<DynamicColumn>,
}

impl Dynamic {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self, layout: &[Layout]) -> Dynamic {
        let columns = layout
            .iter()
            .cloned()
            .map(DynamicColumn::new)
            .collect::<Vec<_>>();
        std::mem::replace(self, Self { columns })
    }

    pub fn with_layout(layout: &[Layout]) -> Self {
        Self {
            columns: layout.iter().cloned().map(DynamicColumn::new).collect(),
        }
    }

    pub fn restore(&mut self, held: Dynamic, layout: &[Layout]) {
        assert_eq!(
            self.columns.len(),
            layout.len(),
            "a restored store keeps the components its layout declares",
        );
        for (at, (held, layout)) in held.columns.into_iter().zip(layout).enumerate() {
            if held.layout == *layout {
                self.columns[at] = held;
            }
        }
    }

    pub fn column(&self, component: u16) -> &DynamicColumn {
        self.columns
            .get(component as usize)
            .unwrap_or_else(|| self.absent(component))
    }

    pub fn column_mut(&mut self, component: u16) -> &mut DynamicColumn {
        let len = self.columns.len();
        self.columns.get_mut(component as usize).unwrap_or_else(|| {
            panic!(
                "the world holds {len} dynamic components and {} is walked",
                component,
            )
        })
    }

    pub fn entities(&self, component: u16) -> impl Iterator<Item = Entity> + '_ {
        self.column(component).entities()
    }

    pub fn row(&self, component: u16, entity: Entity) -> Option<u32> {
        self.column(component).row(entity)
    }

    pub fn read(&self, row: u32, component: u16, field: u16) -> &Value {
        self.column(component).read(row, field)
    }

    pub fn read_entity(&self, entity: Entity, component: u16, field: u16) -> Option<&Value> {
        self.column(component).read_entity(entity, field)
    }

    pub fn write(&mut self, row: u32, component: u16, field: u16, value: Value) {
        self.column_mut(component).write(row, field, value);
    }

    pub fn insert(&mut self, entity: Entity, component: u16, values: &[Value]) {
        self.column_mut(component).insert(entity, values);
    }

    pub fn remove(&mut self, entity: Entity, component: u16) -> bool {
        self.column_mut(component).remove(entity)
    }

    pub fn remove_entity(&mut self, entity: Entity) {
        for column in &mut self.columns {
            column.remove(entity);
        }
    }

    pub(crate) fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.columns.len() as u64);
        for column in &self.columns {
            state.feed_text(&column.layout.name);
            state.feed_u64(column.layout.fields.len() as u64);
            for field in &column.layout.fields {
                field.feed_state(state);
            }
            let mut entries = column
                .entities
                .iter()
                .enumerate()
                .map(|(row, entity)| (*entity, row))
                .collect::<Vec<_>>();
            entries.sort_unstable_by_key(|(entity, _)| *entity);
            state.feed_u64(entries.len() as u64);
            for (entity, row) in entries {
                state.feed_entity(entity);
                for field in 0..column.width() {
                    column.values[row * column.width() + field].feed_state(state);
                }
            }
        }
    }

    fn absent(&self, component: u16) -> ! {
        panic!(
            "the world holds {} dynamic components and {} is walked",
            self.columns.len(),
            component,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_values_check_their_resolved_layout() {
        let mode = Type::Enum {
            name: Arc::from("Mode"),
            variants: vec![Arc::from("Idle"), Arc::from("Moving")],
        };
        let pose = Type::Struct {
            name: Arc::from("Pose"),
            fields: vec![
                Type::Scalar(Kind::Float),
                Type::Optional(Box::new(Type::Scalar(Kind::Int))),
            ],
        };
        let ty = Type::List(Box::new(pose));
        let value = Value::List(vec![Value::Struct {
            name: Arc::from("Pose"),
            fields: vec![Value::Float(1.0), Value::Optional(None)],
        }]);
        assert!(value.holds(&ty));
        assert!(
            !Value::List(vec![Value::Struct {
                name: Arc::from("Other"),
                fields: vec![Value::Float(1.0), Value::Optional(None)],
            }])
            .holds(&ty)
        );
        assert!(
            Value::Enum {
                name: Arc::from("Mode"),
                variant: Arc::from("Idle"),
            }
            .holds(&mode)
        );
        assert!(
            !Value::Enum {
                name: Arc::from("Mode"),
                variant: Arc::from("Missing"),
            }
            .holds(&mode)
        );
        assert!(
            Value::Optional(Some(Box::new(Value::Int(3))))
                .holds(&Type::Optional(Box::new(Type::Scalar(Kind::Int))))
        );
        assert!(
            !Value::Optional(Some(Box::new(Value::Int(3))))
                .holds(&Type::Optional(Box::new(Type::Scalar(Kind::Float))))
        );
    }

    #[test]
    fn dynamic_columns_hold_structured_fields_and_reject_mismatches() {
        let pose = Type::Struct {
            name: Arc::from("Pose"),
            fields: vec![Type::Scalar(Kind::Float)],
        };
        let layout = Layout::new("Actor", vec![Type::List(Box::new(pose.clone()))]);
        let mut dynamic = Dynamic::with_layout(&[layout]);
        let mut world = crate::World::new();
        let entity = world.spawn();
        dynamic.insert(
            entity,
            0,
            &[Value::List(vec![Value::Struct {
                name: Arc::from("Pose"),
                fields: vec![Value::Float(2.0)],
            }])],
        );
        assert_eq!(
            dynamic.read_entity(entity, 0, 0),
            Some(&Value::List(vec![Value::Struct {
                name: Arc::from("Pose"),
                fields: vec![Value::Float(2.0)],
            }]))
        );
        let row = dynamic.row(0, entity).expect("the entity holds its row");
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                dynamic.write(row, 0, 0, Value::Int(1));
            }))
            .is_err()
        );
    }
}

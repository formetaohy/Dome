use crate::assets::Assets;
use dome_ecs::{Access, Entity, World};
use dome_scene::{
    Axis, Changed, Component, ComponentSpec, Effect, FieldMetadata, FieldType, Scene, Value,
    VectorSize,
};
use dome_toml::Toml;
use std::any::Any;
use std::collections::BTreeSet;

pub type FieldReader<T> = fn(&T) -> Option<Value>;
pub type FieldWriter<T> = fn(&mut T, Option<Axis>, &Value) -> Result<Effect, String>;

pub struct FieldAccess<T> {
    pub name: &'static str,
    pub read: FieldReader<T>,
    pub write: Option<FieldWriter<T>>,
}

macro_rules! component_access {
    ($ty:ty; $($name:literal : $read:expr => $write:expr),* $(,)?) => {
        static ACCESS: &[$crate::component::FieldAccess<$ty>] = &[
            $(
                $crate::component::FieldAccess {
                    name: $name,
                    read: $read,
                    write: $write,
                }
            ),*
        ];
    };
}

pub(crate) use component_access;

pub trait SceneComponent: Any + Clone + PartialEq + Send + Sync {
    const SPEC: &'static ComponentSpec;

    const ACCESS: &'static [FieldAccess<Self>] = &[];

    fn world_access(access: Access) -> Access;

    fn read(&self, field: &str) -> Option<Value> {
        if let Some(access) = Self::ACCESS.iter().find(|held| held.name == field) {
            return (access.read)(self);
        }
        self.dynamic_read(field)
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        let Some(access) = Self::ACCESS.iter().find(|held| held.name == field) else {
            return Err(format!("the {} holds no property {field}", Self::SPEC.name));
        };
        match access.write {
            Some(write) => write(self, axis, value),
            None => Err(format!(
                "the {} property {field} is read-only",
                Self::SPEC.name
            )),
        }
    }

    fn dynamic_read(&self, _field: &str) -> Option<Value> {
        None
    }

    fn derived(&self, _field: &str) -> Option<Toml> {
        None
    }

    fn field_value(&self, field: &FieldMetadata<'static>) -> Option<Toml> {
        self.read(field.name)
            .map(|value| value_toml(field, &value))
            .or_else(|| self.derived(field.name))
    }

    fn observed(&self) -> Toml {
        let mut fields = Vec::new();
        for field in Self::SPEC.fields {
            let metadata = Self::SPEC.field_metadata(field);
            if let Some(value) = self.field_value(&metadata) {
                fields.push((metadata.name, value));
            } else if field.default.is_none() {
                panic!(
                    "the {} component observes no {}",
                    Self::SPEC.name,
                    field.name,
                );
            }
        }
        Toml::object(fields)
    }

    fn runtime(&self) -> Toml {
        let mut fields = Vec::new();
        for name in Self::SPEC.observed_fields {
            let metadata = Self::SPEC.observed_field(name).unwrap_or_else(|| {
                panic!(
                    "the {} component describes no observed field {name}",
                    Self::SPEC.name
                )
            });
            let value = self
                .field_value(&metadata)
                .unwrap_or_else(|| panic!("the {} component observes no {name}", Self::SPEC.name));
            fields.push((metadata.name, value));
        }
        for condition in Self::SPEC.observed_conditions {
            let selected = match self.read(condition.field) {
                Some(Value::Text(name)) => name,
                _ => panic!(
                    "the {} component branches on no text field {}",
                    Self::SPEC.name,
                    condition.field,
                ),
            };
            let branch = condition
                .branches
                .iter()
                .find(|branch| branch.value == selected)
                .unwrap_or_else(|| {
                    panic!(
                        "the {} component declares no observed branch {selected}",
                        Self::SPEC.name,
                    )
                });
            for name in branch.fields {
                let metadata = Self::SPEC.observed_field(name).unwrap_or_else(|| {
                    panic!(
                        "the {} component describes no observed field {name}",
                        Self::SPEC.name
                    )
                });
                let value = self.field_value(&metadata).unwrap_or_else(|| {
                    panic!("the {} component observes no {name}", Self::SPEC.name)
                });
                fields.push((metadata.name, value));
            }
        }
        Toml::object(fields)
    }

    fn install(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    );

    fn validate(&self, _scene: &Scene, _node: &str) -> Result<(), String> {
        Ok(())
    }

    fn stale(&self, changed: &Changed) -> bool {
        changed.references(|kind, id| self.references(kind, id))
    }

    fn refresh(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        Self::remove(world, entity);
        self.install(scene, node, world, entity, assets);
    }

    fn create(scene: &Scene) -> Result<Self, String>;

    fn from_toml(value: Toml, what: &str) -> Result<Self, String>;

    fn observe(world: &World, entity: Entity) -> Option<Self>;

    fn remove(world: &mut World, entity: Entity);

    fn references(&self, _kind: dome_scene::ReferenceKind, _id: &str) -> bool {
        false
    }

    fn binds<'a>(&'a self, _scene: &'a Scene) -> Vec<&'a str> {
        Vec::new()
    }

    fn remap(&mut self, _prefix: &str) {}

    fn remap_runtime(&mut self, _prefix: &str, _nodes: &BTreeSet<String>) {}

    fn write_world(
        _world: &mut World,
        _entity: Entity,
        field: &str,
        _axis: Option<Axis>,
        _value: &Value,
    ) -> Result<(), String> {
        Err(format!(
            "the {} component edits no runtime field {field}",
            Self::SPEC.name
        ))
    }
}

pub struct Erased<T>(pub T);

fn value_toml(field: &FieldMetadata<'static>, value: &Value) -> Toml {
    match (field.kind, value) {
        (FieldType::Number, Value::Number(held)) => Toml::from(*held),
        (FieldType::Whole, Value::Number(held)) if *held >= 0.0 && held.fract() == 0.0 => {
            Toml::whole(*held as u64)
        }
        (FieldType::Bool, Value::Bool(held)) => Toml::boolean(*held),
        (FieldType::Text, Value::Text(held)) => Toml::string(held.as_str()),
        (FieldType::Vector(size), Value::Vector(held)) => {
            assert_eq!(
                size,
                VectorSize::Three,
                "the {} field {} observes a three dimensional vector",
                field.name,
                field.name,
            );
            Toml::array(
                held.to_array()
                    .into_iter()
                    .map(|value| Toml::from(dome_scene::field::zero(value)))
                    .collect(),
            )
        }
        (FieldType::Vector(size), Value::Color(held)) => {
            assert_eq!(
                size,
                VectorSize::Four,
                "the {} field observes a four dimensional vector",
                field.name,
            );
            Toml::array(
                held.to_array()
                    .into_iter()
                    .map(|value| Toml::from(dome_scene::field::zero(value)))
                    .collect(),
            )
        }
        (FieldType::Union(kinds), value) => kinds
            .iter()
            .find_map(|kind| {
                let held = FieldMetadata {
                    kind: *kind,
                    ..*field
                };
                value_toml_checked(&held, value)
            })
            .unwrap_or_else(|| {
                panic!(
                    "the {} field {} observes no union value",
                    field.name, field.name,
                )
            }),
        (kind, value) => panic!(
            "the {} field observes a {} from a {}",
            field.name,
            kind.name(),
            value.kind(),
        ),
    }
}

fn value_toml_checked(field: &FieldMetadata<'static>, value: &Value) -> Option<Toml> {
    match (field.kind, value) {
        (FieldType::Number, Value::Number(held)) => Some(Toml::from(*held)),
        (FieldType::Whole, Value::Number(held)) if *held >= 0.0 && held.fract() == 0.0 => {
            Some(Toml::whole(*held as u64))
        }
        (FieldType::Bool, Value::Bool(held)) => Some(Toml::boolean(*held)),
        (FieldType::Text, Value::Text(held)) => Some(Toml::string(held.as_str())),
        _ => None,
    }
}

impl<T: SceneComponent> Component for Erased<T> {
    fn name(&self) -> &'static str {
        T::SPEC.name
    }

    fn clone_box(&self) -> Box<dyn Component> {
        Box::new(Self(self.0.clone()))
    }

    fn equals(&self, other: &dyn Component) -> bool {
        other
            .as_any()
            .downcast_ref::<T>()
            .is_some_and(|other| self.0 == *other)
    }

    fn read(&self, field: &str) -> Option<Value> {
        SceneComponent::read(&self.0, field)
    }

    fn write(&mut self, field: &str, axis: Option<Axis>, value: &Value) -> Result<Effect, String> {
        if let Some(held) = T::SPEC.field(field) {
            crate::validate::check_field(
                &held.metadata(),
                T::SPEC.domains,
                value,
                axis,
                &format!("the {field} of the {} component", T::SPEC.name),
            )?;
        }
        SceneComponent::write(&mut self.0, field, axis, value)
    }

    fn observed(&self) -> Toml {
        SceneComponent::observed(&self.0)
    }

    fn runtime(&self) -> Toml {
        SceneComponent::runtime(&self.0)
    }

    fn validate(&self, scene: &Scene, node: &str) -> Result<(), String> {
        SceneComponent::validate(&self.0, scene, node)
    }

    fn as_any(&self) -> &dyn Any {
        &self.0
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        &mut self.0
    }

    fn references(&self, kind: dome_scene::ReferenceKind, id: &str) -> bool {
        SceneComponent::references(&self.0, kind, id)
    }

    fn binds<'a>(&'a self, scene: &'a Scene) -> Vec<&'a str> {
        SceneComponent::binds(&self.0, scene)
    }

    fn remap(&mut self, prefix: &str) {
        SceneComponent::remap(&mut self.0, prefix)
    }

    fn remap_runtime(&mut self, prefix: &str, nodes: &BTreeSet<String>) {
        SceneComponent::remap_runtime(&mut self.0, prefix, nodes)
    }
}

pub trait NodeComponents: Sized {
    fn with<T: SceneComponent>(self, component: T) -> Self;

    fn insert<T: SceneComponent>(&mut self, component: T) -> bool;

    fn component<T: SceneComponent>(&self) -> Option<&T>;

    fn component_mut<T: SceneComponent>(&mut self) -> Option<&mut T>;
}

impl NodeComponents for dome_scene::Node {
    fn with<T: SceneComponent>(mut self, component: T) -> Self {
        self.insert(component);
        self
    }

    fn insert<T: SceneComponent>(&mut self, component: T) -> bool {
        self.insert_component(Box::new(Erased(component))).is_none()
    }

    fn component<T: SceneComponent>(&self) -> Option<&T> {
        self.component_by_name(T::SPEC.name)?
            .as_any()
            .downcast_ref()
    }

    fn component_mut<T: SceneComponent>(&mut self) -> Option<&mut T> {
        self.component_by_name_mut(T::SPEC.name)?
            .as_any_mut()
            .downcast_mut()
    }
}

pub(crate) trait Runtime {
    fn stale(&self, changed: &Changed) -> bool;

    fn refresh(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    );

    fn replace(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    );
}

impl<T: SceneComponent> Runtime for T {
    fn stale(&self, changed: &Changed) -> bool {
        SceneComponent::stale(self, changed)
    }

    fn refresh(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        SceneComponent::refresh(self, scene, node, world, entity, assets)
    }

    fn replace(
        &self,
        scene: &Scene,
        node: &str,
        world: &mut World,
        entity: Entity,
        assets: &dyn Assets,
    ) {
        T::remove(world, entity);
        SceneComponent::install(self, scene, node, world, entity, assets)
    }
}

pub(crate) fn runtime<T: SceneComponent>(component: &dyn Component) -> &dyn Runtime {
    component
        .as_any()
        .downcast_ref::<T>()
        .expect("a scene component keeps the type its registry names")
}

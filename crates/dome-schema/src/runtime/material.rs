use crate::install::NodeMap;
use dome_ecs::{Entity, World};
use dome_material::{FactorValue, MaterialOverride, MaterialProperty};
use dome_scene::MaterialEntry;
use dome_scene::field::vector_toml;
use dome_toml::Toml;

pub(crate) fn fields() -> Vec<&'static str> {
    let mut fields = vec!["id"];
    for property in MaterialProperty::ALL {
        if *property == MaterialProperty::BaseColor {
            fields.push("base_color");
            fields.push("alpha");
        } else {
            fields.push(property.factor().name());
        }
    }
    fields
}

pub fn observe_materials(world: &World) -> Toml {
    let Some(nodes) = world.resource::<NodeMap>() else {
        return Toml::array(Vec::new());
    };
    let mut materials = nodes
        .scene()
        .materials()
        .iter()
        .map(|entry| {
            let entity = nodes.material_entity(entry.id.as_str());
            (entry.id.clone(), material_toml(world, entity, entry))
        })
        .collect::<Vec<_>>();
    materials.sort_by(|left, right| left.0.cmp(&right.0));
    Toml::array(materials.into_iter().map(|(_, held)| held).collect())
}

fn material_toml(world: &World, entity: Option<Entity>, entry: &MaterialEntry) -> Toml {
    let mut factors = entry.asset.factors;
    if let Some(entity) = entity
        && let Some(overrides) = world.get::<MaterialOverride>(entity)
    {
        for (property, slot) in overrides.active() {
            factors.blend(property, slot.value, slot.weight);
        }
    }
    let mut fields = vec![
        ("id", Toml::string(entry.id.as_str())),
        ("base_color", vector_toml(factors.base_color.to_array())),
        ("alpha", Toml::from(factors.alpha)),
    ];
    for property in MaterialProperty::ALL {
        if *property == MaterialProperty::BaseColor {
            continue;
        }
        let field = property.factor();
        fields.push((field.name(), factor_toml(factors.factor(field))));
    }
    Toml::object(fields)
}

fn factor_toml(value: FactorValue) -> Toml {
    match value {
        FactorValue::Number(bits) => {
            let value = f32::from_bits(bits);
            if value.is_finite() {
                Toml::from(value)
            } else {
                Toml::infinite()
            }
        }
        FactorValue::Vector3(bits) => vector_toml([
            f32::from_bits(bits[0]),
            f32::from_bits(bits[1]),
            f32::from_bits(bits[2]),
        ]),
        FactorValue::Bool(value) => Toml::boolean(value),
        FactorValue::Mode(mode) => Toml::string(mode.name()),
    }
}

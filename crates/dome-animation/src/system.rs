use crate::AnimationMachine;
use dome_ecs::{
    Access, ColorOverride, Component, Entity, IntensityOverride, LocalTransform, MorphWeights,
    RangeOverride, SpotInnerOverride, SpotOuterOverride, World, WorldView,
};
use dome_material::MaterialOverride;
use dome_math::{Transform, Vec3};

pub fn access() -> Access {
    Access::new()
        .write_component::<AnimationMachine>()
        .read_component::<dome_ecs::AuthoredTransform>()
        .write_component::<LocalTransform>()
        .write_component::<MorphWeights>()
        .write_component::<IntensityOverride>()
        .write_component::<ColorOverride>()
        .write_component::<RangeOverride>()
        .write_component::<SpotInnerOverride>()
        .write_component::<SpotOuterOverride>()
        .write_component::<MaterialOverride>()
        .write_world()
}

fn set<T: Component + PartialEq>(world: &mut WorldView, target: Entity, value: T) {
    if world.get::<T>(target) != Some(&value) {
        world.insert(target, value);
    }
}

fn apply_view(world: &mut WorldView, machine: &mut AnimationMachine) {
    let transforms: Vec<(Entity, Transform)> = machine.pose_view(world).to_vec();
    let weights: Vec<(Entity, ([f32; 4], f32))> = machine.posed_weights().to_vec();
    let cleared: Vec<Entity> = machine.cleared_weights().to_vec();
    let intensities: Vec<(Entity, (f32, f32))> = machine.posed_intensities().to_vec();
    let cleared_intensities: Vec<Entity> = machine.cleared_intensities().to_vec();
    let colors: Vec<(Entity, (Vec3, f32))> = machine.posed_colors().to_vec();
    let cleared_colors: Vec<Entity> = machine.cleared_colors().to_vec();
    let ranges: Vec<(Entity, (f32, f32))> = machine.posed_ranges().to_vec();
    let cleared_ranges: Vec<Entity> = machine.cleared_ranges().to_vec();
    let spot_inners: Vec<(Entity, (f32, f32))> = machine.posed_spot_inners().to_vec();
    let cleared_spot_inners: Vec<Entity> = machine.cleared_spot_inners().to_vec();
    let spot_outers: Vec<(Entity, (f32, f32))> = machine.posed_spot_outers().to_vec();
    let cleared_spot_outers: Vec<Entity> = machine.cleared_spot_outers().to_vec();
    let material: Vec<(Entity, MaterialOverride)> = machine.posed_material().to_vec();
    let cleared_material: Vec<Entity> = machine.cleared_material().to_vec();
    for (target, transform) in transforms {
        set(world, target, LocalTransform(transform));
    }
    for (target, (values, weight)) in weights {
        set(
            world,
            target,
            MorphWeights {
                value: values,
                weight,
            },
        );
    }
    for target in cleared {
        world.remove::<MorphWeights>(target);
    }
    for (target, (value, weight)) in intensities {
        set(world, target, IntensityOverride { value, weight });
    }
    for target in cleared_intensities {
        world.remove::<IntensityOverride>(target);
    }
    for (target, (value, weight)) in colors {
        set(world, target, ColorOverride { value, weight });
    }
    for target in cleared_colors {
        world.remove::<ColorOverride>(target);
    }
    for (target, (value, weight)) in ranges {
        set(world, target, RangeOverride { value, weight });
    }
    for target in cleared_ranges {
        world.remove::<RangeOverride>(target);
    }
    for (target, (value, weight)) in spot_inners {
        set(world, target, SpotInnerOverride { value, weight });
    }
    for target in cleared_spot_inners {
        world.remove::<SpotInnerOverride>(target);
    }
    for (target, (value, weight)) in spot_outers {
        set(world, target, SpotOuterOverride { value, weight });
    }
    for target in cleared_spot_outers {
        world.remove::<SpotOuterOverride>(target);
    }
    for (target, held) in material {
        set(world, target, held);
    }
    for target in cleared_material {
        world.remove::<MaterialOverride>(target);
    }
}

pub fn apply(world: &mut World, machine: &mut AnimationMachine) {
    world.with_view(Access::exclusive(), |view| apply_view(view, machine));
}

pub fn advance_view(world: &mut WorldView, step: dome_time::Step) {
    let delta = step.seconds();
    world.for_each_mut::<AnimationMachine>(|_, machine, world| {
        let stepped = machine.advance(delta);
        if machine.stale() || stepped {
            apply_view(world, machine);
        }
    });
}

pub fn advance(world: &mut World, step: dome_time::Step) {
    world.with_view(Access::exclusive(), |view| advance_view(view, step));
}

pub fn settle_view(world: &mut WorldView) {
    world.for_each_mut::<AnimationMachine>(|_, machine, world| {
        apply_view(world, machine);
    });
}

pub fn settle(world: &mut World) {
    world.with_view(Access::exclusive(), settle_view);
}

#[cfg(test)]
mod tests {
    use super::apply;
    use crate::{
        AnimationGraph, AnimationMachine, Clip, ClipSource, Interpolation, Property, StateDesc,
        Track,
    };
    use dome_ecs::{AuthoredTransform, World};
    use dome_material::{MaterialOverride, MaterialProperty};
    use dome_math::Transform;
    use std::sync::Arc;

    fn property_value(property: MaterialProperty) -> [f32; 4] {
        match property {
            MaterialProperty::BaseColor => [0.1, 0.2, 0.3, 0.4],
            MaterialProperty::Emissive
            | MaterialProperty::SheenColor
            | MaterialProperty::AttenuationColor => [0.1, 0.2, 0.3, 0.0],
            MaterialProperty::SpecularColor => [0.2, 0.4, 0.6, 0.0],
            MaterialProperty::EmissiveStrength
            | MaterialProperty::Metallic
            | MaterialProperty::Roughness
            | MaterialProperty::Dispersion
            | MaterialProperty::SheenRoughness
            | MaterialProperty::Specular
            | MaterialProperty::Clearcoat
            | MaterialProperty::ClearcoatRoughness
            | MaterialProperty::Iridescence
            | MaterialProperty::Transmission
            | MaterialProperty::Thickness => [0.5, 0.0, 0.0, 0.0],
            MaterialProperty::IridescenceIor => [1.6, 0.0, 0.0, 0.0],
            MaterialProperty::IridescenceThicknessMinimum => [50.0, 0.0, 0.0, 0.0],
            MaterialProperty::IridescenceThicknessMaximum => [200.0, 0.0, 0.0, 0.0],
            MaterialProperty::Ior => [2.0, 0.0, 0.0, 0.0],
            MaterialProperty::AttenuationDistance => [5.0, 0.0, 0.0, 0.0],
        }
    }

    #[test]
    fn apply_writes_every_material_property_override() {
        let mut world = World::new();
        let target = world.spawn();
        world.insert(target, AuthoredTransform(Transform::IDENTITY));
        let tracks = MaterialProperty::ALL
            .iter()
            .map(|property| {
                let property = Property::from_material(*property);
                let value = property_value(property.material().unwrap());
                let lanes = property.components();
                let values = value[..lanes].to_vec();
                let mut samples = Vec::new();
                samples.extend_from_slice(&values);
                samples.extend_from_slice(&values);
                Track::new(
                    "material",
                    property,
                    Interpolation::Linear,
                    vec![0.0, 1.0],
                    samples,
                )
                .expect("a material track holds its sample lanes")
            })
            .collect::<Vec<_>>();
        let source = Arc::new(ClipSource::new(
            "clip",
            Arc::new(Clip::new(tracks)),
            Arc::from(vec![target; MaterialProperty::COUNT]),
        ));
        let graph = Arc::new(AnimationGraph::new(
            "graph",
            Vec::new(),
            vec![StateDesc {
                id: String::from("idle"),
                source,
                speed: 1.0,
                looped: true,
            }],
            Vec::new(),
            0,
        ));
        let mut machine = AnimationMachine::new(graph, true, 0.0);
        apply(&mut world, &mut machine);
        let held = world
            .get::<MaterialOverride>(target)
            .expect("every material property writes one override");
        assert_eq!(held.active().count(), MaterialProperty::COUNT);
        for property in MaterialProperty::ALL {
            let slot = held
                .get(*property)
                .unwrap_or_else(|| panic!("{} override", property.gltf_name()));
            let expected = property_value(*property);
            for (at, expected) in expected.iter().take(property.components()).enumerate() {
                assert!(
                    (slot.value[at] - expected).abs() < 1e-5,
                    "{} lane {at}",
                    property.gltf_name(),
                );
            }
            assert_eq!(slot.weight, 1.0);
        }
    }
}

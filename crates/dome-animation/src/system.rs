use crate::AnimationMachine;
use dome_ecs::{
    AttenuationColorOverride, AttenuationDistanceOverride, BaseColorOverride, ClearcoatOverride,
    ClearcoatRoughnessOverride, ColorOverride, DispersionOverride, EmissiveOverride,
    EmissiveStrengthOverride, Entity, IntensityOverride, IorOverride, IridescenceIorOverride,
    IridescenceOverride, IridescenceThicknessMaximumOverride, IridescenceThicknessMinimumOverride,
    LocalTransform, MetallicOverride, MorphWeights, RangeOverride, RoughnessOverride,
    SheenColorOverride, SheenRoughnessOverride, SpecularColorOverride, SpecularOverride,
    SpotInnerOverride, SpotOuterOverride, ThicknessOverride, TransmissionOverride, World,
};
use dome_math::{Transform, Vec3, Vec4};

pub fn apply(world: &mut World, machine: &mut AnimationMachine) {
    let transforms: Vec<(Entity, Transform)> = machine.pose(world).to_vec();
    let weights: Vec<(Entity, ([f32; 4], f32))> = machine.posed_weights().to_vec();
    let cleared: Vec<Entity> = machine.cleared_weights().to_vec();
    let emissives: Vec<(Entity, (Vec3, f32))> = machine.posed_emissives().to_vec();
    let cleared_emissives: Vec<Entity> = machine.cleared_emissives().to_vec();
    let intensities: Vec<(Entity, (f32, f32))> = machine.posed_intensities().to_vec();
    let cleared_intensities: Vec<Entity> = machine.cleared_intensities().to_vec();
    let colors: Vec<(Entity, (Vec3, f32))> = machine.posed_colors().to_vec();
    let cleared_colors: Vec<Entity> = machine.cleared_colors().to_vec();
    let strengths: Vec<(Entity, (f32, f32))> = machine.posed_strengths().to_vec();
    let cleared_strengths: Vec<Entity> = machine.cleared_strengths().to_vec();
    let base_colors: Vec<(Entity, ([f32; 4], f32))> = machine.posed_base_colors().to_vec();
    let cleared_base_colors: Vec<Entity> = machine.cleared_base_colors().to_vec();
    let metallics: Vec<(Entity, (f32, f32))> = machine.posed_metallics().to_vec();
    let cleared_metallics: Vec<Entity> = machine.cleared_metallics().to_vec();
    let roughnesses: Vec<(Entity, (f32, f32))> = machine.posed_roughnesses().to_vec();
    let cleared_roughnesses: Vec<Entity> = machine.cleared_roughnesses().to_vec();
    let ranges: Vec<(Entity, (f32, f32))> = machine.posed_ranges().to_vec();
    let cleared_ranges: Vec<Entity> = machine.cleared_ranges().to_vec();
    let spot_inners: Vec<(Entity, (f32, f32))> = machine.posed_spot_inners().to_vec();
    let cleared_spot_inners: Vec<Entity> = machine.cleared_spot_inners().to_vec();
    let spot_outers: Vec<(Entity, (f32, f32))> = machine.posed_spot_outers().to_vec();
    let cleared_spot_outers: Vec<Entity> = machine.cleared_spot_outers().to_vec();
    let dispersions: Vec<(Entity, (f32, f32))> = machine.posed_dispersions().to_vec();
    let cleared_dispersions: Vec<Entity> = machine.cleared_dispersions().to_vec();
    let iors: Vec<(Entity, (f32, f32))> = machine.posed_iors().to_vec();
    let cleared_iors: Vec<Entity> = machine.cleared_iors().to_vec();
    let iridescence_iors: Vec<(Entity, (f32, f32))> = machine.posed_iridescence_iors().to_vec();
    let cleared_iridescence_iors: Vec<Entity> = machine.cleared_iridescence_iors().to_vec();
    let iridescence_thickness_minimums: Vec<(Entity, (f32, f32))> =
        machine.posed_iridescence_thickness_minimums().to_vec();
    let cleared_iridescence_thickness_minimums: Vec<Entity> =
        machine.cleared_iridescence_thickness_minimums().to_vec();
    let iridescence_thickness_maximums: Vec<(Entity, (f32, f32))> =
        machine.posed_iridescence_thickness_maximums().to_vec();
    let cleared_iridescence_thickness_maximums: Vec<Entity> =
        machine.cleared_iridescence_thickness_maximums().to_vec();
    let transmissions: Vec<(Entity, (f32, f32))> = machine.posed_transmissions().to_vec();
    let cleared_transmissions: Vec<Entity> = machine.cleared_transmissions().to_vec();
    let speculars: Vec<(Entity, (f32, f32))> = machine.posed_speculars().to_vec();
    let cleared_speculars: Vec<Entity> = machine.cleared_speculars().to_vec();
    let attenuation_colors: Vec<(Entity, (Vec3, f32))> =
        machine.posed_attenuation_colors().to_vec();
    let cleared_attenuation_colors: Vec<Entity> = machine.cleared_attenuation_colors().to_vec();
    let attenuation_distances: Vec<(Entity, (f32, f32))> =
        machine.posed_attenuation_distances().to_vec();
    let cleared_attenuation_distances: Vec<Entity> =
        machine.cleared_attenuation_distances().to_vec();
    let thicknesses: Vec<(Entity, (f32, f32))> = machine.posed_thicknesses().to_vec();
    let cleared_thicknesses: Vec<Entity> = machine.cleared_thicknesses().to_vec();
    let sheen_colors: Vec<(Entity, (Vec3, f32))> = machine.posed_sheen_colors().to_vec();
    let cleared_sheen_colors: Vec<Entity> = machine.cleared_sheen_colors().to_vec();
    let specular_colors: Vec<(Entity, (Vec3, f32))> = machine.posed_specular_colors().to_vec();
    let cleared_specular_colors: Vec<Entity> = machine.cleared_specular_colors().to_vec();
    let sheen_roughnesses: Vec<(Entity, (f32, f32))> = machine.posed_sheen_roughnesses().to_vec();
    let cleared_sheen_roughnesses: Vec<Entity> = machine.cleared_sheen_roughnesses().to_vec();
    let clearcoats: Vec<(Entity, (f32, f32))> = machine.posed_clearcoats().to_vec();
    let cleared_clearcoats: Vec<Entity> = machine.cleared_clearcoats().to_vec();
    let clearcoat_roughnesses: Vec<(Entity, (f32, f32))> =
        machine.posed_clearcoat_roughnesses().to_vec();
    let cleared_clearcoat_roughnesses: Vec<Entity> =
        machine.cleared_clearcoat_roughnesses().to_vec();
    let iridescences: Vec<(Entity, (f32, f32))> = machine.posed_iridescences().to_vec();
    let cleared_iridescences: Vec<Entity> = machine.cleared_iridescences().to_vec();
    for (target, transform) in transforms {
        let held = LocalTransform(transform);
        if world.get::<LocalTransform>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for (target, (values, weight)) in weights {
        let held = MorphWeights {
            value: values,
            weight,
        };
        if world.get::<MorphWeights>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared {
        world.remove::<MorphWeights>(target);
    }
    for (target, (value, weight)) in emissives {
        let held = EmissiveOverride { value, weight };
        if world.get::<EmissiveOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_emissives {
        world.remove::<EmissiveOverride>(target);
    }
    for (target, (value, weight)) in intensities {
        let held = IntensityOverride { value, weight };
        if world.get::<IntensityOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_intensities {
        world.remove::<IntensityOverride>(target);
    }
    for (target, (value, weight)) in colors {
        let held = ColorOverride { value, weight };
        if world.get::<ColorOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_colors {
        world.remove::<ColorOverride>(target);
    }
    for (target, (value, weight)) in strengths {
        let held = EmissiveStrengthOverride { value, weight };
        if world.get::<EmissiveStrengthOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_strengths {
        world.remove::<EmissiveStrengthOverride>(target);
    }
    for (target, (values, weight)) in base_colors {
        let held = BaseColorOverride {
            value: Vec4::new(values[0], values[1], values[2], values[3]),
            weight,
        };
        if world.get::<BaseColorOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_base_colors {
        world.remove::<BaseColorOverride>(target);
    }
    for (target, (value, weight)) in metallics {
        let held = MetallicOverride { value, weight };
        if world.get::<MetallicOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_metallics {
        world.remove::<MetallicOverride>(target);
    }
    for (target, (value, weight)) in roughnesses {
        let held = RoughnessOverride { value, weight };
        if world.get::<RoughnessOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_roughnesses {
        world.remove::<RoughnessOverride>(target);
    }
    for (target, (value, weight)) in ranges {
        let held = RangeOverride { value, weight };
        if world.get::<RangeOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_ranges {
        world.remove::<RangeOverride>(target);
    }
    for (target, (value, weight)) in spot_inners {
        let held = SpotInnerOverride { value, weight };
        if world.get::<SpotInnerOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_spot_inners {
        world.remove::<SpotInnerOverride>(target);
    }
    for (target, (value, weight)) in spot_outers {
        let held = SpotOuterOverride { value, weight };
        if world.get::<SpotOuterOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_spot_outers {
        world.remove::<SpotOuterOverride>(target);
    }
    for (target, (value, weight)) in dispersions {
        let held = DispersionOverride { value, weight };
        if world.get::<DispersionOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_dispersions {
        world.remove::<DispersionOverride>(target);
    }
    for (target, (value, weight)) in sheen_colors {
        let held = SheenColorOverride { value, weight };
        if world.get::<SheenColorOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_sheen_colors {
        world.remove::<SheenColorOverride>(target);
    }
    for (target, (value, weight)) in specular_colors {
        let held = SpecularColorOverride { value, weight };
        if world.get::<SpecularColorOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_specular_colors {
        world.remove::<SpecularColorOverride>(target);
    }
    for (target, (value, weight)) in sheen_roughnesses {
        let held = SheenRoughnessOverride { value, weight };
        if world.get::<SheenRoughnessOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_sheen_roughnesses {
        world.remove::<SheenRoughnessOverride>(target);
    }
    for (target, (value, weight)) in clearcoats {
        let held = ClearcoatOverride { value, weight };
        if world.get::<ClearcoatOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_clearcoats {
        world.remove::<ClearcoatOverride>(target);
    }
    for (target, (value, weight)) in clearcoat_roughnesses {
        let held = ClearcoatRoughnessOverride { value, weight };
        if world.get::<ClearcoatRoughnessOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_clearcoat_roughnesses {
        world.remove::<ClearcoatRoughnessOverride>(target);
    }
    for (target, (value, weight)) in iridescences {
        let held = IridescenceOverride { value, weight };
        if world.get::<IridescenceOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_iridescences {
        world.remove::<IridescenceOverride>(target);
    }
    for (target, (value, weight)) in iors {
        let held = IorOverride { value, weight };
        if world.get::<IorOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_iors {
        world.remove::<IorOverride>(target);
    }
    for (target, (value, weight)) in iridescence_iors {
        let held = IridescenceIorOverride { value, weight };
        if world.get::<IridescenceIorOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_iridescence_iors {
        world.remove::<IridescenceIorOverride>(target);
    }
    for (target, (value, weight)) in iridescence_thickness_minimums {
        let held = IridescenceThicknessMinimumOverride { value, weight };
        if world.get::<IridescenceThicknessMinimumOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_iridescence_thickness_minimums {
        world.remove::<IridescenceThicknessMinimumOverride>(target);
    }
    for (target, (value, weight)) in iridescence_thickness_maximums {
        let held = IridescenceThicknessMaximumOverride { value, weight };
        if world.get::<IridescenceThicknessMaximumOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_iridescence_thickness_maximums {
        world.remove::<IridescenceThicknessMaximumOverride>(target);
    }
    for (target, (value, weight)) in transmissions {
        let held = TransmissionOverride { value, weight };
        if world.get::<TransmissionOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_transmissions {
        world.remove::<TransmissionOverride>(target);
    }
    for (target, (value, weight)) in speculars {
        let held = SpecularOverride { value, weight };
        if world.get::<SpecularOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_speculars {
        world.remove::<SpecularOverride>(target);
    }
    for (target, (value, weight)) in attenuation_colors {
        let held = AttenuationColorOverride { value, weight };
        if world.get::<AttenuationColorOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_attenuation_colors {
        world.remove::<AttenuationColorOverride>(target);
    }
    for (target, (value, weight)) in attenuation_distances {
        let held = AttenuationDistanceOverride { value, weight };
        if world.get::<AttenuationDistanceOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_attenuation_distances {
        world.remove::<AttenuationDistanceOverride>(target);
    }
    for (target, (value, weight)) in thicknesses {
        let held = ThicknessOverride { value, weight };
        if world.get::<ThicknessOverride>(target) != Some(&held) {
            world.insert(target, held);
        }
    }
    for target in cleared_thicknesses {
        world.remove::<ThicknessOverride>(target);
    }
}

pub fn advance(world: &mut World, step: dome_time::Step) {
    let delta = step.seconds();
    let Some(mut machines) = world.detach_column::<AnimationMachine>() else {
        return;
    };
    for (_, mut machine) in machines.iter_mut() {
        let stepped = machine.advance(delta);
        if machine.stale() || stepped {
            apply(world, &mut machine);
        }
    }
    world.attach_column(machines);
}

pub fn settle(world: &mut World) {
    let Some(mut machines) = world.detach_column::<AnimationMachine>() else {
        return;
    };
    for (_, mut machine) in machines.iter_mut() {
        apply(world, &mut machine);
    }
    world.attach_column(machines);
}

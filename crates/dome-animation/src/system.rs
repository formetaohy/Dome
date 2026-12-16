use crate::AnimationMachine;
use dome_ecs::{
    Access, ColorOverride, Component, Entity, IntensityOverride, LocalTransform, MorphWeights,
    RangeOverride, SpotInnerOverride, SpotOuterOverride, World, WorldView,
};
use dome_material::MaterialOverride;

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
    let pose = machine.resolve_view(world);
    for &(target, transform) in pose.transforms() {
        set(world, target, LocalTransform(transform));
    }
    for &(target, (values, weight)) in pose.posed_weights() {
        set(
            world,
            target,
            MorphWeights {
                value: values,
                weight,
            },
        );
    }
    for &target in pose.cleared_weights() {
        world.remove::<MorphWeights>(target);
    }
    for &(target, (value, weight)) in pose.posed_intensities() {
        set(world, target, IntensityOverride { value, weight });
    }
    for &target in pose.cleared_intensities() {
        world.remove::<IntensityOverride>(target);
    }
    for &(target, (value, weight)) in pose.posed_colors() {
        set(world, target, ColorOverride { value, weight });
    }
    for &target in pose.cleared_colors() {
        world.remove::<ColorOverride>(target);
    }
    for &(target, (value, weight)) in pose.posed_ranges() {
        set(world, target, RangeOverride { value, weight });
    }
    for &target in pose.cleared_ranges() {
        world.remove::<RangeOverride>(target);
    }
    for &(target, (value, weight)) in pose.posed_spot_inners() {
        set(world, target, SpotInnerOverride { value, weight });
    }
    for &target in pose.cleared_spot_inners() {
        world.remove::<SpotInnerOverride>(target);
    }
    for &(target, (value, weight)) in pose.posed_spot_outers() {
        set(world, target, SpotOuterOverride { value, weight });
    }
    for &target in pose.cleared_spot_outers() {
        world.remove::<SpotOuterOverride>(target);
    }
    for &(target, held) in pose.posed_material() {
        set(world, target, held);
    }
    for &target in pose.cleared_material() {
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
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::Arc;

    thread_local! {
        static TRACKED_ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
        static TRACKED_BUCKETS: Cell<[usize; 8]> = const { Cell::new([0; 8]) };
    }

    struct CountingAllocator;

    fn note_allocation(size: usize) {
        let _ = TRACKED_ALLOCATIONS.try_with(|count| {
            if let Some(value) = count.get() {
                count.set(Some(value + 1));
                let bucket = if size <= 16 {
                    0
                } else if size <= 32 {
                    1
                } else if size <= 64 {
                    2
                } else if size <= 128 {
                    3
                } else if size <= 256 {
                    4
                } else if size <= 512 {
                    5
                } else if size <= 1024 {
                    6
                } else {
                    7
                };
                let _ = TRACKED_BUCKETS.try_with(|buckets| {
                    let mut held = buckets.get();
                    held[bucket] += 1;
                    buckets.set(held);
                });
            }
        });
    }

    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            note_allocation(layout.size());
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            unsafe { System.dealloc(pointer, layout) }
        }

        unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            note_allocation(size);
            unsafe { System.realloc(pointer, layout, size) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    fn count_allocations<R>(run: impl FnOnce() -> R) -> (R, usize) {
        TRACKED_ALLOCATIONS.with(|count| count.set(Some(0)));
        TRACKED_BUCKETS.with(|buckets| buckets.set([0; 8]));
        let output = run();
        let count = TRACKED_ALLOCATIONS.with(|count| {
            count
                .replace(None)
                .expect("the tracked allocation count is armed")
        });
        (output, count)
    }

    fn allocation_buckets() -> [usize; 8] {
        TRACKED_BUCKETS.with(Cell::get)
    }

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

    #[test]
    fn settled_animation_advance_does_not_allocate() {
        use crate::{access, advance};
        use dome_ecs::propagate_step;
        use dome_math::Vec3;

        let mut world = World::new();
        let mut targets = Vec::new();
        for at in 0..16u32 {
            let target = world.spawn();
            world.insert(
                target,
                AuthoredTransform(Transform::from_translation(Vec3::new(at as f32, 0.0, 0.0))),
            );
            targets.push(target);
        }
        let tracks = targets
            .iter()
            .map(|_| {
                Track::new(
                    "node",
                    Property::Translation,
                    Interpolation::Linear,
                    vec![0.0, 1.0],
                    vec![0.0, 0.0, 0.0, 4.0, 2.0, -1.0],
                )
                .expect("a translation track holds its samples")
            })
            .collect::<Vec<_>>();
        let source = Arc::new(ClipSource::new(
            "clip",
            Arc::new(Clip::new(tracks)),
            Arc::from(targets),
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
        let player = world.spawn();
        world.insert(player, AnimationMachine::new(graph, true, 0.0));
        let mut warm = |steps: usize| {
            let fixed = dome_time::Step::from_hz(60.0);
            for _ in 0..steps {
                dome_ecs::capture(&mut world);
                advance(&mut world, fixed);
                propagate_step(&mut world);
            }
        };
        warm(180);
        let fixed = dome_time::Step::from_hz(60.0);
        let stepped = 8;
        let mut captures = 0;
        let mut advances = 0;
        let mut propagations = 0;
        for _ in 0..stepped {
            let (_, count) = count_allocations(|| dome_ecs::capture(&mut world));
            captures += count;
            let (_, count) = count_allocations(|| advance(&mut world, fixed));
            advances += count;
            let (_, count) = count_allocations(|| propagate_step(&mut world));
            propagations += count;
        }
        assert_eq!(
            (captures, advances, propagations),
            (0, 0, 0),
            "a settled animated world allocates nothing per step: {:?}",
            allocation_buckets(),
        );
        assert!(!access().is_exclusive());
    }
}

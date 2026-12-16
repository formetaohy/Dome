use crate::abi::Fvec4;
use crate::abi::{CascadeRecord, InstanceRecord, NO_HIGHLIGHT, ViewRecord};
use crate::camera::Camera;
use crate::effect::effective_radiance;
use crate::environment::Environment;
use crate::light::DirectionalLight;
use crate::mesh::Mesh;
use crate::palette::Skinning;
use crate::shadow::Cascade;
use crate::view::View;
use dome_ecs::{EffectiveHidden, Entity, World, pose};
use dome_math::{Mat4, Vec3, Vec4};

#[derive(Clone, Copy)]
pub(crate) struct Batch {
    pub(crate) id: u32,
    pub(crate) mesh: Mesh,
    pub(crate) blended: bool,
    pub(crate) transmissive: bool,
    pub(crate) reflective: bool,
    pub(crate) two_sided: bool,
    pub(crate) page: u32,
}

pub(crate) struct Screen {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) vertical: f32,
    pub(crate) hzb_levels: u32,
    pub(crate) cluster_x: u32,
    pub(crate) cluster_y: u32,
    pub(crate) point_lights: u32,
    pub(crate) cluster_offset: u32,
    pub(crate) highlight: u32,
    pub(crate) frame: u32,
}

pub(crate) fn vertical() -> f32 {
    -0.5
}

pub(crate) fn camera_for(world: &World, phase: f32, requested: Option<Entity>) -> (Camera, Mat4) {
    let hidden = world.column::<EffectiveHidden>();
    if let Some(entity) = requested {
        assert!(
            world.is_alive(entity),
            "a view camera entity {} holds no live entity",
            entity.index(),
        );
        assert!(
            !hidden.is_some_and(|column| column.contains(entity)),
            "a view camera entity {} stays visible",
            entity.index(),
        );
        let camera = *world.get::<Camera>(entity).unwrap_or_else(|| {
            panic!(
                "a view camera entity {} holds no camera component",
                entity.index()
            )
        });
        let transform = pose(world, entity, phase).unwrap_or_else(|| {
            panic!("a view camera entity {} holds no transform", entity.index())
        });
        return (camera, transform);
    }
    world
        .iter::<Camera>()
        .filter(|(entity, _)| !hidden.is_some_and(|column| column.contains(*entity)))
        .filter_map(|(entity, camera)| {
            pose(world, entity, phase).map(|transform| (entity, *camera, transform))
        })
        .min_by_key(|(entity, ..)| *entity)
        .map(|(_, camera, transform)| (camera, transform))
        .unwrap_or_else(|| panic!("a rendered world holds a camera with a transform"))
}

pub(crate) fn light_for(
    world: &World,
    phase: f32,
    requested: Option<Entity>,
) -> (DirectionalLight, Mat4) {
    let hidden = world.column::<EffectiveHidden>();
    if let Some(entity) = requested {
        assert!(
            world.is_alive(entity),
            "a view light entity {} holds no live entity",
            entity.index(),
        );
        assert!(
            !hidden.is_some_and(|column| column.contains(entity)),
            "a view light entity {} stays visible",
            entity.index(),
        );
        let mut light = *world.get::<DirectionalLight>(entity).unwrap_or_else(|| {
            panic!(
                "a view light entity {} holds no directional light",
                entity.index()
            )
        });
        let transform = pose(world, entity, phase)
            .unwrap_or_else(|| panic!("a view light entity {} holds no transform", entity.index()));
        let (color, intensity) = effective_radiance(world, entity, light.color, light.intensity);
        light.color = color;
        light.intensity = intensity;
        return (light, transform);
    }
    world
        .iter::<DirectionalLight>()
        .filter(|(entity, _)| !hidden.is_some_and(|column| column.contains(*entity)))
        .filter_map(|(entity, light)| {
            pose(world, entity, phase).map(|transform| (entity, *light, transform))
        })
        .min_by_key(|(entity, ..)| *entity)
        .map(|(entity, mut light, transform)| {
            let (color, intensity) =
                effective_radiance(world, entity, light.color, light.intensity);
            light.color = color;
            light.intensity = intensity;
            (light, transform)
        })
        .unwrap_or((
            DirectionalLight {
                color: Vec3::ZERO,
                intensity: 0.0,
                shadow_distance: 1_000.0,
            },
            Mat4::IDENTITY,
        ))
}

pub(crate) struct Ambient<'a> {
    pub(crate) global: Option<(&'a Environment, Mat4)>,
}

pub(crate) fn ambient_of(world: &World, phase: f32) -> Ambient<'_> {
    let hidden = world.column::<EffectiveHidden>();
    let mut global = None;
    for (entity, environment) in world.iter::<Environment>() {
        if environment.local || hidden.is_some_and(|column| column.contains(entity)) {
            continue;
        }
        if global.is_none_or(|held: Entity| entity < held) {
            global = Some(entity);
        }
    }
    Ambient {
        global: global.and_then(|entity| {
            world.get::<Environment>(entity).map(|environment| {
                (
                    environment,
                    pose(world, entity, phase).expect("a rendered environment holds a transform"),
                )
            })
        }),
    }
}

pub(crate) fn environment_for(
    world: &World,
    phase: f32,
    requested: Option<Entity>,
) -> Option<(Environment, Mat4)> {
    if let Some(entity) = requested {
        let hidden = world.column::<EffectiveHidden>();
        assert!(
            world.is_alive(entity),
            "a view environment entity {} holds no live entity",
            entity.index(),
        );
        assert!(
            !hidden.is_some_and(|column| column.contains(entity)),
            "a view environment entity {} stays visible",
            entity.index(),
        );
        let environment = world
            .get::<Environment>(entity)
            .unwrap_or_else(|| {
                panic!(
                    "a view environment entity {} holds no environment",
                    entity.index()
                )
            })
            .clone();
        let transform = pose(world, entity, phase).unwrap_or_else(|| {
            panic!(
                "a view environment entity {} holds no transform",
                entity.index()
            )
        });
        return Some((environment, transform));
    }
    ambient_of(world, phase)
        .global
        .map(|(environment, transform)| (environment.clone(), transform))
}

pub(crate) fn record_of_view(
    view: &View,
    instances: u32,
    eye: Vec3,
    forward: Vec3,
    palette_base: u32,
    frame: u32,
) -> ViewRecord {
    ViewRecord {
        clip0: vector(view.clip.col(0)),
        clip1: vector(view.clip.col(1)),
        clip2: vector(view.clip.col(2)),
        clip3: vector(view.clip.col(3)),
        plane0: vector(view.planes[0]),
        plane1: vector(view.planes[1]),
        plane2: vector(view.planes[2]),
        plane3: vector(view.planes[3]),
        plane4: vector(view.planes[4]),
        plane5: vector(view.planes[5]),
        instances,
        hzb_levels: 0,
        view_width: 0.0,
        view_height: 0.0,
        eye: direction_record(eye),
        forward: direction_record(forward),
        near: 0.0,
        far: 0.0,
        tan_vertical: 0.0,
        vertical: 0.0,
        palette_base,
        occluder: 0.0,
        cluster_x: 0,
        cluster_y: 0,
        point_lights: 0,
        cluster_offset: 0,
        highlight: NO_HIGHLIGHT,
        frame,
    }
}

pub(crate) fn record_of_main_view(
    view: &View,
    instances: u32,
    eye: Vec3,
    forward: Vec3,
    palette_base: u32,
    camera: Camera,
    screen: Screen,
) -> ViewRecord {
    ViewRecord {
        hzb_levels: screen.hzb_levels,
        view_width: screen.width as f32,
        view_height: screen.height as f32,
        near: camera.near,
        far: camera.far,
        tan_vertical: (camera.vertical_fov * 0.5).tan(),
        vertical: screen.vertical,
        cluster_x: screen.cluster_x,
        cluster_y: screen.cluster_y,
        point_lights: screen.point_lights,
        cluster_offset: screen.cluster_offset,
        highlight: screen.highlight,
        ..record_of_view(view, instances, eye, forward, palette_base, screen.frame)
    }
}

pub(crate) fn record_of_depth_view(main: ViewRecord, history: Option<ViewRecord>) -> ViewRecord {
    let Some(previous) =
        history.filter(|held| held.hzb_levels > 0 && held.shares_projection(&main))
    else {
        return ViewRecord {
            hzb_levels: 0,
            ..main
        };
    };
    ViewRecord {
        clip0: previous.clip0,
        clip1: previous.clip1,
        clip2: previous.clip2,
        clip3: previous.clip3,
        hzb_levels: previous.hzb_levels,
        eye: previous.eye,
        forward: previous.forward,
        ..main
    }
}

impl ViewRecord {
    fn shares_projection(&self, other: &Self) -> bool {
        self.near == other.near
            && self.far == other.far
            && self.tan_vertical == other.tan_vertical
            && self.vertical == other.vertical
            && self.view_width == other.view_width
            && self.view_height == other.view_height
    }
}

pub(crate) fn record_of_cascade(cascade: &Cascade) -> CascadeRecord {
    let atlas = if cascade.pages_x > 0 {
        Fvec4 {
            x: cascade.pages_x as f32,
            y: cascade.base as f32,
            z: cascade.side as f32,
            w: 1.0 / crate::abi::POOL_SIZE as f32,
        }
    } else {
        Fvec4 {
            x: cascade.atlas_origin.x,
            y: cascade.atlas_origin.y,
            z: cascade.atlas_scale,
            w: 0.0,
        }
    };
    CascadeRecord {
        clip0: vector(cascade.clip.col(0)),
        clip1: vector(cascade.clip.col(1)),
        clip2: vector(cascade.clip.col(2)),
        clip3: vector(cascade.clip.col(3)),
        atlas,
        split: cascade.split,
        texel: cascade.texel,
        depth_span: cascade.depth_span,
        atlas_texel: cascade.atlas_texel,
        pad0: cascade.generation,
        pad1: 0,
        pad2: 0,
        pad3: 0,
    }
}

pub(crate) struct Placement {
    pub(crate) batch: u32,
    pub(crate) lod_batches: [u32; 4],
    pub(crate) lod_errors: [f32; 4],
    pub(crate) skinning: Skinning,
    pub(crate) blended: bool,
    pub(crate) vertex: u32,
    pub(crate) skin: u32,
    pub(crate) morph_bases: [u32; 4],
    pub(crate) morph_count: u32,
    pub(crate) morph_weights: [f32; 4],
    pub(crate) lod_firsts: [u32; 4],
    pub(crate) lod_counts: [u32; 4],
    pub(crate) lod_skins: [u32; 4],
}

#[derive(Clone, Copy)]
pub(crate) struct Run {
    pub(crate) start: u32,
    pub(crate) count: u32,
    pub(crate) page: u32,
    pub(crate) blended: bool,
    pub(crate) transmissive: bool,
    pub(crate) reflective: bool,
    pub(crate) two_sided: bool,
}

pub(crate) fn runs(
    batches: &[Batch],
    included: impl Fn(usize, &Batch) -> bool,
    held: &mut Vec<Run>,
) {
    held.clear();
    for (at, batch) in batches.iter().enumerate() {
        if !included(at, batch) {
            continue;
        }
        match held.last_mut() {
            Some(run)
                if run.start + run.count == at as u32
                    && run.page == batch.page
                    && run.blended == batch.blended
                    && run.transmissive == batch.transmissive
                    && run.reflective == batch.reflective
                    && run.two_sided == batch.two_sided =>
            {
                run.count += 1;
            }
            _ => held.push(Run {
                start: at as u32,
                count: 1,
                page: batch.page,
                blended: batch.blended,
                transmissive: batch.transmissive,
                reflective: batch.reflective,
                two_sided: batch.two_sided,
            }),
        }
    }
}

pub(crate) fn record_of(
    entity: Entity,
    source: &crate::instances::Source,
    previous: Mat4,
    bounds: (Vec3, f32),
    placement: Placement,
) -> InstanceRecord {
    let model = source.model;
    assert!(
        model
            .cols
            .iter()
            .all(|column| column.to_array().iter().all(|value| value.is_finite())),
        "a rendered instance holds the finite transform {model:?}"
    );
    assert!(
        model.determinant() != 0.0,
        "a rendered instance scales a normal by zero"
    );
    let normals = model.to_mat3().inverse().transpose();
    let center = bounds.0;
    InstanceRecord {
        model0: vector(model.col(0)),
        model1: vector(model.col(1)),
        model2: vector(model.col(2)),
        model3: vector(model.col(3)),
        previous0: vector(previous.col(0)),
        previous1: vector(previous.col(1)),
        previous2: vector(previous.col(2)),
        previous3: vector(previous.col(3)),
        normal0: direction_record(normals.col(0)),
        normal1: direction_record(normals.col(1)),
        normal2: direction_record(normals.col(2)),
        tint: vector(source.tint.extend(0.0)),
        bounds: Fvec4 {
            x: center.x,
            y: center.y,
            z: center.z,
            w: bounds.1,
        },
        batch: placement.batch,
        entity: entity.index(),
        material: source.material.index(),
        palette: placement.skinning.palette,
        joints: placement.skinning.joints,
        vertex: placement.vertex,
        skin: placement.skin,
        mirrored: u32::from(source.mirrored),
        blended: u32::from(placement.blended),
        lod_batches: crate::abi::Uvec4 {
            x: placement.lod_batches[0],
            y: placement.lod_batches[1],
            z: placement.lod_batches[2],
            w: placement.lod_batches[3],
        },
        lod_errors: Fvec4 {
            x: placement.lod_errors[0],
            y: placement.lod_errors[1],
            z: placement.lod_errors[2],
            w: placement.lod_errors[3],
        },
        morph_bases: crate::abi::Uvec4 {
            x: placement.morph_bases[0],
            y: placement.morph_bases[1],
            z: placement.morph_bases[2],
            w: placement.morph_bases[3],
        },
        morph_count: placement.morph_count,
        morph_weights: Fvec4 {
            x: placement.morph_weights[0],
            y: placement.morph_weights[1],
            z: placement.morph_weights[2],
            w: placement.morph_weights[3],
        },
        lod_firsts: crate::abi::Uvec4 {
            x: placement.lod_firsts[0],
            y: placement.lod_firsts[1],
            z: placement.lod_firsts[2],
            w: placement.lod_firsts[3],
        },
        lod_counts: crate::abi::Uvec4 {
            x: placement.lod_counts[0],
            y: placement.lod_counts[1],
            z: placement.lod_counts[2],
            w: placement.lod_counts[3],
        },
        lod_skin_firsts: crate::abi::Uvec4 {
            x: placement.lod_skins[0],
            y: placement.lod_skins[1],
            z: placement.lod_skins[2],
            w: placement.lod_skins[3],
        },
        pad1: 0,
        pad2: 0,
        pad0: 0,
        pad3: 0,
        pad4: 0,
        pad5: 0,
    }
}

pub(crate) fn direction_record(value: Vec3) -> Fvec4 {
    Fvec4 {
        x: value.x,
        y: value.y,
        z: value.z,
        w: 0.0,
    }
}

pub(crate) fn vector(value: Vec4) -> Fvec4 {
    Fvec4 {
        x: value.x,
        y: value.y,
        z: value.z,
        w: value.w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::{Hidden, LocalTransform, propagate, set_parent};
    use dome_math::Transform;

    fn placed(world: &mut World, x: f32) -> Entity {
        let entity = world.spawn();
        world.insert(
            entity,
            LocalTransform(Transform::from_translation(Vec3::new(x, 0.0, 0.0))),
        );
        entity
    }

    #[test]
    fn camera_and_light_selection_skip_hidden_subtrees() {
        let mut world = World::new();
        let root = placed(&mut world, 0.0);
        let hidden_camera = placed(&mut world, 1.0);
        set_parent(&mut world, hidden_camera, root);
        world.insert(
            hidden_camera,
            Camera::new(std::f32::consts::FRAC_PI_2, 0.1, 100.0),
        );
        world.insert(
            hidden_camera,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 1.0,
                shadow_distance: 10.0,
            },
        );
        let visible_camera = placed(&mut world, 5.0);
        world.insert(
            visible_camera,
            Camera::new(std::f32::consts::FRAC_PI_2, 0.1, 100.0),
        );
        world.insert(
            visible_camera,
            DirectionalLight {
                color: Vec3::ONE,
                intensity: 2.0,
                shadow_distance: 10.0,
            },
        );
        world.insert(root, Hidden);
        propagate(&mut world);
        let (_, transform) = camera_for(&world, 1.0, None);
        assert_eq!(transform.translation().x, 5.0);
        let (light, _) = light_for(&world, 1.0, None);
        assert_eq!(light.intensity, 2.0);
    }

    #[test]
    #[should_panic(expected = "stays visible")]
    fn explicit_hidden_camera_is_rejected() {
        let mut world = World::new();
        let hidden_camera = placed(&mut world, 1.0);
        world.insert(
            hidden_camera,
            Camera::new(std::f32::consts::FRAC_PI_2, 0.1, 100.0),
        );
        world.insert(hidden_camera, Hidden);
        propagate(&mut world);
        let _ = camera_for(&world, 1.0, Some(hidden_camera));
    }

    #[test]
    fn auto_selection_matches_requesting_the_least_entity() {
        let mut world = World::new();
        let first = placed(&mut world, 0.0);
        let second = placed(&mut world, 4.0);
        for entity in [first, second] {
            world.insert(entity, Camera::new(1.0, 0.1, 100.0));
            world.insert(
                entity,
                DirectionalLight {
                    color: Vec3::ONE,
                    intensity: 1.0,
                    shadow_distance: 10.0,
                },
            );
        }
        propagate(&mut world);
        assert_eq!(
            camera_for(&world, 1.0, None).1.cols,
            camera_for(&world, 1.0, Some(first)).1.cols
        );
        assert_eq!(
            light_for(&world, 1.0, None).0,
            light_for(&world, 1.0, Some(first)).0
        );
        let (_, transform) = camera_for(&world, 1.0, Some(second));
        assert_eq!(transform.translation().x, 4.0);
    }
}

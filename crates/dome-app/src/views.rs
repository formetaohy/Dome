use dome_ecs::{EffectiveHidden, Entity, World};
use dome_math::Vec3;
use dome_render::{Camera, ViewRect};
pub(crate) use dome_scene::ViewLayout;

pub(crate) struct PlannedView {
    pub(crate) rect: ViewRect,
    pub(crate) camera: Option<Entity>,
    pub(crate) offset: Vec3,
}

pub(crate) fn route_pick(planned: &[PlannedView], position: [f32; 2]) -> Option<usize> {
    planned.iter().position(|view| {
        let rect = view.rect;
        position[0] >= rect.x as f32
            && position[1] >= rect.y as f32
            && position[0] < (rect.x + rect.width) as f32
            && position[1] < (rect.y + rect.height) as f32
    })
}

fn visible_cameras(world: &World) -> Vec<Entity> {
    let hidden = world.column::<EffectiveHidden>();
    let mut cameras = world
        .iter::<Camera>()
        .filter(|(entity, _)| !hidden.is_some_and(|column| column.contains(*entity)))
        .map(|(entity, _)| entity)
        .collect::<Vec<_>>();
    cameras.sort_unstable();
    cameras
}

fn single(width: u32, height: u32) -> Vec<PlannedView> {
    vec![PlannedView {
        rect: ViewRect::full(width, height),
        camera: None,
        offset: Vec3::ZERO,
    }]
}

pub(crate) fn plan(
    layout: ViewLayout,
    world: &World,
    width: u32,
    height: u32,
    ready: bool,
) -> Result<Vec<PlannedView>, String> {
    assert!(
        width > 0 && height > 0,
        "a view layout lays out {width} by {height} target",
    );
    if layout == ViewLayout::Single || (!ready && layout != ViewLayout::Single) {
        return Ok(single(width, height));
    }
    match layout {
        ViewLayout::Single => Ok(single(width, height)),
        ViewLayout::Columns | ViewLayout::Rows => {
            let columns = layout == ViewLayout::Columns;
            let cameras = visible_cameras(world);
            if cameras.len() < 2 {
                let name = if columns { "columns" } else { "rows" };
                return Err(format!(
                    "the {name} layout renders a view per visible camera, and the scene holds {} visible camera{}",
                    cameras.len(),
                    if cameras.len() == 1 { "" } else { "s" },
                ));
            }
            let count = cameras.len() as u32;
            let extent = if columns { width } else { height };
            if extent < count {
                let name = if columns { "columns" } else { "rows" };
                return Err(format!(
                    "the {name} layout splits {extent} pixels into {count} views",
                ));
            }
            let views = cameras
                .into_iter()
                .enumerate()
                .map(|(at, camera)| {
                    let at = at as u32;
                    let start = at * extent / count;
                    let end = (at + 1) * extent / count;
                    let rect = if columns {
                        ViewRect::new(start, 0, end - start, height)
                    } else {
                        ViewRect::new(0, start, width, end - start)
                    };
                    PlannedView {
                        rect,
                        camera: Some(camera),
                        offset: Vec3::ZERO,
                    }
                })
                .collect();
            Ok(views)
        }
        ViewLayout::Stereo { separation } => {
            if !separation.is_finite() || separation <= 0.0 {
                return Err(format!(
                    "the stereo layout holds the eye separation {separation}, which separates no eyes",
                ));
            }
            if width < 2 {
                return Err(format!(
                    "the stereo layout splits a {width} pixel frame into two eyes",
                ));
            }
            let camera = visible_cameras(world).into_iter().next().ok_or_else(|| {
                String::from("the stereo layout renders a visible camera, and the scene holds none")
            })?;
            let half = width / 2;
            let offset = separation * 0.5;
            Ok(vec![
                PlannedView {
                    rect: ViewRect::new(0, 0, half, height),
                    camera: Some(camera),
                    offset: Vec3::new(-offset, 0.0, 0.0),
                },
                PlannedView {
                    rect: ViewRect::new(half, 0, width - half, height),
                    camera: Some(camera),
                    offset: Vec3::new(offset, 0.0, 0.0),
                },
            ])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::WorldTransform;
    use dome_math::Mat4;
    use std::f32::consts::FRAC_PI_2;

    fn world_with_cameras(count: usize) -> World {
        let mut world = World::new();
        for at in 0..count {
            let entity = world.spawn();
            world.insert(
                entity,
                WorldTransform(Mat4::from_translation(Vec3::new(at as f32, 0.0, 0.0))),
            );
            world.insert(entity, Camera::new(FRAC_PI_2, 0.1, 100.0));
        }
        world
    }

    #[test]
    fn single_layout_uses_the_default_full_frame_camera() {
        let world = world_with_cameras(0);
        let views = plan(ViewLayout::Single, &world, 64, 32, true).unwrap();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].rect, ViewRect::full(64, 32));
        assert_eq!(views[0].camera, None);
        assert_eq!(views[0].offset, Vec3::ZERO);
    }

    #[test]
    fn split_layouts_divide_the_frame_between_visible_cameras() {
        let world = world_with_cameras(2);
        let cameras = visible_cameras(&world);
        let columns = plan(ViewLayout::Columns, &world, 65, 32, true).unwrap();
        assert_eq!(columns.len(), 2);
        assert_eq!(columns[0].rect, ViewRect::new(0, 0, 32, 32));
        assert_eq!(columns[1].rect, ViewRect::new(32, 0, 33, 32));
        assert_eq!(columns[0].camera, Some(cameras[0]));
        assert_eq!(columns[1].camera, Some(cameras[1]));
        let rows = plan(ViewLayout::Rows, &world, 64, 33, true).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].rect, ViewRect::new(0, 0, 64, 16));
        assert_eq!(rows[1].rect, ViewRect::new(0, 16, 64, 17));
        assert_eq!(rows[0].camera, Some(cameras[0]));
        assert_eq!(rows[1].camera, Some(cameras[1]));
    }

    #[test]
    fn split_and_stereo_layouts_reject_missing_cameras_and_extents() {
        let none = world_with_cameras(0);
        assert!(plan(ViewLayout::Columns, &none, 64, 32, true).is_err());
        assert!(plan(ViewLayout::Rows, &none, 64, 32, true).is_err());
        assert!(plan(ViewLayout::Stereo { separation: 0.06 }, &none, 64, 32, true).is_err());
        let one = world_with_cameras(1);
        assert!(plan(ViewLayout::Columns, &one, 64, 32, true).is_err());
        assert!(plan(ViewLayout::Rows, &one, 64, 32, true).is_err());
        assert!(plan(ViewLayout::Columns, &one, 1, 32, true).is_err());
        assert!(
            plan(
                ViewLayout::Stereo {
                    separation: f32::NAN
                },
                &one,
                64,
                32,
                true,
            )
            .is_err()
        );
        assert!(plan(ViewLayout::Stereo { separation: 0.06 }, &one, 1, 32, true).is_err());
    }

    #[test]
    fn stereo_layout_offsets_eyes_along_camera_x() {
        let world = world_with_cameras(1);
        let camera = visible_cameras(&world)[0];
        let views = plan(
            ViewLayout::Stereo { separation: 0.064 },
            &world,
            65,
            32,
            true,
        )
        .unwrap();
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].rect, ViewRect::new(0, 0, 32, 32));
        assert_eq!(views[1].rect, ViewRect::new(32, 0, 33, 32));
        assert_eq!(views[0].camera, Some(camera));
        assert_eq!(views[1].camera, Some(camera));
        assert_eq!(views[0].offset, Vec3::new(-0.032, 0.0, 0.0));
        assert_eq!(views[1].offset, Vec3::new(0.032, 0.0, 0.0));
    }

    #[test]
    fn loading_falls_back_to_a_single_view() {
        let none = world_with_cameras(0);
        let views = plan(ViewLayout::Columns, &none, 64, 32, false).unwrap();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].camera, None);
    }

    #[test]
    fn pointer_positions_route_to_the_split_and_stereo_view_under_them() {
        let world = world_with_cameras(2);
        let columns = plan(ViewLayout::Columns, &world, 64, 32, true).unwrap();
        assert_eq!(route_pick(&columns, [3.0, 4.0]), Some(0));
        assert_eq!(route_pick(&columns, [31.5, 31.5]), Some(0));
        assert_eq!(route_pick(&columns, [32.0, 4.0]), Some(1));
        assert_eq!(route_pick(&columns, [63.9, 31.9]), Some(1));
        assert_eq!(route_pick(&columns, [-0.1, 4.0]), None);
        assert_eq!(route_pick(&columns, [64.0, 4.0]), None);
        let rows = plan(ViewLayout::Rows, &world, 64, 33, true).unwrap();
        assert_eq!(route_pick(&rows, [32.0, 15.9]), Some(0));
        assert_eq!(route_pick(&rows, [32.0, 16.0]), Some(1));
        let stereo = plan(
            ViewLayout::Stereo { separation: 0.064 },
            &world,
            65,
            32,
            true,
        )
        .unwrap();
        assert_eq!(route_pick(&stereo, [10.0, 10.0]), Some(0));
        assert_eq!(route_pick(&stereo, [32.0, 10.0]), Some(1));
        assert_eq!(route_pick(&stereo, [64.9, 31.9]), Some(1));
        assert_eq!(route_pick(&stereo, [65.0, 10.0]), None);
    }
}

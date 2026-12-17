use super::*;
use crate::camera::{Camera, Sight};
use crate::frame::{camera_for, environment_for, light_for};
use crate::light::DirectionalLight;
use crate::shadow::{self, CascadeKey, Travel};
use dome_gpu::Scissor;
use std::collections::HashSet;

pub(super) struct OutputPlan {
    pub(super) clear: bool,
    pub(super) viewport: Option<Viewport>,
    pub(super) scissor: Option<Scissor>,
}

pub(super) fn output_plan(
    target_width: u32,
    target_height: u32,
    rect: ViewRect,
    already_cleared: bool,
) -> OutputPlan {
    let full =
        rect.x == 0 && rect.y == 0 && rect.width == target_width && rect.height == target_height;
    let (viewport, scissor) = if full {
        (None, None)
    } else {
        (
            Some(Viewport::new(
                rect.x as f32,
                rect.y as f32,
                rect.width as f32,
                rect.height as f32,
            )),
            Some(Scissor::new(rect.x, rect.y, rect.width, rect.height)),
        )
    };
    OutputPlan {
        clear: !already_cleared,
        viewport,
        scissor,
    }
}

pub(super) struct ViewPlan {
    pub(super) target: Texture,
    pub(super) rect: ViewRect,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) camera: Camera,
    pub(super) light: DirectionalLight,
    pub(super) light_transform: Mat4,
    pub(super) environment: Option<Environment>,
    pub(super) environment_transform: Mat4,
    pub(super) view: View,
    pub(super) cluster: View,
    pub(super) eye: Vec3,
    pub(super) forward: Vec3,
    pub(super) vertical: f32,
    pub(super) cascades: [Cascade; CASCADE_COUNT as usize],
    pub(super) pose: Pose,
    pub(super) output_clear: bool,
    pub(super) output_viewport: Option<Viewport>,
    pub(super) output_scissor: Option<Scissor>,
}

pub(super) struct PlanRequest<'a> {
    pub(super) limit: u32,
    pub(super) jitter: Vec2,
    pub(super) drawn: u32,
    pub(super) world: &'a World,
    pub(super) phase: f32,
    pub(super) views: Vec<RenderView<'a>>,
}

pub(super) fn plan_views(
    vsm: &mut VirtualShadows,
    request: PlanRequest<'_>,
    surface: &mut Option<SurfaceFrame>,
) -> Vec<ViewPlan> {
    let PlanRequest {
        limit,
        jitter,
        drawn,
        world,
        phase,
        views,
    } = request;
    assert!(!views.is_empty(), "a frame renders at least one view");
    assert!(
        views.len() <= crate::abi::MAX_VIEWS as usize,
        "a frame renders {} views where the renderer holds {}",
        views.len(),
        crate::abi::MAX_VIEWS,
    );
    let mut cleared = HashSet::new();
    let mut plans: Vec<ViewPlan> = Vec::with_capacity(views.len());
    vsm.begin_frame();
    for (index, view) in views.into_iter().enumerate() {
        let (target, frame) = match view.target {
            Target::Texture(texture) => (texture.clone(), None),
            Target::Surface(frame) => {
                let frame = *frame;
                let target = frame.texture().clone();
                (target, Some(frame))
            }
        };
        if let Some(frame) = frame {
            assert!(
                surface.replace(frame).is_none(),
                "a frame presents one surface view",
            );
        }
        let (target_width, target_height) = (target.width(), target.height());
        let rect = view
            .rect
            .unwrap_or_else(|| ViewRect::full(target_width, target_height));
        rect.assert_within(target_width, target_height);
        let width = rect.width;
        let height = rect.height;
        let aspect = width as f32 / height as f32;
        let (camera, transform) = camera_for(world, phase, view.camera);
        let transform = if view.offset == Vec3::ZERO {
            transform
        } else {
            transform * Mat4::from_translation(view.offset)
        };
        let (light, light_transform) = light_for(world, phase, view.light);
        let (environment, environment_transform) =
            match environment_for(world, phase, view.environment) {
                Some((environment, transform)) => (Some(environment), transform),
                None => (None, Mat4::IDENTITY),
            };
        let eye = transform.translation();
        let forward = transform.rotation().rotate_vec3(-Vec3::Z).normalize();
        let vertical = crate::frame::vertical();
        let view_matrix = camera.view_jittered(transform, aspect, jitter, width, height);
        let cluster = camera.view(transform, aspect);
        let travel = Travel::of(light_transform);
        let keys: [Option<CascadeKey>; CASCADE_COUNT as usize] =
            std::array::from_fn(|at| vsm.cascade_key(index, at));
        let shared_keys: Option<[Option<CascadeKey>; CASCADE_COUNT as usize]> =
            plans.first().map(|plan| {
                let keys: [Option<CascadeKey>; CASCADE_COUNT as usize] =
                    std::array::from_fn(|at| Some(plan.cascades[at].key));
                keys
            });
        let mut cascades = shadow::cascades(
            Sight {
                camera,
                transform,
                aspect,
            },
            light,
            &travel,
            height,
            limit,
            &keys,
            index as u32,
        );
        if let Some(shared) = shared_keys {
            let candidate = shadow::cascades(
                Sight {
                    camera,
                    transform,
                    aspect,
                },
                light,
                &travel,
                height,
                limit,
                &shared,
                index as u32,
            );
            for at in 0..CASCADE_COUNT as usize {
                if candidate[at].key == shared[at].expect("a shared cascade key") {
                    cascades[at] = candidate[at];
                }
            }
        }
        vsm.note_cascades(index, &mut cascades);
        let already_cleared = !cleared.insert(target.range().identity);
        let output = output_plan(target_width, target_height, rect, already_cleared);
        let pose = Pose {
            clip: view_matrix.clip,
            eye,
            forward,
            frame: drawn,
        };
        plans.push(ViewPlan {
            target,
            rect,
            width,
            height,
            camera,
            light,
            light_transform,
            environment,
            environment_transform,
            view: view_matrix,
            cluster,
            eye,
            forward,
            vertical,
            cascades,
            pose,
            output_clear: output.clear,
            output_viewport: output.viewport,
            output_scissor: output.scissor,
        });
    }
    plans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_full_view_clears_without_explicit_viewport_or_scissor() {
        let rect = ViewRect::full(1280, 720);
        let output = output_plan(1280, 720, rect, false);
        assert!(output.clear);
        assert!(output.viewport.is_none());
        assert!(output.scissor.is_none());
    }

    #[test]
    fn split_views_share_one_clear_and_clip_to_their_rects() {
        let target = (1280, 720);
        let left = ViewRect::new(0, 0, 640, 720);
        let right = ViewRect::new(640, 0, 640, 720);
        let mut cleared = HashSet::new();
        let first = output_plan(target.0, target.1, left, !cleared.insert(1u8));
        let second = output_plan(target.0, target.1, right, !cleared.insert(1u8));
        assert!(first.clear);
        assert!(!second.clear);
        assert_eq!(first.viewport.unwrap().x, 0.0);
        assert_eq!(second.viewport.unwrap().x, 640.0);
        assert_eq!(first.scissor.unwrap().width, 640);
        assert_eq!(second.scissor.unwrap().x, 640);
    }

    #[test]
    fn separate_targets_each_clear_themselves() {
        let rect = ViewRect::full(512, 512);
        let first = output_plan(512, 512, rect, false);
        let second = output_plan(512, 512, rect, false);
        assert!(first.clear && second.clear);
        assert!(first.viewport.is_none() && second.viewport.is_none());
    }
}

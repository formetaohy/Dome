use crate::abi::{
    SHADOW_ATLAS_COLUMNS, SHADOW_CASCADE_FADE, SHADOW_CASCADES, SHADOW_DENSITY,
    SHADOW_DIRECTION_STEP, SHADOW_REFERENCE_UP_LIMIT, SHADOW_SPLIT_LAMBDA,
};
use crate::camera::Sight;
use crate::light::DirectionalLight;
use dome_math::{Mat4, Vec2, Vec3};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cascade {
    pub(crate) clip: Mat4,
    pub(crate) key: CascadeKey,
    pub(crate) split: f32,
    pub(crate) side: u32,
    pub(crate) texel: f32,
    pub(crate) depth_span: f32,
    pub(crate) atlas_origin: Vec2,
    pub(crate) atlas_scale: f32,
    pub(crate) atlas_texel: f32,
    pub(crate) pages_x: u32,
    pub(crate) base: u32,
    pub(crate) generation: u32,
}

pub(crate) const CASCADE_PAGE_STRIDE: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct CascadeKey {
    pub(crate) direction: [i32; 3],
    pub(crate) cells: [i32; 3],
    pub(crate) radius_log2: i32,
    pub(crate) side: u32,
}

struct Framed {
    travel: Travel,
    direction: [i32; 3],
}

pub(crate) struct Travel {
    travel: Vec3,
    right: Vec3,
    up: Vec3,
}

impl Travel {
    pub(crate) fn of(light_transform: Mat4) -> Self {
        let travel = light_transform.rotation().rotate_vec3(-Vec3::Z).normalize();
        Self::framed(travel)
    }

    fn quantized(&self) -> Framed {
        let cells = [
            lattice(self.travel.x),
            lattice(self.travel.y),
            lattice(self.travel.z),
        ];
        let direction = Vec3::new(
            cells[0] as f32 * SHADOW_DIRECTION_STEP,
            cells[1] as f32 * SHADOW_DIRECTION_STEP,
            cells[2] as f32 * SHADOW_DIRECTION_STEP,
        )
        .normalize();
        Framed {
            travel: Self::framed(direction),
            direction: cells,
        }
    }

    fn framed(travel: Vec3) -> Self {
        let reference = if travel.y.abs() < SHADOW_REFERENCE_UP_LIMIT {
            Vec3::Y
        } else {
            Vec3::Z
        };
        let right = travel.cross(reference).normalize();
        Self {
            travel,
            right,
            up: right.cross(travel),
        }
    }

    pub(crate) fn direction(&self) -> Vec3 {
        self.travel
    }
}

fn lattice(component: f32) -> i32 {
    (component / SHADOW_DIRECTION_STEP).round_ties_even() as i32
}

#[derive(Clone, Copy)]
struct Fit {
    center_depth: f32,
    radius: f32,
    radius_log2: i32,
    side: u32,
    base: u32,
    pages_x: u32,
}

pub(crate) struct CascadeRequest<'a> {
    pub(crate) sight: Sight,
    pub(crate) light: DirectionalLight,
    pub(crate) travel: &'a Travel,
    pub(crate) spread: f32,
    pub(crate) height: u32,
    pub(crate) limit: u32,
    pub(crate) previous: &'a [Option<CascadeKey>; SHADOW_CASCADES as usize],
    pub(crate) slot: u32,
}

pub(crate) fn cascades_within(request: CascadeRequest<'_>) -> [Cascade; SHADOW_CASCADES as usize] {
    let CascadeRequest {
        sight,
        light,
        travel,
        spread,
        height,
        limit,
        previous,
        slot,
    } = request;
    let Sight {
        camera,
        transform,
        aspect,
    } = sight;
    assert!(
        spread.is_finite() && spread >= 0.0,
        "a shared shadow group spreads {spread} over no sphere",
    );
    assert!(
        light.shadow_distance.is_finite() && light.shadow_distance > camera.near,
        "a light whose shadow reaches {} cannot cover a camera near plane of {}",
        light.shadow_distance,
        camera.near,
    );
    let reach = camera.far.min(light.shadow_distance);
    let eye = transform.translation();
    let forward = transform.rotation().rotate_vec3(-Vec3::Z).normalize();
    let mut splits = [0.0f32; SHADOW_CASCADES as usize + 1];
    splits[0] = camera.near;
    for (index, split) in splits.iter_mut().enumerate().skip(1) {
        let ratio = index as f32 / SHADOW_CASCADES as f32;
        let logarithmic = camera.near * (reach / camera.near).powf(ratio);
        let uniform = camera.near + (reach - camera.near) * ratio;
        *split = SHADOW_SPLIT_LAMBDA * logarithmic + (1.0 - SHADOW_SPLIT_LAMBDA) * uniform;
    }
    let tan_vertical = (camera.vertical_fov * 0.5).tan();
    let tan_horizontal = tan_vertical * aspect;
    let corner = (tan_vertical * tan_vertical + tan_horizontal * tan_horizontal).sqrt();
    let fits: [Fit; SHADOW_CASCADES as usize] = std::array::from_fn(|index| {
        let span = splits[index + 1] - splits[index];
        let near = (splits[index] - SHADOW_CASCADE_FADE * span).max(camera.near);
        let far = splits[index + 1];
        let near_radius = corner * near;
        let far_radius = corner * far;
        let center_depth = (near + far) * 0.5
            + (far_radius * far_radius - near_radius * near_radius) / (2.0 * (far - near));
        let radius = ((center_depth - near).powi(2) + near_radius * near_radius).sqrt() + spread;
        assert!(
            radius > 0.0 && radius.is_finite(),
            "cascade {index} of {near} to {far} bounds no sphere",
        );
        Fit {
            center_depth,
            radius,
            radius_log2: radius.log2().ceil() as i32,
            side: 0,
            base: 0,
            pages_x: 0,
        }
    });
    let sides = sides_of(&fits, tan_vertical, height, limit);
    let mut fits = fits;
    for (index, fit) in fits.iter_mut().enumerate() {
        fit.side = sides[index];
        fit.base = (slot * SHADOW_CASCADES + index as u32) * CASCADE_PAGE_STRIDE;
        fit.pages_x = sides[index].div_ceil(crate::abi::PAGE_TEXELS).max(1);
    }
    let quantized = travel.quantized();
    std::array::from_fn(|index| {
        let fit = fits[index];
        volume(
            eye + forward * fit.center_depth,
            fit,
            &quantized,
            previous[index],
            splits[index + 1],
        )
    })
}

pub(crate) fn probe(center: Vec3, radius: f32, travel: &Travel, split: f32) -> Cascade {
    assert!(
        radius > 0.0 && radius.is_finite(),
        "a probe of radius {radius} bounds no shadow volume",
    );
    let quantized = travel.quantized();
    volume(
        center,
        Fit {
            center_depth: 0.0,
            radius,
            radius_log2: radius.log2().ceil() as i32,
            side: crate::abi::CAPTURE_SHADOW_SIDE,
            base: 0,
            pages_x: 0,
        },
        &quantized,
        None,
        split,
    )
}

fn sides_of(
    fits: &[Fit; SHADOW_CASCADES as usize],
    tan_vertical: f32,
    height: u32,
    limit: u32,
) -> [u32; SHADOW_CASCADES as usize] {
    let cap = crate::abi::SHADOW_SIDE_MAX
        .min(limit / SHADOW_ATLAS_COLUMNS)
        .max(4);
    std::array::from_fn(|index| {
        let fit = fits[index];
        let quantized = (fit.radius_log2 as f32).exp2();
        let footprint = SHADOW_DENSITY * 2.0 * fit.center_depth * tan_vertical / height as f32;
        let cells = (2.0 * quantized
            + (4.0 * quantized * quantized + 16.0 * quantized * footprint).sqrt())
            / (8.0 * footprint);
        assert!(
            cells.is_finite(),
            "cascade {index} of a {height} pixel frame resolves to no finite density",
        );
        (cells.ceil() as u32).saturating_mul(4).clamp(4, cap)
    })
}

fn volume(
    center: Vec3,
    fit: Fit,
    framed: &Framed,
    previous: Option<CascadeKey>,
    split: f32,
) -> Cascade {
    let side = fit.side;
    let base = fit.base;
    let pages_x = fit.pages_x;
    let radius_log2 = fit.radius_log2;
    let direction = framed.direction;
    let travel = &framed.travel;
    let quantized = (radius_log2 as f32).exp2();
    let unit = 4.0 * quantized / side as f32;
    let exact = Vec3::new(
        travel.right.dot(center),
        travel.up.dot(center),
        travel.travel.dot(center),
    );
    let lattice = |held: [i32; 3]| {
        Vec3::new(
            held[0] as f32 * unit,
            held[1] as f32 * unit,
            held[2] as f32 * unit,
        )
    };
    let extent = quantized + 0.5 * unit;
    let covered = |held: [i32; 3]| {
        let cell = lattice(held);
        (exact.x - cell.x).abs() + fit.radius <= extent
            && (exact.y - cell.y).abs() + fit.radius <= extent
            && (exact.z - cell.z).abs() + fit.radius <= quantized * 2.0 + 0.5 * unit
    };
    let mut cells = [
        (exact.x / unit).round_ties_even() as i32,
        (exact.y / unit).round_ties_even() as i32,
        (exact.z / unit).round_ties_even() as i32,
    ];
    if let Some(held) = previous
        && held.direction == direction
        && held.radius_log2 == radius_log2
        && held.side == side
        && covered(held.cells)
    {
        cells = held.cells;
    }
    let held = lattice(cells);
    let span = (side as f32 + 1.0) * unit;
    let eye = center
        - travel.right * (exact.x - held.x)
        - travel.up * (exact.y - held.y)
        - travel.travel * (exact.z - (held.z - 2.0 * quantized - 0.5 * unit));
    let view = Mat4::look_at(eye, eye + travel.travel, travel.up);
    let projection = Mat4::orthographic(-extent, extent, -extent, extent, 0.0, span);
    let clip = projection * view;
    Cascade {
        clip,
        key: CascadeKey {
            direction,
            cells,
            radius_log2,
            side,
        },
        split,
        side,
        texel: 2.0 * extent / side as f32,
        depth_span: span,
        atlas_origin: Vec2::ZERO,
        atlas_scale: 1.0,
        atlas_texel: 1.0 / side as f32,
        pages_x,
        base,
        generation: 0,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::MAX_VIEWS;
    use dome_math::Vec2;

    fn sample_light() -> DirectionalLight {
        DirectionalLight {
            color: Vec3::ONE,
            intensity: 1.0,
            shadow_distance: 100.0,
        }
    }

    #[test]
    fn cascades_reserve_disjoint_virtual_pages_per_view() {
        let sight = Sight {
            camera: crate::camera::Camera::new(1.0, 0.1, 100.0),
            transform: Mat4::IDENTITY,
            aspect: 16.0 / 9.0,
        };
        let light = sample_light();
        let travel = Travel::of(Mat4::IDENTITY);
        let previous = [None; SHADOW_CASCADES as usize];
        let first = cascades_within(CascadeRequest {
            sight,
            light,
            travel: &travel,
            spread: 0.0,
            height: 720,
            limit: 8192,
            previous: &previous,
            slot: 0,
        });
        let second = cascades_within(CascadeRequest {
            sight,
            light,
            travel: &travel,
            spread: 0.0,
            height: 720,
            limit: 8192,
            previous: &previous,
            slot: 1,
        });
        for at in 0..SHADOW_CASCADES as usize {
            assert_eq!(first[at].base, at as u32 * CASCADE_PAGE_STRIDE);
            assert_eq!(
                second[at].base,
                (SHADOW_CASCADES as usize + at) as u32 * CASCADE_PAGE_STRIDE,
            );
            assert!(
                second[at].base < crate::abi::POINT_PAGE_BASE,
                "a view of {MAX_VIEWS} reserves cascade pages inside the virtual pool",
            );
        }
        for (at, cascade) in first.iter().enumerate() {
            for (other, held) in second.iter().enumerate() {
                assert_ne!(cascade.base, held.base, "cascade {at} against {other}");
            }
        }
        let _ = Vec2::ZERO;
    }
}

use crate::abi::{
    SHADOW_ATLAS_COLUMNS, SHADOW_CASCADE_FADE, SHADOW_CASCADES, SHADOW_DENSITY,
    SHADOW_DIRECTION_STEP, SHADOW_OCCLUDER_FRACTION, SHADOW_REFERENCE_UP_LIMIT,
    SHADOW_SPLIT_LAMBDA,
};
use crate::camera::Sight;
use crate::light::DirectionalLight;
use dome_math::{Mat4, Transform, Vec2, Vec3};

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
    pub(crate) occluder: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub(crate) fn of(light_transform: Transform) -> Self {
        let travel = light_transform.rotation.rotate_vec3(-Vec3::Z).normalize();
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
}

pub(crate) fn cascades(
    sight: Sight,
    light: DirectionalLight,
    travel: &Travel,
    height: u32,
    limit: u32,
    previous: &[Option<CascadeKey>; SHADOW_CASCADES as usize],
) -> ([Cascade; SHADOW_CASCADES as usize], ShadowAtlas) {
    let Sight {
        camera,
        transform,
        aspect,
    } = sight;
    assert!(
        light.shadow_distance.is_finite() && light.shadow_distance > camera.near,
        "a light whose shadow reaches {} cannot cover a camera near plane of {}",
        light.shadow_distance,
        camera.near,
    );
    let reach = camera.far.min(light.shadow_distance);
    let eye = transform.translation;
    let forward = transform.rotation.rotate_vec3(-Vec3::Z).normalize();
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
        let radius = ((center_depth - near).powi(2) + near_radius * near_radius).sqrt();
        assert!(
            radius > 0.0 && radius.is_finite(),
            "cascade {index} of {near} to {far} bounds no sphere",
        );
        Fit {
            center_depth,
            radius,
            radius_log2: radius.log2().ceil() as i32,
        }
    });
    let sides = sides_of(&fits, tan_vertical, height, limit);
    let atlas = atlas_of(&sides);
    let shadow_atlas = ShadowAtlas {
        side: atlas.side,
        sides,
    };
    let quantized = travel.quantized();
    let cascades = std::array::from_fn(|index| {
        let fit = fits[index];
        volume(
            eye + forward * fit.center_depth,
            fit,
            &quantized,
            sides[index],
            atlas.tiles[index],
            previous[index],
            splits[index + 1],
        )
    });
    (cascades, shadow_atlas)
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
        },
        &quantized,
        crate::abi::CAPTURE_SHADOW_SIDE,
        Atlas {
            origin: Vec2::ZERO,
            scale: 1.0,
        },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShadowAtlas {
    side: u32,
    sides: [u32; SHADOW_CASCADES as usize],
}

impl ShadowAtlas {
    pub(crate) const PLACEHOLDER: Self = Self {
        side: 1,
        sides: [1; SHADOW_CASCADES as usize],
    };

    pub(crate) fn side(&self) -> u32 {
        self.side
    }
}

struct Layout {
    side: u32,
    tiles: [Atlas; SHADOW_CASCADES as usize],
}

fn atlas_of(sides: &[u32; SHADOW_CASCADES as usize]) -> Layout {
    let columns = SHADOW_ATLAS_COLUMNS as usize;
    let rows = sides.len() / columns;
    let mut origin = [(0u32, 0u32); SHADOW_CASCADES as usize];
    let mut width = 0u32;
    let mut height = 0u32;
    for row in 0..rows {
        let mut at = 0u32;
        let mut tall = 0u32;
        for column in 0..columns {
            let tile = row * columns + column;
            origin[tile] = (at, height);
            at += sides[tile];
            tall = tall.max(sides[tile]);
        }
        width = width.max(at);
        height += tall;
    }
    let side = width.max(height);
    Layout {
        side,
        tiles: std::array::from_fn(|tile| Atlas {
            origin: Vec2::new(
                origin[tile].0 as f32 / side as f32,
                origin[tile].1 as f32 / side as f32,
            ),
            scale: sides[tile] as f32 / side as f32,
        }),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Atlas {
    pub(crate) origin: Vec2,
    pub(crate) scale: f32,
}

fn volume(
    center: Vec3,
    fit: Fit,
    framed: &Framed,
    side: u32,
    atlas: Atlas,
    previous: Option<CascadeKey>,
    split: f32,
) -> Cascade {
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
        atlas_origin: atlas.origin,
        atlas_scale: atlas.scale,
        atlas_texel: atlas.scale / side as f32,
        occluder: 2.0 * extent * SHADOW_OCCLUDER_FRACTION,
    }
}

use dome_math::{Mat4, Vec3};

const MIN_DISTANCE: f32 = 1.0;
const MAX_DISTANCE: f32 = 50.0;
const NEAR_CUTOFF: f32 = 18_000.0;
const FAR_CUTOFF: f32 = 1_200.0;

pub(crate) struct Listener {
    position: Vec3,
    right: Vec3,
}

impl Listener {
    pub(crate) fn of(transform: &Mat4) -> Self {
        Self {
            position: transform.translation(),
            right: transform.rotation().rotate_vec3(Vec3::X),
        }
    }
}

pub(crate) fn place(
    listener: Option<&Listener>,
    position: Option<Vec3>,
    gain: f32,
    min_distance: f32,
    max_distance: f32,
    spatial: bool,
) -> (f32, f32, f32) {
    if !spatial {
        return (gain, 0.0, f32::INFINITY);
    }
    let (Some(listener), Some(position)) = (listener, position) else {
        return (0.0, 0.0, f32::INFINITY);
    };
    let distance = listener.position.distance(position);
    let min_distance = if min_distance > 0.0 {
        min_distance
    } else {
        MIN_DISTANCE
    };
    let max_distance = if max_distance > min_distance {
        max_distance
    } else {
        min_distance + MAX_DISTANCE
    };
    let attenuation = if distance <= min_distance {
        1.0
    } else if distance >= max_distance {
        0.0
    } else {
        let falloff = (distance - min_distance) / (max_distance - min_distance);
        (min_distance / distance) * (1.0 - falloff * falloff)
    };
    let direction = position - listener.position;
    let pan = if direction.length_squared() > f32::EPSILON {
        direction.normalize().dot(listener.right).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let cutoff = if distance <= min_distance {
        f32::INFINITY
    } else {
        let falloff = ((distance - min_distance) / (max_distance - min_distance))
            .clamp(0.0, 1.0)
            .sqrt();
        NEAR_CUTOFF + (FAR_CUTOFF - NEAR_CUTOFF) * falloff
    };
    (gain * attenuation, pan, cutoff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spatial_source_without_a_listener_is_silent() {
        let placed = place(None, Some(Vec3::X), 2.0, 0.0, 0.0, true);
        assert_eq!(placed, (0.0, 0.0, f32::INFINITY));
        let placed = place(
            Some(&Listener::of(&Mat4::IDENTITY)),
            None,
            2.0,
            0.0,
            0.0,
            true,
        );
        assert_eq!(placed, (0.0, 0.0, f32::INFINITY));
    }

    #[test]
    fn a_non_spatial_source_plays_without_a_listener() {
        assert_eq!(
            place(None, None, 2.0, 0.0, 0.0, false),
            (2.0, 0.0, f32::INFINITY)
        );
        let listener = Listener::of(&Mat4::IDENTITY);
        assert_eq!(
            place(Some(&listener), None, 2.0, 0.0, 0.0, false),
            (2.0, 0.0, f32::INFINITY)
        );
    }

    #[test]
    fn a_spatial_source_at_the_listener_plays_at_full_gain() {
        let listener = Listener::of(&Mat4::IDENTITY);
        let (gain, pan, _) = place(Some(&listener), Some(Vec3::ZERO), 2.0, 0.0, 0.0, true);
        assert_eq!(gain, 2.0);
        assert_eq!(pan, 0.0);
    }

    #[test]
    fn a_spatial_source_to_the_right_pans_right_and_attenuates() {
        let listener = Listener::of(&Mat4::IDENTITY);
        let (gain, pan, _) = place(
            Some(&listener),
            Some(Vec3::new(10.0, 0.0, 0.0)),
            2.0,
            0.0,
            0.0,
            true,
        );
        assert_eq!(pan, 1.0);
        assert!((gain - 0.19352).abs() < 1e-4, "{gain}");
    }
}

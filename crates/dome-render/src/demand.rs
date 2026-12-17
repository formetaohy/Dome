use crate::material::Material;
use crate::view::View;
use dome_math::Vec3;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaterialDemand {
    visible: Vec<Material>,
    prefetch: Vec<Material>,
}

impl MaterialDemand {
    pub fn visible(&self) -> &[Material] {
        &self.visible
    }

    pub fn prefetch(&self) -> &[Material] {
        &self.prefetch
    }
}

pub(crate) fn classify(
    views: &[(&View, f32, Vec3)],
    instances: &[(Material, Vec3, f32)],
) -> MaterialDemand {
    let mut visible = BTreeSet::new();
    let mut prefetch = BTreeSet::new();
    for &(material, center, radius) in instances {
        let mut seen = false;
        let mut near = false;
        for &(view, margin, motion) in views {
            let inside = view.planes.iter().all(|plane| {
                plane.x * center.x + plane.y * center.y + plane.z * center.z + plane.w > -radius
            });
            if inside {
                seen = true;
                break;
            }
            let reach = radius + margin;
            let approaching = view.planes.iter().all(|plane| {
                plane.x * center.x + plane.y * center.y + plane.z * center.z + plane.w > -reach
            });
            let predicted = motion != Vec3::ZERO
                && view.planes.iter().all(|plane| {
                    let shift = plane.x * motion.x + plane.y * motion.y + plane.z * motion.z;
                    plane.x * center.x + plane.y * center.y + plane.z * center.z + plane.w - shift
                        > -reach
                });
            near |= approaching || predicted;
        }
        if seen {
            visible.insert(material);
        } else if near {
            prefetch.insert(material);
        }
    }
    for material in &visible {
        prefetch.remove(material);
    }
    MaterialDemand {
        visible: visible.into_iter().collect(),
        prefetch: prefetch.into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use dome_math::{Mat4, Quat, Vec3};

    fn view() -> View {
        Camera::new(1.0, 0.1, 100.0).view(Mat4::IDENTITY, 1.0)
    }

    fn simulated(index: u32) -> Material {
        Material::simulated(index, 1, u64::from(index))
    }

    #[test]
    fn visible_instances_are_needed_and_approaching_ones_prefetch() {
        let camera = view();
        let front = simulated(1);
        let behind = simulated(2);
        let far = simulated(3);
        let demand = classify(
            &[(&camera, 10.0, Vec3::ZERO)],
            &[
                (front, Vec3::new(0.0, 0.0, -5.0), 1.0),
                (behind, Vec3::new(0.0, 0.0, 5.0), 1.0),
                (far, Vec3::new(0.0, 0.0, 40.0), 1.0),
            ],
        );
        assert_eq!(demand.visible(), [front]);
        assert_eq!(demand.prefetch(), [behind]);
    }

    #[test]
    fn camera_motion_predicts_prefetch_ahead_of_the_view() {
        let camera = view();
        let ahead = simulated(1);
        let behind = simulated(2);
        let instances = [
            (ahead, Vec3::new(12.0, 0.0, -5.0), 0.5),
            (behind, Vec3::new(-12.0, 0.0, -5.0), 0.5),
        ];
        let still = classify(&[(&camera, 0.0, Vec3::ZERO)], &instances);
        assert!(still.visible().is_empty());
        assert!(still.prefetch().is_empty());
        let moving = classify(&[(&camera, 0.0, Vec3::new(12.0, 0.0, 0.0))], &instances);
        assert!(moving.visible().is_empty());
        assert_eq!(moving.prefetch(), [ahead]);
    }

    #[test]
    fn each_view_demands_its_own_materials() {
        let forward = view();
        let backward = Camera::new(1.0, 0.1, 100.0).view(
            Mat4::from_quat(Quat::from_rotation_y(std::f32::consts::PI)),
            1.0,
        );
        let front = simulated(1);
        let back = simulated(2);
        let instances = [
            (front, Vec3::new(0.0, 0.0, -5.0), 1.0),
            (back, Vec3::new(0.0, 0.0, 5.0), 1.0),
        ];
        let demand = classify(
            &[(&forward, 0.0, Vec3::ZERO), (&backward, 0.0, Vec3::ZERO)],
            &instances,
        );
        assert_eq!(demand.visible(), [front, back]);
        let single = classify(&[(&forward, 0.0, Vec3::ZERO)], &instances);
        assert_eq!(single.visible(), [front]);
        assert!(single.prefetch().is_empty());
    }

    #[test]
    fn demand_is_sorted_and_deduplicated() {
        let camera = view();
        let first = simulated(4);
        let second = simulated(2);
        let demand = classify(
            &[(&camera, 0.0, Vec3::ZERO)],
            &[
                (first, Vec3::new(0.0, 0.0, -4.0), 1.0),
                (second, Vec3::new(0.0, 0.0, -6.0), 1.0),
                (first, Vec3::new(0.2, 0.0, -5.0), 1.0),
            ],
        );
        assert_eq!(demand.visible(), [second, first]);
    }
}

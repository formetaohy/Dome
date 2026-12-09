use dome_ecs::Entity;
use dome_math::Vec3;

pub(crate) type ContactKey = (Entity, Entity, Entity, Entity, u64);

#[derive(Clone, Copy)]
pub(crate) struct CachedPoint {
    pub normal: Vec3,
    pub tangent: [Vec3; 2],
    pub normal_impulse: f32,
    pub tangent_impulse: [f32; 2],
}

struct Held {
    key: ContactKey,
    point: CachedPoint,
    used: bool,
}

#[derive(Default)]
pub(crate) struct ContactCache {
    points: Vec<Held>,
    next: Vec<Held>,
}

impl ContactCache {
    pub(crate) fn forget(&mut self, entity: Entity) {
        self.points
            .retain(|held| held.key.0 != entity && held.key.1 != entity);
    }

    pub(crate) fn take(
        &mut self,
        first: Entity,
        second: Entity,
        first_part: Entity,
        second_part: Entity,
        feature: u64,
    ) -> Option<CachedPoint> {
        let key = contact_key(first, second, first_part, second_part, feature);
        let at = self
            .points
            .binary_search_by(|held| held.key.cmp(&key))
            .ok()?;
        let held = &mut self.points[at];
        if held.used {
            return None;
        }
        held.used = true;
        Some(held.point)
    }

    pub(crate) fn begin(&mut self) {
        self.next.clear();
    }

    pub(crate) fn record(
        &mut self,
        first: Entity,
        second: Entity,
        first_part: Entity,
        second_part: Entity,
        points: impl IntoIterator<Item = (u64, CachedPoint)>,
    ) {
        for (feature, point) in points {
            self.next.push(Held {
                key: contact_key(first, second, first_part, second_part, feature),
                point,
                used: false,
            });
        }
    }

    pub(crate) fn settle(&mut self) {
        self.next.sort_unstable_by_key(|held| held.key);
        self.next.dedup_by(|held, before| held.key == before.key);
        std::mem::swap(&mut self.points, &mut self.next);
    }
}

pub(crate) fn contact_key(
    first: Entity,
    second: Entity,
    first_part: Entity,
    second_part: Entity,
    feature: u64,
) -> ContactKey {
    if first <= second {
        (first, second, first_part, second_part, feature)
    } else {
        (second, first, second_part, first_part, feature)
    }
}

pub(crate) fn key(first: Entity, second: Entity) -> (Entity, Entity) {
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}

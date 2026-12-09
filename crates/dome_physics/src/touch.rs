use crate::body::Body;
use crate::contact::{self, Manifold};
use crate::contacts;
use crate::part::Reach;
use crate::solid::Solid;
use crate::solver::{self, Contact};
use dome_ecs::Entity;

#[derive(Clone, Copy)]
pub(crate) struct Window {
    pub(crate) gap: f32,
    pub(crate) delta: f32,
}

impl Window {
    pub(crate) fn of(bodies: &[Body], first: usize, second: usize, delta: f32) -> Self {
        Self {
            gap: (bodies[first].travel.linear - bodies[second].travel.linear).length()
                + bodies[first].travel.angular
                + bodies[second].travel.angular
                + contact::CONTACT_GAP,
            delta,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Touch {
    first: Entity,
    second: Entity,
    sensor: bool,
}

impl Touch {
    pub(crate) fn solid(
        held: &Reach,
        other: &Reach,
        couple: (Entity, Entity),
        window: Window,
        manifolds: &mut Vec<Manifold>,
    ) -> Option<Self> {
        manifolds.clear();
        contact::collide(&held.solid, &other.solid, window.gap, manifolds);
        manifolds
            .iter()
            .any(|manifold| {
                manifold
                    .points
                    .iter()
                    .any(|point| point.separation <= solver::LINEAR_SLOP)
            })
            .then_some(Self {
                first: couple.0,
                second: couple.1,
                sensor: false,
            })
    }

    pub(crate) fn sensor(
        bodies: &[Body],
        first: usize,
        second: usize,
        held: &Reach,
        other: &Reach,
        window: Window,
        manifolds: &mut Vec<Manifold>,
    ) -> Option<Self> {
        let couple = contacts::key(bodies[first].entity, bodies[second].entity);
        triggered(
            bodies,
            first,
            second,
            &held.solid,
            &other.solid,
            window,
            manifolds,
        )
        .then_some(Self {
            first: couple.0,
            second: couple.1,
            sensor: true,
        })
    }

    pub(crate) fn revived(
        couple: (Entity, Entity),
        contacts: &[Contact],
        bodies: &[Body],
    ) -> Option<Self> {
        contacts
            .iter()
            .any(|held| held.live_touching(bodies))
            .then_some(Self {
                first: couple.0,
                second: couple.1,
                sensor: false,
            })
    }

    pub(crate) fn first(&self) -> Entity {
        self.first
    }

    pub(crate) fn second(&self) -> Entity {
        self.second
    }

    pub(crate) fn senses(&self) -> bool {
        self.sensor
    }

    pub(crate) fn couple(&self) -> (Entity, Entity) {
        (self.first, self.second)
    }
}

impl Ord for Touch {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.first, self.second, self.sensor).cmp(&(other.first, other.second, other.sensor))
    }
}

impl PartialOrd for Touch {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn triggered(
    bodies: &[Body],
    first: usize,
    second: usize,
    held_solid: &Solid,
    other_solid: &Solid,
    window: Window,
    manifolds: &mut Vec<Manifold>,
) -> bool {
    if contact::intersects(held_solid, other_solid) {
        return true;
    }
    manifolds.clear();
    contact::collide(held_solid, other_solid, window.gap, manifolds);
    manifolds.iter().any(|manifold| {
        manifold.points.iter().any(|point| {
            if point.separation <= 0.0 {
                return true;
            }
            let relative = bodies[second].point_velocity(point.position - bodies[second].position)
                - bodies[first].point_velocity(point.position - bodies[first].position);
            -relative.dot(manifold.normal) * window.delta > point.separation - solver::LINEAR_SLOP
        })
    })
}

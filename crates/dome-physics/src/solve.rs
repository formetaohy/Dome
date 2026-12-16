use crate::Joint;
use crate::body::Body;
use crate::joint_solver::{self, JointConstraint};
use crate::link::JointBodies;
use crate::solver::{self, Contact};
use dome_ecs::WorldView;
use dome_ecs::{State, StateHasher};

#[derive(Default)]
pub(crate) struct Solve {
    constraints: Vec<JointConstraint>,
    joints: Vec<(dome_ecs::Entity, Joint)>,
}

impl Solve {
    pub(crate) fn prepare(
        &mut self,
        bodies: &[Body],
        contacts: &mut [Contact],
        joints: &[JointBodies],
    ) {
        self.constraints.clear();
        self.joints.clear();
        for (entity, joint, first, second) in joints {
            if bodies[*first].moving() || bodies[*second].moving() {
                self.constraints
                    .push(joint_solver::prepare(*first, *second, *joint, bodies));
                self.joints.push((*entity, *joint));
            }
        }
        solver::prepare(bodies, contacts);
    }

    pub(crate) fn warm(&mut self, bodies: &mut [Body], contacts: &mut [Contact]) {
        solver::warm_start(bodies, contacts);
        joint_solver::warm_start(bodies, &self.constraints);
    }

    pub(crate) fn impact(&mut self, bodies: &mut [Body], contacts: &mut [Contact], delta: f32) {
        solver::impact(bodies, contacts, delta);
    }

    pub(crate) fn iterate(
        &mut self,
        bodies: &mut [Body],
        contacts: &mut [Contact],
        delta: f32,
        forward: bool,
    ) {
        solver::solve(bodies, contacts, delta, forward);
        joint_solver::solve_velocity(bodies, &mut self.constraints, delta);
    }

    pub(crate) fn separate(&mut self, bodies: &mut [Body], contacts: &[Contact], budget: f32) {
        solver::separate(bodies, contacts, budget);
        joint_solver::settle(bodies, &mut self.constraints, budget);
    }

    pub(crate) fn bounce(&mut self, bodies: &mut [Body], contacts: &[Contact]) {
        solver::bounce(bodies, contacts);
    }

    pub(crate) fn store(&mut self, world: &mut WorldView) {
        for at in 0..self.constraints.len() {
            let (entity, mut joint) = self.joints[at];
            joint.set_cache(self.constraints[at].cache());
            world.insert(entity, joint);
        }
    }
}

impl State for Solve {
    fn feed_state(&self, state: &mut StateHasher) {
        self.constraints.feed_state(state);
        self.joints.feed_state(state);
    }
}

#[cfg(test)]
impl Solve {
    pub(crate) fn perturb(&mut self, first: dome_ecs::Entity, second: dome_ecs::Entity) {
        self.joints.push((
            first,
            Joint::distance(
                second,
                dome_math::Vec3::ZERO,
                dome_math::Vec3::new(0.0, 0.0, 1.0),
                1.0,
            ),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::joint_solver::state_tests::sample_constraint;
    use crate::state::digest_state;
    use crate::step::state_tests::{fixture, solve_of};
    use dome_ecs::World;

    #[test]
    fn every_solve_cache_field_reaches_the_digest() {
        let before = {
            let (_, mut simulation) = fixture();
            digest_state(solve_of(&mut simulation))
        };
        let (_, mut simulation) = fixture();
        solve_of(&mut simulation)
            .constraints
            .push(sample_constraint());
        assert_ne!(
            before,
            digest_state(solve_of(&mut simulation)),
            "constraints"
        );
        let (_, mut simulation) = fixture();
        let mut world = World::new();
        let first = world.spawn();
        let second = world.spawn();
        solve_of(&mut simulation).joints.push((
            first,
            Joint::distance(second, dome_math::Vec3::ZERO, dome_math::Vec3::Y, 1.0),
        ));
        assert_ne!(before, digest_state(solve_of(&mut simulation)), "joints");
    }
}

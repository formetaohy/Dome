use crate::Joint;
use crate::body::Body;
use crate::joint_solver::{self, JointConstraint};
use crate::link::JointBodies;
use crate::solver::{self, Contact};
use dome_ecs::World;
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

    pub(crate) fn store(&mut self, world: &mut World) {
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

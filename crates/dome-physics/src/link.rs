use crate::Joint;
use crate::assembly;
use crate::body::Body;
use dome_ecs::Entity;
use dome_ecs::{State, StateHasher};

pub(crate) type JointBodies = (Entity, Joint, usize, usize);

#[derive(Default)]
pub(crate) struct Link {
    driven: Vec<bool>,
    adjacency: Vec<Vec<usize>>,
    pending: Vec<usize>,
    links: Vec<(usize, usize)>,
}

impl Link {
    pub(crate) fn drive(&mut self, bodies: &mut [Body], joints: &[JointBodies]) {
        assembly::drive(bodies, joints, &mut self.driven);
    }

    pub(crate) fn driven(&self) -> &[bool] {
        &self.driven
    }

    pub(crate) fn wake_joints(&mut self, bodies: &mut [Body], joints: &[JointBodies]) {
        assembly::adjacent_joints(bodies.len(), joints, &mut self.adjacency);
        assembly::propagate(bodies, &self.adjacency, &mut self.pending);
    }

    pub(crate) fn gather(
        &mut self,
        joints: &[JointBodies],
        touching: impl Iterator<Item = (usize, usize)>,
    ) {
        self.links.clear();
        self.links.extend(touching);
        self.links
            .extend(joints.iter().map(|(_, _, first, second)| (*first, *second)));
    }

    pub(crate) fn connect(&mut self, count: usize) {
        assembly::adjacent_links(count, &self.links, &mut self.adjacency);
    }

    pub(crate) fn adjacency(&self) -> &[Vec<usize>] {
        &self.adjacency
    }

    pub(crate) fn wake_links(&mut self, bodies: &mut [Body]) {
        assembly::propagate(bodies, &self.adjacency, &mut self.pending);
    }
}

impl State for Link {
    fn feed_state(&self, state: &mut StateHasher) {
        self.driven.feed_state(state);
        self.adjacency.feed_state(state);
        self.pending.as_slice().feed_state(state);
        self.links.feed_state(state);
    }
}

#[cfg(test)]
impl Link {
    pub(crate) fn perturb(&mut self) {
        self.pending.push(usize::MAX);
    }
}

use crate::Joint;
use crate::assembly;
use crate::body::{Body, BodyKind};
use dome_ecs::Entity;

pub(crate) type JointBodies = (Entity, Joint, usize, usize);

#[derive(Default)]
pub(crate) struct Link {
    driven: Vec<bool>,
    adjacency: Vec<Vec<usize>>,
    pending: Vec<usize>,
    links: Vec<(usize, usize)>,
    levels: Vec<u32>,
    frontier: Vec<usize>,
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

    pub(crate) fn wake_links(&mut self, bodies: &mut [Body]) {
        assembly::adjacent_links(bodies.len(), &self.links, &mut self.adjacency);
        assembly::propagate(bodies, &self.adjacency, &mut self.pending);
    }

    pub(crate) fn links(&self) -> &[(usize, usize)] {
        &self.links
    }

    pub(crate) fn level(&mut self, bodies: &[Body]) {
        self.levels.clear();
        self.levels.resize(bodies.len(), u32::MAX);
        self.frontier.clear();
        for (at, body) in bodies.iter().enumerate() {
            if body.rigid.kind == BodyKind::Dynamic {
                continue;
            }
            self.levels[at] = 0;
            self.frontier.push(at);
        }
        let mut head = 0;
        while head < self.frontier.len() {
            let at = self.frontier[head];
            head += 1;
            let next = self.levels[at] + 1;
            for other in &self.adjacency[at] {
                if self.levels[*other] == u32::MAX {
                    self.levels[*other] = next;
                    self.frontier.push(*other);
                }
            }
        }
        self.frontier.clear();
    }

    pub(crate) fn levels(&self) -> &[u32] {
        &self.levels
    }
}

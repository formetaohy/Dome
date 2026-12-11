use crate::Joint;
use crate::adjacency::{Adjacency, Pairs};
use crate::assembly;
use crate::body::Body;
use crate::broad::Broad;
use crate::link::JointBodies;
use crate::table::Table;
use dome_ecs::{Entity, World};
use dome_math::Vec3;

#[derive(Default)]
pub(crate) struct BroadPhase {
    table: Table,
    sources: Vec<(Entity, Joint)>,
    joints: Vec<JointBodies>,
    jointed: Adjacency,
}

impl BroadPhase {
    pub(crate) fn sync(&mut self, world: &mut World, tree: &mut Broad, delta: f32) {
        tree.sync(world);
        let mut sources = std::mem::take(&mut self.sources);
        assembly::joints(world, &mut sources);
        self.table.sync(world, tree, &sources, delta);
        self.sources = sources;
    }

    pub(crate) fn empty(&self) -> bool {
        self.table.bodies().is_empty()
    }

    pub(crate) fn reset_rewritten(&mut self, world: &mut World) {
        if self.table.rewritten().is_empty() {
            return;
        }
        for (entity, held) in &mut self.sources {
            if !self.table.rewritten_body(*entity) && !self.table.rewritten_body(held.other()) {
                continue;
            }
            let mut joint = *held;
            joint.set_cache(crate::joint::JointCache::default());
            world.insert(*entity, joint);
            *held = joint;
        }
    }

    pub(crate) fn wake_carried(&mut self) {
        for body in self.table.bodies_mut() {
            if body.carried.moves() {
                body.wake();
            }
        }
    }

    pub(crate) fn resolve(&mut self) {
        let joints = std::mem::take(&mut self.sources);
        self.joints.clear();
        self.jointed.reset(self.table.bodies().len());
        for (entity, joint) in &joints {
            let first = self.locate(*entity);
            let second = self.locate(joint.other());
            self.joints.push((*entity, *joint, first, second));
            if !joint.collide() {
                self.jointed.link(first, second);
            }
        }
        self.sources = joints;
    }

    pub(crate) fn advance(&mut self, gravity: Vec3, delta: f32, tree: &mut Broad) {
        self.table.advance(gravity, delta, tree);
    }

    pub(crate) fn bodies(&self) -> &[Body] {
        self.table.bodies()
    }

    pub(crate) fn split(&mut self) -> (&mut [Body], &[crate::link::JointBodies]) {
        (self.table.bodies_mut(), &self.joints)
    }

    pub(crate) fn bodies_mut(&mut self) -> &mut [Body] {
        self.table.bodies_mut()
    }

    pub(crate) fn pairs(&self) -> Pairs<'_> {
        self.table.pairs()
    }

    pub(crate) fn index(&self, entity: Entity) -> Option<usize> {
        self.table.index(entity)
    }

    pub(crate) fn joints(&self) -> &[(Entity, Joint, usize, usize)] {
        &self.joints
    }

    pub(crate) fn jointed(&self) -> &Adjacency {
        &self.jointed
    }

    pub(crate) fn rewritten(&self) -> &[Entity] {
        self.table.rewritten()
    }

    pub(crate) fn rebuilt(&self) -> &[Entity] {
        self.table.rebuilt()
    }

    pub(crate) fn wake(&mut self, at: usize) {
        self.table.wake(at);
    }

    pub(crate) fn relink(&mut self, at: usize, tree: &mut Broad) {
        self.table.relink(at, tree);
    }

    pub(crate) fn partners(&self, at: usize) -> impl Iterator<Item = u32> + '_ {
        self.table.partners(at)
    }

    pub(crate) fn store(&mut self, world: &mut World) {
        for body in self.table.bodies_mut() {
            body.sync(world);
        }
    }

    fn locate(&self, entity: Entity) -> usize {
        self.table.index(entity).unwrap_or_else(|| {
            panic!(
                "the joint names the body of entity {}, which the table holds none",
                entity.index(),
            )
        })
    }
}

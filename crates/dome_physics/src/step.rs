use crate::Gravity;
use crate::broad;
use crate::broad_phase::BroadPhase;
use crate::character::Walk;
use crate::event::Collisions;
use crate::island::Islands;
use crate::link::Link;
use crate::narrow::Narrow;
use crate::scratch::Scratch;
use crate::solve::Solve;
use crate::solver;
use dome_ecs::World;
use dome_math::Vec3;

pub fn step(world: &mut World, step: dome_time::Step) {
    let delta = step.seconds();
    let gravity = world.resource::<Gravity>().copied().unwrap_or_default();
    let mut collisions = world.remove_resource::<Collisions>().unwrap_or_default();
    dome_ecs::propagate_step(world);
    let mut simulation = world.remove_resource::<Simulation>().unwrap_or_default();
    simulation.run(world, gravity, delta, &mut collisions);
    world.insert_resource(simulation);
    world.insert_resource(collisions);
}

#[derive(Default)]
pub(crate) struct Simulation {
    walk: Walk,
    scratch: Scratch,
    broad: BroadPhase,
    narrow: Narrow,
    link: Link,
    solve: Solve,
    island: Islands,
}

impl Simulation {
    fn run(
        &mut self,
        world: &mut World,
        gravity: Gravity,
        delta: f32,
        collisions: &mut Collisions,
    ) {
        let mut tree = broad::take(world);
        self.walk
            .advance(world, gravity, delta, &mut tree, &mut self.scratch);
        let gravity = gravity.acceleration();
        self.broad.sync(world, &mut tree, delta);
        if self.broad.empty() {
            collisions.settle(&[]);
            broad::give(world, tree);
            return;
        }
        self.narrow
            .forget(self.broad.rewritten(), self.broad.rebuilt());
        self.broad.reset_rewritten(world);
        self.broad.wake_carried();
        self.broad.resolve();
        let (bodies, joints) = self.broad.split();
        self.link.drive(bodies, joints);
        let (bodies, joints) = self.broad.split();
        self.link.wake_joints(bodies, joints);
        self.broad.advance(gravity, delta, &mut tree);
        self.narrow.gather(
            &self.broad,
            collisions.touching(),
            gravity,
            delta,
            &mut self.scratch,
        );
        for at in self.narrow.wakes() {
            self.broad.wake(*at);
        }
        self.narrow.renewed(
            self.broad.bodies(),
            self.broad.jointed(),
            collisions.touching(),
            |entity| self.broad.index(entity),
            delta,
            &mut self.scratch,
        );
        self.link.gather(
            self.broad.joints(),
            self.narrow.touching(self.broad.bodies()),
        );
        self.link.connect(self.broad.bodies().len());
        self.link.wake_links(self.broad.bodies_mut());
        self.island
            .build(self.broad.bodies(), self.link.adjacency());
        self.narrow.order(self.broad.bodies(), self.island.levels());
        self.solve.prepare(
            self.broad.bodies(),
            self.narrow.contacts_mut(),
            self.broad.joints(),
        );
        self.substeps(gravity, delta);
        self.solve
            .bounce(self.broad.bodies_mut(), self.narrow.contacts());
        for body in self.broad.bodies_mut() {
            body.settle_accumulators();
        }
        self.solve
            .errors(self.broad.bodies(), self.narrow.contacts());
        self.link.gather(
            self.broad.joints(),
            self.narrow.touching(self.broad.bodies()),
        );
        self.link.connect(self.broad.bodies().len());
        self.island
            .build(self.broad.bodies(), self.link.adjacency());
        self.island.settle(
            self.broad.bodies_mut(),
            self.link.driven(),
            self.solve.error(),
            delta,
        );
        self.narrow.remember(self.broad.bodies());
        for body in self.broad.bodies_mut() {
            body.settle_carried();
        }
        collisions.settle(self.narrow.settled());
        self.solve.store(world);
        self.broad.store(world);
        dome_ecs::propagate_step(world);
        broad::give(world, tree);
    }

    fn substeps(&mut self, gravity: Vec3, delta: f32) {
        let substep = delta / solver::SUBSTEPS as f32;
        let budget = solver::MAX_CORRECTION / solver::SUBSTEPS as f32;
        for step_index in 0..solver::SUBSTEPS {
            for body in self.broad.bodies_mut() {
                body.integrate_velocities(gravity, substep);
            }
            if step_index == 0 {
                self.solve
                    .warm(self.broad.bodies_mut(), self.narrow.contacts_mut());
            }
            self.solve
                .impact(self.broad.bodies_mut(), self.narrow.contacts_mut(), substep);
            for iteration in 0..solver::SOLVE_ITERATIONS {
                self.solve.iterate(
                    self.broad.bodies_mut(),
                    self.narrow.contacts_mut(),
                    substep,
                    iteration % 2 == 0,
                );
            }
            for body in self.broad.bodies_mut() {
                body.integrate_position(substep);
            }
            self.narrow.refine(
                self.broad.bodies(),
                self.island.levels(),
                solver::SUBSTEPS - step_index,
                &mut self.scratch,
            );
            self.solve
                .separate(self.broad.bodies_mut(), self.narrow.contacts(), budget);
        }
    }
}

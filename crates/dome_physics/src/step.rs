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
        self.narrow
            .gather(&self.broad, gravity, delta, &mut self.scratch);
        if !self.narrow.wakes().is_empty() {
            let mut asleep: Vec<bool> = self
                .broad
                .bodies()
                .iter()
                .map(|body| body.sleeping())
                .collect();
            loop {
                let woken = self.narrow.wakes().to_vec();
                if woken.is_empty() {
                    break;
                }
                for at in &woken {
                    self.broad.wake(*at);
                }
                for at in &woken {
                    self.broad.relink(*at, &mut tree);
                }
                self.narrow.gather_woken(
                    &self.broad,
                    &woken,
                    &asleep,
                    gravity,
                    delta,
                    &mut self.scratch,
                );
                for at in &woken {
                    asleep[*at] = false;
                }
            }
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
        for body in self.broad.bodies_mut() {
            body.begin_step();
        }
        self.substeps(gravity, delta);
        self.solve
            .bounce(self.broad.bodies_mut(), self.narrow.contacts());
        for body in self.broad.bodies_mut() {
            body.settle_accumulators();
            body.settle_motion();
        }
        self.link.gather(
            self.broad.joints(),
            self.narrow.touching(self.broad.bodies()),
        );
        self.link.connect(self.broad.bodies().len());
        self.island
            .build(self.broad.bodies(), self.link.adjacency());
        self.island
            .settle(self.broad.bodies_mut(), self.link.driven(), delta);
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
        let correction = solver::MAX_CORRECTION / solver::SUBSTEPS as f32;
        for remaining in (1..=solver::SUBSTEPS).rev() {
            self.integrate_velocities(gravity, substep);
            self.warm_contacts();
            self.limit_approach(substep);
            self.solve_velocity(substep);
            self.integrate_positions(substep);
            self.refine_contacts(remaining);
            self.correct_overlap(correction);
        }
    }

    fn integrate_velocities(&mut self, gravity: Vec3, substep: f32) {
        for body in self.broad.bodies_mut() {
            body.integrate_velocities(gravity, substep);
        }
    }

    fn warm_contacts(&mut self) {
        self.solve
            .warm(self.broad.bodies_mut(), self.narrow.contacts_mut());
    }

    fn limit_approach(&mut self, substep: f32) {
        self.solve
            .impact(self.broad.bodies_mut(), self.narrow.contacts_mut(), substep);
    }

    fn solve_velocity(&mut self, substep: f32) {
        for iteration in 0..solver::SOLVE_ITERATIONS {
            self.solve.iterate(
                self.broad.bodies_mut(),
                self.narrow.contacts_mut(),
                substep,
                iteration % 2 == 0,
            );
        }
    }

    fn integrate_positions(&mut self, substep: f32) {
        for body in self.broad.bodies_mut() {
            body.integrate_position(substep);
        }
    }

    fn refine_contacts(&mut self, remaining: usize) {
        self.narrow.refine(
            self.broad.bodies(),
            self.island.levels(),
            remaining,
            &mut self.scratch,
        );
    }

    fn correct_overlap(&mut self, correction: f32) {
        self.solve
            .separate(self.broad.bodies_mut(), self.narrow.contacts(), correction);
    }
}

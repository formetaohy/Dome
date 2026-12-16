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
use crate::{Character, Collider, Joint, RigidBody};
use dome_ecs::{
    Access, EffectiveHidden, Hidden, LocalTransform, Parent, PreviousTransform, StateHasher, World,
    WorldTransform, WorldView,
};
use dome_math::Vec3;

pub fn prepare(world: &mut World) {
    if !world.contains_resource::<Simulation>() {
        world.insert_resource(Simulation::default());
    }
    if !world.contains_resource::<Collisions>() {
        world.insert_resource(Collisions::default());
    }
    if !world.contains_resource::<broad::Broad>() {
        world.insert_resource(broad::Broad::default());
    }
}

pub fn access() -> Access {
    Access::new()
        .write_component::<LocalTransform>()
        .write_component::<WorldTransform>()
        .read_component::<Parent>()
        .read_component::<Hidden>()
        .write_component::<EffectiveHidden>()
        .write_component::<PreviousTransform>()
        .write_component::<RigidBody>()
        .read_component::<Collider>()
        .write_component::<Joint>()
        .write_component::<Character>()
        .read_resource::<Gravity>()
        .write_resource::<Collisions>()
        .write_resource::<Simulation>()
        .write_resource::<broad::Broad>()
        .write_world()
}

pub fn step(world: &mut World, step: dome_time::Step) {
    prepare(world);
    dome_ecs::propagate_step(world);
    world.with_view(Access::exclusive(), |view| step_view(view, step));
    dome_ecs::propagate_step(world);
}

pub fn step_view(world: &mut WorldView, step: dome_time::Step) {
    let delta = step.seconds();
    let gravity = world.resource::<Gravity>().copied().unwrap_or_default();
    let mut collisions = {
        let held = world
            .resource_mut::<Collisions>()
            .expect("a prepared physics world holds its collisions");
        std::mem::take(&mut *held)
    };
    let mut simulation = {
        let held = world
            .resource_mut::<Simulation>()
            .expect("a prepared physics world holds its simulation");
        std::mem::take(&mut *held)
    };
    simulation.run(world, gravity, delta, &mut collisions);
    *world
        .resource_mut::<Simulation>()
        .expect("a stepped physics world keeps its simulation") = simulation;
    *world
        .resource_mut::<Collisions>()
        .expect("a stepped physics world keeps its collisions") = collisions;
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

impl dome_ecs::State for Simulation {
    fn feed_state(&self, state: &mut StateHasher) {
        self.walk.feed_state(state);
        self.scratch.feed_state(state);
        self.broad.feed_state(state);
        self.narrow.feed_state(state);
        self.link.feed_state(state);
        self.solve.feed_state(state);
        self.island.feed_state(state);
    }
}

impl Simulation {
    fn run(
        &mut self,
        world: &mut WorldView,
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
            let mut asleep = std::mem::take(&mut self.scratch.asleep);
            asleep.clear();
            asleep.extend(self.broad.bodies().iter().map(|body| body.sleeping()));
            loop {
                self.scratch.woken.clear();
                self.scratch
                    .woken
                    .extend(self.narrow.wakes().iter().copied());
                if self.scratch.woken.is_empty() {
                    break;
                }
                for at in 0..self.scratch.woken.len() {
                    let at = self.scratch.woken[at];
                    self.broad.wake(at);
                }
                for at in 0..self.scratch.woken.len() {
                    let at = self.scratch.woken[at];
                    self.broad.relink(at, &mut tree);
                }
                let woken = std::mem::take(&mut self.scratch.woken);
                self.narrow.gather_woken(
                    &self.broad,
                    &woken,
                    &asleep,
                    gravity,
                    delta,
                    &mut self.scratch,
                );
                self.scratch.woken = woken;
                for &at in self.scratch.woken.iter() {
                    asleep[at] = false;
                }
            }
            asleep.clear();
            self.scratch.asleep = asleep;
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
        self.island
            .settle(self.broad.bodies_mut(), self.link.driven(), delta);
        self.narrow.remember(self.broad.bodies());
        for body in self.broad.bodies_mut() {
            body.settle_carried();
        }
        collisions.settle(self.narrow.settled());
        self.solve.store(world);
        self.broad.store(world);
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

#[cfg(test)]
pub(crate) mod state_tests {
    use super::*;
    use crate::broad_phase::BroadPhase;
    use crate::character::Walk;
    use crate::narrow::Narrow;
    use crate::solve::Solve;
    use crate::{BodyKind, Character, Collider, Joint, RigidBody, Shape};
    use dome_ecs::{State, StateHasher, World};

    fn digest(simulation: &Simulation) -> u64 {
        let mut state = StateHasher::new();
        simulation.feed_state(&mut state);
        state.finish()
    }

    pub(crate) fn fixture() -> (World, Simulation) {
        let mut world = World::new();
        let ground = world.spawn();
        world.insert(
            ground,
            dome_ecs::LocalTransform(dome_math::Transform::IDENTITY),
        );
        world.insert(ground, RigidBody::new(BodyKind::Static));
        world.insert(
            ground,
            Collider::new(Shape::cuboid(dome_math::Vec3::new(5.0, 0.5, 5.0))),
        );
        let ball = world.spawn();
        world.insert(
            ball,
            dome_ecs::LocalTransform(dome_math::Transform::from_translation(
                dome_math::Vec3::new(0.0, 0.95, 0.0),
            )),
        );
        let mut body = RigidBody::new(BodyKind::Dynamic);
        body.set_linear_velocity(dome_math::Vec3::new(0.5, 0.0, 0.0));
        world.insert(ball, body);
        world.insert(ball, Collider::new(Shape::sphere(0.5)));
        let second = world.spawn();
        world.insert(
            second,
            dome_ecs::LocalTransform(dome_math::Transform::from_translation(
                dome_math::Vec3::new(1.2, 0.95, 0.0),
            )),
        );
        let mut other = RigidBody::new(BodyKind::Dynamic);
        other.set_linear_velocity(dome_math::Vec3::new(-0.5, 0.0, 0.0));
        world.insert(second, other);
        world.insert(second, Collider::new(Shape::sphere(0.5)));
        world.insert(
            ball,
            Joint::distance(
                second,
                dome_math::Vec3::ZERO,
                dome_math::Vec3::new(0.0, 0.0, 1.0),
                2.0,
            ),
        );
        let character = world.spawn();
        world.insert(
            character,
            dome_ecs::LocalTransform(dome_math::Transform::from_translation(
                dome_math::Vec3::new(3.0, 1.0, 0.0),
            )),
        );
        world.insert(character, Character::default());
        step(&mut world, dome_time::Step::from_hz(60.0));
        let simulation = world
            .remove_resource::<Simulation>()
            .expect("a stepped world holds its simulation");
        (world, simulation)
    }

    pub(crate) fn walk_of(simulation: &mut Simulation) -> &mut Walk {
        &mut simulation.walk
    }

    pub(crate) fn broad_phase_of(simulation: &mut Simulation) -> &mut BroadPhase {
        &mut simulation.broad
    }

    pub(crate) fn narrow_of(simulation: &mut Simulation) -> &mut Narrow {
        &mut simulation.narrow
    }

    pub(crate) fn solve_of(simulation: &mut Simulation) -> &mut Solve {
        &mut simulation.solve
    }

    #[test]
    fn every_simulation_subsystem_reaches_the_digest() {
        for at in 0..7 {
            let (world, mut held) = fixture();
            let entities = world.entities().collect::<Vec<_>>();
            let first = entities[0];
            let second = entities[1];
            let before = digest(&held);
            match at {
                0 => held.walk.perturb(first),
                1 => held.scratch.perturb(first),
                2 => held.broad.perturb(first),
                3 => held.narrow.perturb(),
                4 => held.link.perturb(),
                5 => held.solve.perturb(first, second),
                6 => held.island.perturb(),
                _ => unreachable!(),
            }
            assert_ne!(before, digest(&held), "subsystem {at}");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::step;
    use crate::{BodyKind, Collider, Joint, RigidBody, Shape};
    use dome_ecs::{Entity, Hidden, LocalTransform, World, WorldTransform, set_parent};
    use dome_math::{Transform, Vec3};
    use dome_time::Step;

    fn placed(world: &mut World, y: f32) -> Entity {
        let entity = world.spawn();
        world.insert(
            entity,
            LocalTransform(Transform::from_translation(Vec3::new(0.0, y, 0.0))),
        );
        entity
    }

    fn ground(world: &mut World) {
        let held = placed(world, 0.0);
        world.insert(held, RigidBody::new(BodyKind::Static));
        world.insert(
            held,
            Collider::new(Shape::cuboid(Vec3::new(10.0, 0.5, 10.0))),
        );
    }

    fn ball(world: &mut World, parent: Option<Entity>) -> Entity {
        let held = placed(world, 3.0);
        world.insert(held, RigidBody::new(BodyKind::Dynamic));
        world.insert(held, Collider::new(Shape::sphere(0.5)));
        if let Some(parent) = parent {
            set_parent(world, held, parent);
        }
        held
    }

    fn run(world: &mut World, steps: usize) {
        let fixed = Step::from_hz(60.0);
        for _ in 0..steps {
            step(world, fixed);
        }
    }

    fn height(world: &World, entity: Entity) -> f32 {
        world
            .get::<WorldTransform>(entity)
            .expect("a stepped ball holds a world transform")
            .0
            .translation()
            .y
    }

    #[test]
    fn a_visible_ball_lands_on_the_ground() {
        let mut world = World::new();
        ground(&mut world);
        let held = ball(&mut world, None);
        run(&mut world, 180);
        let resting = height(&world, held);
        assert!(
            (0.9..=1.05).contains(&resting),
            "the ball rests at {resting}"
        );
    }

    #[test]
    fn a_ball_under_a_hidden_parent_never_falls() {
        let mut world = World::new();
        ground(&mut world);
        let anchor = placed(&mut world, 0.0);
        let held = ball(&mut world, Some(anchor));
        world.insert(anchor, Hidden);
        run(&mut world, 60);
        assert_eq!(height(&world, held), 3.0);
    }

    #[test]
    fn hiding_a_falling_ball_freezes_it() {
        let mut world = World::new();
        ground(&mut world);
        let anchor = placed(&mut world, 0.0);
        let held = ball(&mut world, Some(anchor));
        run(&mut world, 10);
        let frozen = height(&world, held);
        assert!(frozen < 3.0, "the ball falls before it hides: {frozen}");
        world.insert(anchor, Hidden);
        run(&mut world, 30);
        assert_eq!(height(&world, held), frozen);
    }

    #[test]
    fn a_joint_added_at_runtime_holds_and_releases_a_ball() {
        let mut world = World::new();
        let anchor = placed(&mut world, 5.0);
        world.insert(anchor, RigidBody::new(BodyKind::Static));
        world.insert(anchor, Collider::new(Shape::sphere(0.5)));
        let held = placed(&mut world, 2.0);
        world.insert(held, RigidBody::new(BodyKind::Dynamic));
        world.insert(held, Collider::new(Shape::sphere(0.5)));
        run(&mut world, 10);
        assert!(
            height(&world, held) < 2.0,
            "the ball falls before its joint"
        );
        world.insert(
            held,
            Joint::distance(
                anchor,
                Vec3::new(0.0, 0.5, 0.0),
                Vec3::new(0.0, -0.5, 0.0),
                2.0,
            ),
        );
        run(&mut world, 150);
        let hanging = height(&world, held);
        assert!(
            (1.5..=2.5).contains(&hanging),
            "the joint holds the ball near its rest length: {hanging}"
        );
        run(&mut world, 60);
        assert!(
            (height(&world, held) - hanging).abs() < 0.05,
            "the held ball settles"
        );
        world.remove::<Joint>(held);
        world.insert(
            held,
            LocalTransform(Transform::from_translation(Vec3::new(
                0.0,
                hanging - 0.5,
                0.0,
            ))),
        );
        run(&mut world, 60);
        assert!(
            height(&world, held) < hanging - 1.0,
            "the released ball falls again"
        );
    }

    #[test]
    fn hiding_the_only_collider_of_a_dynamic_body_leaves_it_inert() {
        let mut world = World::new();
        let root = placed(&mut world, 3.0);
        world.insert(root, RigidBody::new(BodyKind::Dynamic));
        let middle = placed(&mut world, 0.0);
        set_parent(&mut world, middle, root);
        let leaf = placed(&mut world, 0.0);
        world.insert(leaf, Collider::new(Shape::sphere(0.5)));
        set_parent(&mut world, leaf, middle);
        world.insert(middle, Hidden);
        run(&mut world, 30);
        assert!((height(&world, root) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn unhiding_resumes_a_frozen_ball() {
        let mut world = World::new();
        ground(&mut world);
        let anchor = placed(&mut world, 0.0);
        let held = ball(&mut world, Some(anchor));
        run(&mut world, 10);
        world.insert(anchor, Hidden);
        run(&mut world, 20);
        let frozen = height(&world, held);
        world.remove::<Hidden>(anchor);
        run(&mut world, 30);
        assert!(
            height(&world, held) < frozen - 0.1,
            "the ball resumes falling once visible",
        );
    }

    #[test]
    fn despawning_a_joint_endpoint_releases_the_holder() {
        let mut world = World::new();
        let anchor = placed(&mut world, 5.0);
        world.insert(anchor, RigidBody::new(BodyKind::Static));
        world.insert(anchor, Collider::new(Shape::sphere(0.5)));
        let held = placed(&mut world, 2.0);
        world.insert(held, RigidBody::new(BodyKind::Dynamic));
        world.insert(held, Collider::new(Shape::sphere(0.5)));
        world.insert(held, Joint::distance(anchor, Vec3::ZERO, Vec3::Y, 1.0));
        run(&mut world, 5);
        assert!(world.contains::<Joint>(held));
        world.despawn(anchor);
        run(&mut world, 5);
        assert!(!world.contains::<Joint>(held));
    }

    #[test]
    fn broad_tracks_column_removals_and_rebuilds_after_a_long_removal_burst() {
        let mut world = World::new();
        let mut colliders = Vec::new();
        for at in 0..1100u32 {
            let entity = placed(&mut world, at as f32 * 0.01);
            world.insert(entity, Collider::new(Shape::sphere(0.5)));
            colliders.push(entity);
        }
        let count = crate::broad::with_broad(&mut world, |broad| {
            let mut found = Vec::new();
            broad.overlap(
                dome_math::Aabb::new(Vec3::splat(-1000.0), Vec3::splat(1000.0)),
                &mut found,
            );
            found.len()
        });
        assert_eq!(count, 1100);
        for entity in colliders.iter().take(1050).copied() {
            world.remove::<Collider>(entity);
        }
        let remaining = crate::broad::with_broad(&mut world, |broad| {
            let mut found = Vec::new();
            broad.overlap(
                dome_math::Aabb::new(Vec3::splat(-1000.0), Vec3::splat(1000.0)),
                &mut found,
            );
            found.len()
        });
        assert_eq!(remaining, 50);
        let tracked = colliders[1099];
        assert!(crate::broad::with_broad(&mut world, |broad| broad.handle(tracked)).is_some());
        world.remove::<Collider>(tracked);
        assert!(crate::broad::with_broad(&mut world, |broad| broad.handle(tracked)).is_none());
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Ticked(u32);

    impl dome_ecs::State for Ticked {
        fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
            state.feed_u32(self.0);
        }
    }

    fn schedule_world() -> World {
        let mut world = World::new();
        crate::prepare(&mut world);
        ground(&mut world);
        ball(&mut world, None);
        let marker = world.spawn();
        world.insert(marker, Ticked(0));
        world
    }

    fn digest(world: &World) -> u64 {
        let mut state = dome_ecs::StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn physics_shares_a_parallel_batch_with_disjoint_systems_and_keeps_the_digest() {
        let fixed = Step::from_hz(60.0);
        let mut shared = schedule_world();
        let mut exclusive = schedule_world();
        assert!(!crate::access().conflicts(&dome_ecs::Access::new().write_component::<Ticked>()));
        let mut schedule = dome_ecs::Schedule::new();
        schedule.add_parallel(dome_ecs::propagation_access(), |view| {
            view.propagate_step();
        });
        schedule.add_parallel(crate::access(), move |view| {
            super::step_view(view, fixed);
        });
        schedule.add_parallel(
            dome_ecs::Access::new().write_component::<Ticked>(),
            |view| {
                for (_, mut value) in view.iter_mut::<Ticked>() {
                    value.0 += 1;
                }
            },
        );
        schedule.add_parallel(dome_ecs::propagation_access(), |view| {
            view.propagate_step();
        });
        for _ in 0..60 {
            schedule.run(&mut shared);
            dome_ecs::propagate_step(&mut exclusive);
            exclusive.with_view(dome_ecs::Access::exclusive(), |view| {
                super::step_view(view, fixed);
            });
            for (_, mut value) in exclusive.iter_mut::<Ticked>() {
                value.0 += 1;
            }
            dome_ecs::propagate_step(&mut exclusive);
            assert_eq!(digest(&shared), digest(&exclusive));
        }
    }
}

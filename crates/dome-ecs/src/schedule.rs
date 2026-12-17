use crate::access::Access;
use crate::command::CommandBuffer;
use crate::system::System;
use crate::view::WorldView;
use crate::world::World;
use std::any::Any;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

type SharedRun = Box<dyn FnMut(&mut WorldView) + Send>;

enum Entry {
    Exclusive(Box<dyn System>),
    Shared {
        access: Access,
        run: SharedRun,
        commands: CommandBuffer,
    },
}

#[derive(Clone, Copy)]
struct WorldPointer(*mut World);
unsafe impl Send for WorldPointer {}

impl WorldPointer {
    fn raw(self) -> *mut World {
        self.0
    }
}

#[derive(Clone, Copy)]
struct Job {
    context: *const BatchContext,
}

unsafe impl Send for Job {}

struct BatchContext {
    entries: *mut Option<Entry>,
    world: *mut World,
    batch: *const usize,
    len: usize,
    next: AtomicUsize,
    failures: Mutex<Vec<(usize, Box<dyn Any + Send>)>>,
}

unsafe impl Send for BatchContext {}
unsafe impl Sync for BatchContext {}

impl BatchContext {
    fn run_next(&self) {
        loop {
            let at = self.next.fetch_add(1, Ordering::Relaxed);
            if at >= self.len {
                return;
            }
            let slot = unsafe { *self.batch.add(at) };
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe {
                let entry = (*self.entries.add(slot))
                    .as_mut()
                    .expect("a planned shared batch holds a shared system");
                let Entry::Shared {
                    access,
                    run,
                    commands,
                } = entry
                else {
                    unreachable!("a planned shared batch holds shared systems")
                };
                let mut view =
                    WorldView::new(self.world, access.clone(), commands as *mut CommandBuffer);
                run(&mut view);
            }));
            if let Err(payload) = result {
                self.failures.lock().unwrap().push((at, payload));
            }
        }
    }
}

struct PoolState {
    job: Option<Job>,
    generation: u64,
    acknowledged: usize,
    workers: usize,
    stop: bool,
}

struct WorkPool {
    shared: Arc<WorkShared>,
    workers: Vec<JoinHandle<()>>,
}

struct WorkShared {
    state: Mutex<PoolState>,
    ready: Condvar,
    finished: Condvar,
}

impl WorkPool {
    fn new() -> Self {
        let count = std::thread::available_parallelism()
            .map(|held| held.get())
            .unwrap_or(1)
            .saturating_sub(1)
            .max(1);
        let shared = Arc::new(WorkShared {
            state: Mutex::new(PoolState {
                job: None,
                generation: 0,
                acknowledged: 0,
                workers: count,
                stop: false,
            }),
            ready: Condvar::new(),
            finished: Condvar::new(),
        });
        let workers = (0..count)
            .map(|at| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("dome-worker-{at}"))
                    .spawn(move || worker(&shared))
                    .expect("a schedule spawns its worker pool")
            })
            .collect();
        Self { shared, workers }
    }

    fn run(&self, context: &BatchContext) {
        {
            let mut state = self.shared.state.lock().unwrap();
            state.generation = state.generation.wrapping_add(1);
            state.job = Some(Job {
                context: context as *const BatchContext,
            });
            state.acknowledged = 0;
            self.shared.ready.notify_all();
        }
        context.run_next();
        let mut state = self.shared.state.lock().unwrap();
        while state.acknowledged < state.workers {
            state = self.shared.finished.wait(state).unwrap();
        }
        state.job = None;
    }
}

impl Drop for WorkPool {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state.lock().unwrap();
            state.stop = true;
            self.shared.ready.notify_all();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn worker(shared: &WorkShared) {
    let mut seen = 0;
    loop {
        let job = {
            let mut state = shared.state.lock().unwrap();
            while !state.stop && state.generation == seen {
                state = shared.ready.wait(state).unwrap();
            }
            if state.stop {
                return;
            }
            seen = state.generation;
            state.job.expect("a dispatched batch holds its context")
        };
        unsafe { (*job.context).run_next() };
        let mut state = shared.state.lock().unwrap();
        state.acknowledged += 1;
        if state.acknowledged == state.workers {
            shared.finished.notify_all();
        }
    }
}

pub struct Schedule {
    systems: Vec<Option<Entry>>,
    pool: Option<WorkPool>,
}

impl Schedule {
    pub fn new() -> Self {
        Self {
            systems: Vec::new(),
            pool: None,
        }
    }

    pub fn add(&mut self, system: impl System) -> &mut Self {
        self.systems.push(Some(Entry::Exclusive(Box::new(system))));
        self
    }

    pub fn add_parallel(
        &mut self,
        access: Access,
        run: impl FnMut(&mut WorldView) + Send + 'static,
    ) -> &mut Self {
        assert!(
            !access.is_exclusive(),
            "a parallel system declares the resources and columns it touches, not exclusive access",
        );
        self.systems.push(Some(Entry::Shared {
            access,
            run: Box::new(run),
            commands: CommandBuffer::new(),
        }));
        self
    }

    pub fn run(&mut self, world: &mut World) {
        for batch in self.batches() {
            self.prepare(&batch, world);
            self.run_batch(&batch, world);
            self.apply(&batch, world);
        }
    }

    fn apply(&mut self, batch: &[usize], world: &mut World) {
        for &at in batch {
            let Some(Entry::Shared { commands, .. }) = self.systems[at].as_mut() else {
                continue;
            };
            let buffer = std::mem::take(commands);
            buffer.apply(world);
        }
    }

    fn discard(&mut self, batch: &[usize]) {
        for &at in batch {
            if let Some(Entry::Shared { commands, .. }) = self.systems[at].as_mut() {
                *commands = CommandBuffer::new();
            }
        }
    }

    fn prepare(&self, batch: &[usize], world: &mut World) {
        for &at in batch {
            let Some(Entry::Shared { access, .. }) = &self.systems[at] else {
                continue;
            };
            for factory in access.factories() {
                factory(world);
            }
        }
    }

    fn batches(&self) -> Vec<Vec<usize>> {
        let mut batches = Vec::new();
        let mut current = Vec::new();
        for (at, slot) in self.systems.iter().enumerate() {
            let Some(entry) = slot else {
                continue;
            };
            match entry {
                Entry::Exclusive(_) => {
                    flush(&mut batches, &mut current);
                    batches.push(vec![at]);
                }
                Entry::Shared { access, .. } => {
                    let conflict = current.iter().any(|&held| {
                        let Some(Entry::Shared { access: other, .. }) = &self.systems[held] else {
                            unreachable!("a planned shared batch holds shared systems")
                        };
                        access.conflicts(other)
                    });
                    if conflict {
                        flush(&mut batches, &mut current);
                    }
                    current.push(at);
                }
            }
        }
        flush(&mut batches, &mut current);
        batches
    }

    fn run_batch(&mut self, batch: &[usize], world: &mut World) {
        match batch {
            [at] => {
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    self.run_one(*at, world);
                }));
                if let Err(payload) = result {
                    self.discard(batch);
                    resume_unwind(payload);
                }
            }
            many => {
                let entries = self.systems.as_mut_ptr();
                let context = BatchContext {
                    entries,
                    world: world as *mut World,
                    batch: many.as_ptr(),
                    len: many.len(),
                    next: AtomicUsize::new(0),
                    failures: Mutex::new(Vec::new()),
                };
                let pool = self.pool.get_or_insert_with(WorkPool::new);
                pool.run(&context);
                let mut failures = context
                    .failures
                    .into_inner()
                    .unwrap_or_else(|held| held.into_inner());
                failures.sort_by_key(|(at, _)| *at);
                if let Some((_, payload)) = failures.into_iter().next() {
                    self.discard(batch);
                    resume_unwind(payload);
                }
            }
        }
    }

    fn run_one(&mut self, at: usize, world: &mut World) {
        let entry = self.systems[at]
            .as_mut()
            .expect("a scheduled system occupies its slot");
        match entry {
            Entry::Exclusive(system) => system.run(world),
            Entry::Shared {
                access,
                run,
                commands,
            } => {
                let pointer = WorldPointer(world as *mut World);
                let mut view = WorldView::new(
                    pointer.raw(),
                    access.clone(),
                    commands as *mut CommandBuffer,
                );
                run(&mut view);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.systems.iter().filter(|slot| slot.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn flush(batches: &mut Vec<Vec<usize>>, current: &mut Vec<usize>) {
    if !current.is_empty() {
        batches.push(std::mem::take(current));
    }
}

impl Default for Schedule {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entity;
    use crate::query::ChangeCursor;
    use crate::state::{State, StateHasher};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct First(u32);

    impl State for First {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Second(u32);

    impl State for Second {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Total(u32);

    impl State for Total {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn access_sets_detect_component_and_resource_conflicts() {
        let read_first = Access::new().read_component::<First>();
        let write_first = Access::new().write_component::<First>();
        let write_second = Access::new().write_component::<Second>();
        assert!(!read_first.conflicts(&read_first));
        assert!(read_first.conflicts(&write_first));
        assert!(write_first.conflicts(&write_first));
        assert!(!write_first.conflicts(&write_second));
        let read_total = Access::new().read_resource::<Total>();
        let write_total = Access::new().write_resource::<Total>();
        assert!(!read_total.conflicts(&read_total));
        assert!(read_total.conflicts(&write_total));
        assert!(write_total.conflicts(&write_total));
        assert!(!write_total.conflicts(&write_first));
        assert!(Access::exclusive().conflicts(&Access::new()));
        assert!(Access::new().conflicts(&Access::exclusive()));
    }

    #[test]
    fn disjoint_systems_run_at_the_same_time() {
        let mut world = World::new();
        for at in 0..8 {
            let entity = world.spawn();
            world.insert(entity, First(at));
            world.insert(entity, Second(at));
        }
        let active = Arc::new(AtomicUsize::new(0));
        let overlap = Arc::new(AtomicUsize::new(0));
        let met = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let rendezvous = |active: &Arc<AtomicUsize>,
                          overlap: &Arc<AtomicUsize>,
                          met: &Arc<std::sync::atomic::AtomicBool>| {
            let active = Arc::clone(active);
            let overlap = Arc::clone(overlap);
            let met = Arc::clone(met);
            move || {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                if now == 2 {
                    overlap.store(1, Ordering::SeqCst);
                    met.store(true, Ordering::SeqCst);
                }
                let deadline = Instant::now() + Duration::from_secs(1);
                while !met.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::hint::spin_loop();
                }
                active.fetch_sub(1, Ordering::SeqCst);
            }
        };
        let rendezvous_first = rendezvous(&active, &overlap, &met);
        let rendezvous_second = rendezvous(&active, &overlap, &met);
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_component::<First>(), move |view| {
            rendezvous_first();
            for (_, mut value) in view.iter_mut::<First>() {
                value.0 += 1;
            }
        });
        schedule.add_parallel(Access::new().write_component::<Second>(), move |view| {
            rendezvous_second();
            for (_, mut value) in view.iter_mut::<Second>() {
                value.0 += 2;
            }
        });
        schedule.run(&mut world);
        assert_eq!(overlap.load(Ordering::SeqCst), 1);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        for at in 0..8u32 {
            let entity = world.entities().nth(at as usize).unwrap();
            assert_eq!(world.get::<First>(entity), Some(&First(at + 1)));
            assert_eq!(world.get::<Second>(entity), Some(&Second(at + 2)));
        }
    }

    #[test]
    fn conflicting_systems_keep_insertion_order() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(0));
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut schedule = Schedule::new();
        for label in ["first", "second"] {
            let log = Arc::clone(&log);
            schedule.add_parallel(Access::new().write_component::<First>(), move |view| {
                log.lock().unwrap().push(label);
                for (_, mut value) in view.iter_mut::<First>() {
                    value.0 += 1;
                }
            });
        }
        schedule.run(&mut world);
        assert_eq!(world.get::<First>(entity), Some(&First(2)));
        assert_eq!(*log.lock().unwrap(), ["first", "second"]);
    }

    #[test]
    fn exclusive_systems_separate_shared_batches() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(0));
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut schedule = Schedule::new();
        let left = Arc::clone(&log);
        schedule.add_parallel(Access::new().write_component::<First>(), move |view| {
            left.lock().unwrap().push("left");
            for (_, mut value) in view.iter_mut::<First>() {
                value.0 = value.0 * 10 + 1;
            }
        });
        let middle = Arc::clone(&log);
        schedule.add(move |world: &mut World| {
            middle.lock().unwrap().push("middle");
            world.insert(entity, First(world.get::<First>(entity).unwrap().0 + 100));
        });
        let right = Arc::clone(&log);
        schedule.add_parallel(Access::new().write_component::<First>(), move |view| {
            right.lock().unwrap().push("right");
            for (_, mut value) in view.iter_mut::<First>() {
                value.0 = value.0 * 10 + 2;
            }
        });
        schedule.run(&mut world);
        assert_eq!(*log.lock().unwrap(), ["left", "middle", "right"]);
        assert_eq!(world.get::<First>(entity), Some(&First(1012)));
    }

    #[test]
    #[should_panic(expected = "without declaring it")]
    fn parallel_systems_fail_fast_on_undeclared_writes() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(1));
        world.insert(entity, Second(2));
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().read_component::<First>(), move |view| {
            let _ = view.get_mut::<Second>(entity);
        });
        schedule.run(&mut world);
    }

    #[test]
    #[should_panic(expected = "without declaring it")]
    fn parallel_systems_fail_fast_on_undeclared_reads() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(1));
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_component::<Second>(), move |view| {
            let _ = view.get::<First>(entity);
        });
        schedule.run(&mut world);
    }

    #[test]
    #[should_panic(expected = "not exclusive access")]
    fn parallel_systems_reject_exclusive_access() {
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::exclusive(), |_| {});
    }

    #[test]
    fn parallel_systems_share_readers_and_serialize_a_writer() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(7));
        let readers = Arc::new(AtomicUsize::new(0));
        let overlap = Arc::new(AtomicUsize::new(0));
        let met = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut schedule = Schedule::new();
        for _ in 0..2 {
            let readers = Arc::clone(&readers);
            let overlap = Arc::clone(&overlap);
            let met = Arc::clone(&met);
            schedule.add_parallel(Access::new().read_component::<First>(), move |view| {
                assert_eq!(view.get::<First>(entity), Some(&First(7)));
                let now = readers.fetch_add(1, Ordering::SeqCst) + 1;
                if now == 2 {
                    overlap.store(1, Ordering::SeqCst);
                    met.store(true, Ordering::SeqCst);
                }
                let deadline = Instant::now() + Duration::from_secs(1);
                while !met.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::hint::spin_loop();
                }
                readers.fetch_sub(1, Ordering::SeqCst);
            });
        }
        schedule.add_parallel(Access::new().write_component::<First>(), move |view| {
            for (_, mut value) in view.iter_mut::<First>() {
                value.0 += 1;
            }
        });
        schedule.run(&mut world);
        assert_eq!(overlap.load(Ordering::SeqCst), 1);
        assert_eq!(readers.load(Ordering::SeqCst), 0);
        assert_eq!(world.get::<First>(entity), Some(&First(8)));
    }

    #[test]
    fn parallel_writes_keep_a_deterministic_digest() {
        let build = || {
            let mut world = World::new();
            for at in 0..64u32 {
                let entity = world.spawn();
                world.insert(entity, First(at));
                world.insert(entity, Second(at * 3));
            }
            world
        };
        let configure = |schedule: &mut Schedule| {
            schedule.add_parallel(Access::new().write_component::<First>(), |view| {
                for (_, mut value) in view.iter_mut::<First>() {
                    value.0 = value.0.wrapping_mul(3).wrapping_add(1);
                }
            });
            schedule.add_parallel(Access::new().write_component::<Second>(), |view| {
                for (_, mut value) in view.iter_mut::<Second>() {
                    value.0 = value.0.wrapping_add(5);
                }
            });
            schedule.add_parallel(
                Access::new()
                    .read_component::<First>()
                    .write_resource::<Total>(),
                |view| {
                    let sum = view.iter::<First>().map(|(_, value)| value.0).sum();
                    *view.resource_mut::<Total>().unwrap() = Total(sum);
                },
            );
        };
        let mut left = build();
        left.insert_resource(Total(0));
        let mut right = build();
        right.insert_resource(Total(0));
        let mut left_schedule = Schedule::new();
        configure(&mut left_schedule);
        let mut right_schedule = Schedule::new();
        configure(&mut right_schedule);
        for _ in 0..5 {
            left_schedule.run(&mut left);
            right_schedule.run(&mut right);
            assert_eq!(digest(&left), digest(&right));
        }
    }

    #[test]
    fn world_accesses_conflict_with_writers() {
        let world = Access::new().write_world();
        let plain = Access::new().write_component::<First>();
        let other_world = Access::new().write_world();
        let other_plain = Access::new().write_component::<Second>();
        assert!(!world.conflicts(&plain));
        assert!(!plain.conflicts(&other_plain));
        assert!(world.conflicts(&other_world));
        assert!(!Access::new().conflicts(&plain));
    }

    #[test]
    fn shared_systems_insert_and_remove_components_on_prepared_columns() {
        let build = || {
            let mut world = World::new();
            let entity = world.spawn();
            world.insert(entity, First(1));
            world
        };
        let configure = |schedule: &mut Schedule| {
            schedule.add_parallel(
                Access::new()
                    .write_component::<First>()
                    .write_component::<Second>()
                    .write_world(),
                |view| {
                    for entity in view.entities().collect::<Vec<_>>() {
                        let value = view.get::<First>(entity).map(|held| held.0).unwrap_or(0);
                        view.insert(entity, Second(value + 2));
                        if value > 0 {
                            view.remove::<First>(entity);
                        }
                    }
                },
            );
        };
        let mut shared = build();
        let mut shared_schedule = Schedule::new();
        configure(&mut shared_schedule);
        shared_schedule.run(&mut shared);
        let mut direct = build();
        for entity in direct.entities().collect::<Vec<_>>() {
            let value = direct.get::<First>(entity).map(|held| held.0).unwrap_or(0);
            direct.insert(entity, Second(value + 2));
            if value > 0 {
                direct.remove::<First>(entity);
            }
        }
        assert_eq!(digest(&shared), digest(&direct));
        assert_eq!(shared.count::<First>(), 0);
        assert_eq!(shared.iter::<Second>().next().unwrap().1.0, 3);
    }

    #[test]
    #[should_panic(expected = "without declaring it")]
    fn parallel_systems_fail_fast_on_undeclared_column_inserts() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(1));
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_world(), move |view| {
            view.insert(entity, First(2));
        });
        schedule.run(&mut world);
    }

    #[test]
    fn schedule_reuses_its_worker_threads_across_runs() {
        let mut world = World::new();
        for at in 0..4u32 {
            let entity = world.spawn();
            world.insert(entity, First(at));
            world.insert(entity, Second(at));
        }
        let seen = Arc::new(Mutex::new(Vec::new()));
        let left = Arc::clone(&seen);
        let right = Arc::clone(&seen);
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_component::<First>(), move |view| {
            for (_, mut value) in view.iter_mut::<First>() {
                value.0 += 1;
            }
            left.lock().unwrap().push(std::thread::current().id());
        });
        schedule.add_parallel(Access::new().write_component::<Second>(), move |view| {
            for (_, mut value) in view.iter_mut::<Second>() {
                value.0 += 1;
            }
            right.lock().unwrap().push(std::thread::current().id());
        });
        for _ in 0..16 {
            schedule.run(&mut world);
        }
        let threads: std::collections::HashSet<_> = seen.lock().unwrap().iter().copied().collect();
        let allowed = schedule
            .pool
            .as_ref()
            .map_or(1, |pool| pool.workers.len() + 1);
        assert!(
            threads.len() <= allowed,
            "a persistent pool reuses its {allowed} threads, saw {}",
            threads.len()
        );
    }

    #[test]
    fn a_panicking_shared_system_keeps_the_schedule_intact() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(0));
        world.insert(entity, Second(0));
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let trigger = Arc::clone(&armed);
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_component::<First>(), move |view| {
            for (_, mut value) in view.iter_mut::<First>() {
                value.0 += 1;
            }
            assert!(
                !trigger.swap(false, Ordering::SeqCst),
                "armed shared failure"
            );
        });
        schedule.add_parallel(Access::new().write_component::<Second>(), move |view| {
            for (_, mut value) in view.iter_mut::<Second>() {
                value.0 += 1;
            }
        });
        let failed = std::panic::catch_unwind(AssertUnwindSafe(|| schedule.run(&mut world)));
        let payload = failed.expect_err("the armed shared system panics");
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert_eq!(message, "armed shared failure");
        schedule.run(&mut world);
        assert_eq!(world.get::<First>(entity), Some(&First(2)));
        assert_eq!(world.get::<Second>(entity), Some(&Second(2)));
    }

    #[test]
    fn systems_observe_each_others_changes_and_clear_their_cursor() {
        let mut world = World::new();
        for _ in 0..4u32 {
            let entity = world.spawn();
            world.insert(entity, First(0));
        }
        let seen_changed = Arc::new(Mutex::new(Vec::new()));
        let seen_added = Arc::new(Mutex::new(Vec::new()));
        let changed = Arc::clone(&seen_changed);
        let added = Arc::clone(&seen_added);
        let mut cursor = ChangeCursor::new();
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_component::<First>(), |view| {
            for (_, mut value) in view.iter_mut::<First>() {
                if value.0 == 0 {
                    value.0 = 1;
                }
            }
        });
        schedule.add_parallel(Access::new().read_component::<First>(), move |view| {
            let mut observer = std::mem::take(&mut cursor);
            let changed_now = view
                .changed::<First>(&mut observer)
                .map(|(entity, value)| (entity.index(), value.0))
                .collect::<Vec<_>>();
            let added_now = view
                .added::<First>(&mut observer)
                .map(|(entity, value)| (entity.index(), value.0))
                .collect::<Vec<_>>();
            changed.lock().unwrap().extend(changed_now);
            added.lock().unwrap().extend(added_now);
            cursor = observer;
        });
        schedule.run(&mut world);
        assert_eq!(seen_changed.lock().unwrap().len(), 4);
        assert_eq!(seen_added.lock().unwrap().len(), 4);
        seen_changed.lock().unwrap().clear();
        seen_added.lock().unwrap().clear();
        schedule.run(&mut world);
        assert!(seen_changed.lock().unwrap().is_empty());
        assert!(seen_added.lock().unwrap().is_empty());
        let fresh = world.spawn();
        world.insert(fresh, First(0));
        schedule.run(&mut world);
        assert_eq!(*seen_changed.lock().unwrap(), [(fresh.index(), 1)]);
        assert_eq!(*seen_added.lock().unwrap(), [(fresh.index(), 1)]);
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Lazy(u32);

    impl State for Lazy {
        fn feed_state(&self, state: &mut StateHasher) {
            state.feed_u32(self.0);
        }
    }

    fn command_world() -> (World, Entity) {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, First(1));
        world.insert_resource(Total(0));
        (world, entity)
    }

    fn command_schedule(entity: Entity) -> Schedule {
        let mut schedule = Schedule::new();
        schedule.add_parallel(
            Access::new()
                .write_world()
                .declare_component_write::<First>()
                .declare_component_write::<Second>()
                .declare_component_write::<Lazy>()
                .write_resource::<Total>(),
            move |view| {
                let mut commands = view.commands();
                let spawned = commands.spawn();
                commands.insert(spawned, Second(7));
                commands.insert(spawned, Lazy(3));
                let removed = commands.spawn();
                commands.insert(removed, First(9));
                commands.despawn(removed);
                commands.insert_resource(Total(42));
                commands.remove::<First>(entity);
                commands.ensure_column::<Second>();
            },
        );
        schedule
    }

    #[test]
    fn command_buffers_spawn_despawn_and_create_columns_on_demand() {
        let (mut world, entity) = command_world();
        assert!(world.column::<Second>().is_none());
        assert!(world.column::<Lazy>().is_none());
        let mut schedule = command_schedule(entity);
        schedule.run(&mut world);
        assert!(world.column::<Second>().is_some());
        assert!(world.column::<Lazy>().is_some());
        assert!(!world.contains::<First>(entity));
        assert_eq!(world.resource::<Total>(), Some(&Total(42)));
        let seconds: Vec<_> = world.iter::<Second>().map(|(_, held)| held.0).collect();
        assert_eq!(seconds, [7]);
        assert_eq!(world.iter::<Lazy>().next().unwrap().1.0, 3);
        assert_eq!(world.len(), 2);
        let (mut direct, entity) = command_world();
        let spawned = direct.spawn();
        direct.insert(spawned, Second(7));
        direct.insert(spawned, Lazy(3));
        let removed = direct.spawn();
        direct.insert(removed, First(9));
        direct.despawn(removed);
        direct.insert_resource(Total(42));
        direct.remove::<First>(entity);
        assert_eq!(digest(&world), digest(&direct));
    }

    #[test]
    fn command_buffers_apply_deterministically_in_order() {
        let build = || {
            let (mut world, entity) = command_world();
            let mut schedule = command_schedule(entity);
            schedule.run(&mut world);
            world
        };
        let first = build();
        let second = build();
        assert_eq!(digest(&first), digest(&second));
    }

    #[test]
    fn command_buffers_wait_for_the_batch_boundary() {
        let (mut world, entity) = command_world();
        let mut schedule = Schedule::new();
        schedule.add_parallel(
            Access::new()
                .write_world()
                .declare_component_write::<First>(),
            move |view| {
                let mut commands = view.commands();
                commands.insert(entity, First(2));
                assert_eq!(view.get::<First>(entity), Some(&First(1)));
            },
        );
        schedule.run(&mut world);
        assert_eq!(world.get::<First>(entity), Some(&First(2)));
    }

    #[test]
    #[should_panic(expected = "without declaring write_world")]
    fn command_buffers_reject_undeclared_spawns() {
        let mut world = World::new();
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new(), |view| {
            let _ = view.commands().spawn();
        });
        schedule.run(&mut world);
    }

    #[test]
    #[should_panic(expected = "without declaring it")]
    fn command_buffers_reject_undeclared_component_writes() {
        let mut world = World::new();
        let entity = world.spawn();
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_world(), move |view| {
            view.commands().insert(entity, First(2));
        });
        schedule.run(&mut world);
    }

    #[test]
    fn access_covers_every_read_and_write_of_a_command() {
        let required = Access::new()
            .write_world()
            .write_component::<First>()
            .read_resource::<Total>();
        let held = Access::new()
            .write_world()
            .write_component::<First>()
            .write_resource::<Total>();
        assert!(held.covers(&required));
        assert!(!required.covers(&held));
        assert!(!Access::new().write_world().covers(&required));
        assert!(!Access::new().read_component::<First>().covers(&required));
        assert!(
            Access::new()
                .write_world()
                .merge(&Access::new().write_component::<Second>())
                .covers(&Access::new().write_world().write_component::<Second>())
        );
    }

    #[test]
    fn command_buffers_run_declared_world_commands() {
        let (mut world, entity) = command_world();
        let mut schedule = Schedule::new();
        schedule.add_parallel(
            Access::new()
                .write_world()
                .declare_component_write::<First>()
                .write_resource::<Total>(),
            move |view| {
                let access = Access::new()
                    .write_world()
                    .write_component::<First>()
                    .write_resource::<Total>();
                view.commands().run(access, move |world, _| {
                    world.insert(entity, First(5));
                    world.insert_resource(Total(9));
                });
            },
        );
        schedule.run(&mut world);
        assert_eq!(world.get::<First>(entity), Some(&First(5)));
        assert_eq!(world.resource::<Total>(), Some(&Total(9)));
    }

    #[test]
    #[should_panic(expected = "does not declare")]
    fn command_buffers_reject_undeclared_world_commands() {
        let mut world = World::new();
        let mut schedule = Schedule::new();
        schedule.add_parallel(
            Access::new()
                .write_world()
                .declare_component_write::<First>(),
            move |view| {
                let access = Access::new()
                    .write_world()
                    .declare_component_write::<Second>();
                view.commands().run(access, |_, _| {});
            },
        );
        schedule.run(&mut world);
    }

    #[test]
    #[should_panic(expected = "declares write_world")]
    fn command_buffers_reject_world_commands_without_write_world() {
        let mut world = World::new();
        let mut schedule = Schedule::new();
        schedule.add_parallel(Access::new().write_world(), move |view| {
            view.commands()
                .run(Access::new().write_resource::<Total>(), |_, _| {});
        });
        schedule.run(&mut world);
    }

    #[test]
    fn command_buffers_discard_commands_of_a_panicking_system() {
        let (mut world, _) = command_world();
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let trigger = Arc::clone(&armed);
        let mut schedule = Schedule::new();
        schedule.add_parallel(
            Access::new()
                .write_world()
                .declare_component_write::<Second>()
                .write_resource::<Total>(),
            move |view| {
                view.commands().insert_resource(Total(99));
                assert!(
                    !trigger.swap(false, Ordering::SeqCst),
                    "armed command failure"
                );
            },
        );
        let failed = std::panic::catch_unwind(AssertUnwindSafe(|| schedule.run(&mut world)));
        assert!(failed.is_err());
        assert_eq!(world.resource::<Total>(), Some(&Total(0)));
        assert!(world.column::<Second>().is_none());
        schedule.run(&mut world);
        assert_eq!(world.resource::<Total>(), Some(&Total(99)));
    }
}

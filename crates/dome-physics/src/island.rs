use crate::body::{Body, BodyKind};
use dome_ecs::{State, StateHasher};

pub(crate) const SLEEP_LINEAR: f32 = 0.03;
pub(crate) const SLEEP_ANGULAR: f32 = 0.03;
pub(crate) const SLEEP_TIME: f32 = 0.5;

#[derive(Default)]
pub(crate) struct Islands {
    parents: Vec<usize>,
    levels: Vec<u32>,
    frontier: Vec<usize>,
    slow: Vec<bool>,
    moving: Vec<bool>,
    clock: Vec<f32>,
    next: Vec<f32>,
}

impl Islands {
    pub(crate) fn build(&mut self, bodies: &[Body], adjacency: &[Vec<usize>]) {
        assert!(
            bodies.len() == adjacency.len(),
            "the islands of {} bodies walk a graph of {}",
            bodies.len(),
            adjacency.len(),
        );
        self.join(bodies, adjacency);
        self.level(bodies, adjacency);
    }

    fn join(&mut self, bodies: &[Body], adjacency: &[Vec<usize>]) {
        let count = bodies.len();
        self.parents.clear();
        self.parents.extend(0..count);
        for (at, neighbours) in adjacency.iter().enumerate() {
            if bodies[at].rigid.kind != BodyKind::Dynamic {
                continue;
            }
            for other in neighbours.iter().copied() {
                if bodies[other].rigid.kind == BodyKind::Dynamic {
                    self.attach(at, other);
                }
            }
        }
    }

    fn level(&mut self, bodies: &[Body], adjacency: &[Vec<usize>]) {
        let count = bodies.len();
        self.levels.clear();
        self.levels.resize(count, u32::MAX);
        self.frontier.clear();
        for (at, body) in bodies.iter().enumerate() {
            if body.rigid.kind == BodyKind::Dynamic {
                continue;
            }
            self.levels[at] = 0;
            self.frontier.push(at);
        }
        self.walk(adjacency);
        for at in 0..count {
            if self.levels[at] != u32::MAX {
                continue;
            }
            self.levels[at] = 0;
            self.frontier.push(at);
            self.walk(adjacency);
        }
        self.frontier.clear();
    }

    fn walk(&mut self, adjacency: &[Vec<usize>]) {
        let mut head = 0;
        while head < self.frontier.len() {
            let at = self.frontier[head];
            head += 1;
            let next = self.levels[at] + 1;
            for other in &adjacency[at] {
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

    pub(crate) fn settle(&mut self, bodies: &mut [Body], driven: &[bool], delta: f32) {
        let count = bodies.len();
        assert!(
            self.parents.len() == count,
            "the islands of {count} bodies settle {}",
            self.parents.len(),
        );
        self.slow.clear();
        self.slow.resize(count, true);
        self.moving.clear();
        self.moving.resize(count, false);
        self.clock.clear();
        self.clock.resize(count, f32::INFINITY);
        for (at, body) in bodies.iter().enumerate() {
            if body.rigid.kind != BodyKind::Dynamic {
                continue;
            }
            let root = self.root(at);
            let held = body.slow(delta);
            if !held || driven[at] || !body.rigid.can_sleep() {
                self.slow[root] = false;
            }
            if !held {
                self.moving[root] = true;
            }
            let time = if body.rigid.is_sleeping() {
                SLEEP_TIME
            } else {
                body.rigid.sleep_time()
            };
            self.clock[root] = self.clock[root].min(time);
        }
        self.next.clear();
        self.next.resize(count, 0.0);
        for at in 0..count {
            if !self.owns(at) {
                continue;
            }
            self.next[at] = if self.slow[at] {
                self.clock[at].min(SLEEP_TIME) + delta
            } else {
                0.0
            };
        }
        for (at, body) in bodies.iter_mut().enumerate() {
            if body.rigid.kind != BodyKind::Dynamic {
                continue;
            }
            let root = self.root(at);
            let moving = self.moving[root];
            let next = self.next[root];
            if moving {
                body.wake();
            } else {
                body.rigid.set_sleep_time(next);
                if next >= SLEEP_TIME {
                    body.sleep();
                }
            }
        }
    }

    fn attach(&mut self, first: usize, second: usize) {
        let left = self.root(first);
        let right = self.root(second);
        if left != right {
            self.parents[right] = left;
        }
    }

    fn root(&mut self, at: usize) -> usize {
        let mut held = at;
        while self.parents[held] != held {
            self.parents[held] = self.parents[self.parents[held]];
            held = self.parents[held];
        }
        held
    }

    fn owns(&mut self, at: usize) -> bool {
        self.root(at) == at
    }
}

impl State for Islands {
    fn feed_state(&self, state: &mut StateHasher) {
        self.parents.as_slice().feed_state(state);
        state.feed_u64(self.levels.len() as u64);
        for level in &self.levels {
            state.feed_u32(*level);
        }
        self.frontier.as_slice().feed_state(state);
        self.slow.feed_state(state);
        self.moving.feed_state(state);
        self.clock.feed_state(state);
        self.next.feed_state(state);
    }
}

#[cfg(test)]
impl Islands {
    pub(crate) fn perturb(&mut self) {
        self.levels.push(u32::MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::digest_state;

    #[test]
    fn every_island_cache_field_reaches_the_digest() {
        let base = Islands::default();
        let before = digest_state(&base);
        let mut held = Islands::default();
        held.parents.push(1);
        assert_ne!(before, digest_state(&held), "parents");
        let mut held = Islands::default();
        held.levels.push(1);
        assert_ne!(before, digest_state(&held), "levels");
        let mut held = Islands::default();
        held.frontier.push(1);
        assert_ne!(before, digest_state(&held), "frontier");
        let mut held = Islands::default();
        held.slow.push(true);
        assert_ne!(before, digest_state(&held), "slow");
        let mut held = Islands::default();
        held.moving.push(true);
        assert_ne!(before, digest_state(&held), "moving");
        let mut held = Islands::default();
        held.clock.push(1.0);
        assert_ne!(before, digest_state(&held), "clock");
        let mut held = Islands::default();
        held.next.push(1.0);
        assert_ne!(before, digest_state(&held), "next");
    }
}

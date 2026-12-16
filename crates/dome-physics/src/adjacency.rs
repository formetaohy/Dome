use crate::sparse::Sparse;
use dome_ecs::{State, StateHasher};

#[derive(Default)]
pub(crate) struct Adjacency {
    links: Vec<Sparse>,
}

pub(crate) struct Pairs<'a> {
    links: &'a [Sparse],
    first: usize,
    second: usize,
}

impl Adjacency {
    pub(crate) fn push(&mut self) {
        self.links.push(Sparse::default());
    }

    pub(crate) fn reset(&mut self, count: usize) {
        self.links.truncate(count);
        self.links.resize_with(count, Sparse::default);
        for held in &mut self.links {
            held.clear();
        }
    }

    pub(crate) fn link(&mut self, first: usize, second: usize) -> bool {
        let forward = self.links[first].insert(second as u32);
        let backward = if first == second {
            forward
        } else {
            self.links[second].insert(first as u32)
        };
        assert_eq!(
            forward, backward,
            "the adjacency of body {first} and body {second} holds their link on one side alone",
        );
        forward
    }

    pub(crate) fn unlink(&mut self, first: usize, second: usize) -> bool {
        let forward = self.links[first].remove(second as u32);
        let backward = if first == second {
            forward
        } else {
            self.links[second].remove(first as u32)
        };
        assert_eq!(
            forward, backward,
            "the adjacency of body {first} and body {second} drops their link on one side alone",
        );
        forward
    }

    pub(crate) fn linked(&self, first: usize, second: usize) -> bool {
        let forward = self.links[first].contains(second as u32);
        let backward = self.links[second].contains(first as u32);
        assert_eq!(
            forward, backward,
            "the adjacency of body {first} and body {second} holds their link on one side alone",
        );
        forward
    }

    pub(crate) fn partners(&self, at: usize) -> impl Iterator<Item = u32> + '_ {
        self.links[at].iter()
    }

    pub(crate) fn pairs(&self) -> Pairs<'_> {
        Pairs {
            links: &self.links,
            first: 0,
            second: 0,
        }
    }

    pub(crate) fn drop_body(&mut self, at: usize) {
        let dropped = std::mem::take(&mut self.links[at]);
        for other in dropped.iter() {
            if other as usize == at {
                continue;
            }
            assert!(
                self.links[other as usize].remove(at as u32),
                "the adjacency of body {other} loses the link to body {at} before body {at} does",
            );
        }
        let last = self.links.len() - 1;
        if at != last {
            let moved = std::mem::take(&mut self.links[last]);
            for other in moved.iter() {
                let other = other as usize;
                assert!(
                    other != at && other != last,
                    "the adjacency of body {last} links the body {other} it leaves behind",
                );
                let held = &mut self.links[other];
                assert!(
                    held.remove(last as u32) && held.insert(at as u32),
                    "the adjacency of body {other} loses the link to body {last} it holds",
                );
            }
            self.links[at] = moved;
        }
        self.links.truncate(last);
    }
}

impl Iterator for Pairs<'_> {
    type Item = (usize, usize);

    fn next(&mut self) -> Option<Self::Item> {
        while self.first < self.links.len() {
            let held = &self.links[self.first];
            while self.second < held.len() {
                let other = held.at(self.second) as usize;
                self.second += 1;
                if self.first < other {
                    return Some((self.first, other));
                }
            }
            self.first += 1;
            self.second = 0;
        }
        None
    }
}

impl State for Adjacency {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.links.len() as u64);
        for held in &self.links {
            state.feed_u64(held.len() as u64);
            for value in held.iter() {
                state.feed_u32(value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::digest_state;

    #[test]
    fn adjacency_links_reach_the_digest() {
        let mut held = Adjacency::default();
        held.reset(2);
        let before = digest_state(&held);
        assert!(held.link(0, 1));
        let linked = digest_state(&held);
        assert_ne!(before, linked);
        assert!(held.unlink(0, 1));
        assert_eq!(before, digest_state(&held));
        assert!(held.link(0, 1));
        held.push();
        assert_ne!(linked, digest_state(&held));
    }

    #[test]
    fn adjacency_digest_ignores_link_order() {
        let mut first = Adjacency::default();
        first.reset(2);
        first.link(0, 1);
        let mut second = Adjacency::default();
        second.reset(2);
        second.link(1, 0);
        assert_eq!(digest_state(&first), digest_state(&second));

        let mut forward = Adjacency::default();
        forward.reset(3);
        forward.link(0, 1);
        forward.link(0, 2);
        let mut backward = Adjacency::default();
        backward.reset(3);
        backward.link(0, 2);
        backward.link(0, 1);
        assert_eq!(digest_state(&forward), digest_state(&backward));
    }
}

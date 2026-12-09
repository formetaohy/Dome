use crate::contact::Manifold;
use dome_math::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Pair {
    pub(crate) first: usize,
    pub(crate) second: usize,
    pub(crate) first_part: usize,
    pub(crate) second_part: usize,
}

impl Pair {
    pub(crate) fn new(first: usize, second: usize, first_part: usize, second_part: usize) -> Self {
        Self {
            first,
            second,
            first_part,
            second_part,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Poses {
    pub(crate) first: (Vec3, Quat),
    pub(crate) second: (Vec3, Quat),
}

impl Poses {
    pub(crate) fn new(first: (Vec3, Quat), second: (Vec3, Quat)) -> Self {
        Self { first, second }
    }

    pub(crate) fn turned(self) -> Self {
        Self {
            first: self.second,
            second: self.first,
        }
    }
}

pub(crate) struct Detected {
    pub(crate) pair: Pair,
    pub(crate) poses: Poses,
    pub(crate) manifold: Manifold,
}

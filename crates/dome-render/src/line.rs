use dome_ecs::{State, StateHasher};
use dome_math::{Vec3, Vec4};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub start: Vec3,
    pub end: Vec3,
    pub color: Vec4,
}

#[derive(Clone, Debug, Default)]
pub struct Lines {
    lines: Vec<Line>,
}

impl Lines {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, start: Vec3, end: Vec3, color: Vec4) {
        self.lines.push(Line { start, end, color });
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }
}

impl State for Line {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_vec3(self.start);
        state.feed_vec3(self.end);
        state.feed_vec4(self.color);
    }
}

impl State for Lines {
    fn feed_state(&self, state: &mut StateHasher) {
        self.lines.feed_state(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn every_line_field_reaches_the_digest() {
        let line = Line {
            start: Vec3::ZERO,
            end: Vec3::X,
            color: Vec4::ONE,
        };
        let rest = digest(&line);
        assert_ne!(
            rest,
            digest(&Line {
                start: Vec3::Y,
                ..line
            })
        );
        assert_ne!(
            rest,
            digest(&Line {
                end: Vec3::Z,
                ..line
            })
        );
        assert_ne!(
            rest,
            digest(&Line {
                color: Vec4::ZERO,
                ..line
            })
        );
        let mut lines = Lines::new();
        lines.push(Vec3::ZERO, Vec3::X, Vec4::ONE);
        let one = digest(&lines);
        assert_ne!(digest(&Lines::new()), one);
        lines.push(Vec3::ZERO, Vec3::Y, Vec4::ONE);
        assert_ne!(one, digest(&lines));
    }
}

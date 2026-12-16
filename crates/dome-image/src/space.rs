#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum ColorSpace {
    Srgb,
    Linear,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Spaces {
    srgb: bool,
    linear: bool,
}

impl Spaces {
    pub const SRGB: Self = Self {
        srgb: true,
        linear: false,
    };

    pub const LINEAR: Self = Self {
        srgb: false,
        linear: true,
    };

    pub const BOTH: Self = Self {
        srgb: true,
        linear: true,
    };

    pub const fn of(color: ColorSpace) -> Self {
        match color {
            ColorSpace::Srgb => Self::SRGB,
            ColorSpace::Linear => Self::LINEAR,
        }
    }

    pub const fn with(self, color: ColorSpace) -> Self {
        match color {
            ColorSpace::Srgb => Self {
                srgb: true,
                linear: self.linear,
            },
            ColorSpace::Linear => Self {
                srgb: self.srgb,
                linear: true,
            },
        }
    }

    pub const fn holds(self, color: ColorSpace) -> bool {
        match color {
            ColorSpace::Srgb => self.srgb,
            ColorSpace::Linear => self.linear,
        }
    }

    pub const fn count(self) -> usize {
        self.srgb as usize + self.linear as usize
    }

    pub fn each(self) -> impl Iterator<Item = ColorSpace> {
        [ColorSpace::Srgb, ColorSpace::Linear]
            .into_iter()
            .filter(move |color| self.holds(*color))
    }
}

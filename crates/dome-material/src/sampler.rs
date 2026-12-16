use dome_ecs::{State, StateHasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilterMode {
    Linear,
    Nearest,
}

impl FilterMode {
    pub const ALL: [Self; 2] = [Self::Linear, Self::Nearest];
    pub const NAMES: &'static [&'static str] = &["linear", "nearest"];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::Nearest => "nearest",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MipFilter {
    None,
    Linear,
    Nearest,
}

impl MipFilter {
    pub const ALL: [Self; 3] = [Self::None, Self::Linear, Self::Nearest];
    pub const NAMES: &'static [&'static str] = &["none", "linear", "nearest"];

    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Linear => "linear",
            Self::Nearest => "nearest",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AddressMode {
    Repeat,
    MirrorRepeat,
    ClampToEdge,
}

impl AddressMode {
    pub const ALL: [Self; 3] = [Self::Repeat, Self::MirrorRepeat, Self::ClampToEdge];
    pub const NAMES: &'static [&'static str] = &["repeat", "mirror", "clamp"];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Repeat => "repeat",
            Self::MirrorRepeat => "mirror",
            Self::ClampToEdge => "clamp",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|held| held.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CompareFunction {
    Never = 0,
    Less = 1,
    Equal = 2,
    LessEqual = 3,
    Greater = 4,
    NotEqual = 5,
    GreaterEqual = 6,
    Always = 7,
}

impl CompareFunction {
    pub const ALL: [Self; 8] = [
        Self::Never,
        Self::Less,
        Self::Equal,
        Self::LessEqual,
        Self::Greater,
        Self::NotEqual,
        Self::GreaterEqual,
        Self::Always,
    ];

    pub const fn code(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SamplerDesc {
    pub min_filter: FilterMode,
    pub mag_filter: FilterMode,
    pub mip_filter: MipFilter,
    pub address_mode_u: AddressMode,
    pub address_mode_v: AddressMode,
    pub compare: Option<CompareFunction>,
}

impl Default for SamplerDesc {
    fn default() -> Self {
        Self {
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            mip_filter: MipFilter::Linear,
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            compare: None,
        }
    }
}

impl SamplerDesc {
    pub const fn trilinear(&self) -> bool {
        matches!(self.min_filter, FilterMode::Linear)
            && matches!(self.mag_filter, FilterMode::Linear)
            && matches!(self.mip_filter, MipFilter::Linear)
    }

    pub const fn mipmapped(&self) -> bool {
        !matches!(self.mip_filter, MipFilter::None)
    }

    pub const fn lod_max(&self) -> f32 {
        match self.mip_filter {
            MipFilter::None => 0.0,
            MipFilter::Linear | MipFilter::Nearest => 32.0,
        }
    }
}

impl State for FilterMode {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(match self {
            Self::Linear => 0,
            Self::Nearest => 1,
        });
    }
}

impl State for MipFilter {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(match self {
            Self::None => 0,
            Self::Linear => 1,
            Self::Nearest => 2,
        });
    }
}

impl State for AddressMode {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(match self {
            Self::Repeat => 0,
            Self::MirrorRepeat => 1,
            Self::ClampToEdge => 2,
        });
    }
}

impl State for CompareFunction {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(self.code());
    }
}

impl State for SamplerDesc {
    fn feed_state(&self, state: &mut StateHasher) {
        self.min_filter.feed_state(state);
        self.mag_filter.feed_state(state);
        self.mip_filter.feed_state(state);
        self.address_mode_u.feed_state(state);
        self.address_mode_v.feed_state(state);
        self.compare.feed_state(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_enums_roundtrip_their_names() {
        for mode in FilterMode::ALL {
            assert_eq!(FilterMode::of(mode.name()), Some(mode));
        }
        for mode in MipFilter::ALL {
            assert_eq!(MipFilter::of(mode.name()), Some(mode));
        }
        for mode in AddressMode::ALL {
            assert_eq!(AddressMode::of(mode.name()), Some(mode));
        }
        assert_eq!(FilterMode::NAMES, ["linear", "nearest"]);
        assert_eq!(MipFilter::NAMES, ["none", "linear", "nearest"]);
        assert_eq!(AddressMode::NAMES, ["repeat", "mirror", "clamp"]);
        assert_eq!(FilterMode::of("cubic"), None);
    }

    #[test]
    fn default_sampler_matches_the_shared_material_sampling() {
        let desc = SamplerDesc::default();
        assert_eq!(desc.min_filter, FilterMode::Linear);
        assert_eq!(desc.mag_filter, FilterMode::Linear);
        assert_eq!(desc.mip_filter, MipFilter::Linear);
        assert_eq!(desc.address_mode_u, AddressMode::Repeat);
        assert_eq!(desc.address_mode_v, AddressMode::Repeat);
        assert_eq!(desc.compare, None);
        assert!(desc.trilinear());
        assert!(desc.mipmapped());
        assert_eq!(desc.lod_max(), 32.0);
        assert_eq!(
            SamplerDesc {
                mip_filter: MipFilter::None,
                ..desc
            }
            .lod_max(),
            0.0
        );
    }

    #[test]
    fn sampler_fields_reach_the_digest() {
        let base = SamplerDesc::default();
        let digest = |desc: SamplerDesc| {
            let mut state = StateHasher::new();
            desc.feed_state(&mut state);
            state.finish()
        };
        let rest = digest(base);
        for desc in [
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                ..base
            },
            SamplerDesc {
                mag_filter: FilterMode::Nearest,
                ..base
            },
            SamplerDesc {
                mip_filter: MipFilter::Nearest,
                ..base
            },
            SamplerDesc {
                address_mode_u: AddressMode::ClampToEdge,
                ..base
            },
            SamplerDesc {
                address_mode_v: AddressMode::ClampToEdge,
                ..base
            },
            SamplerDesc {
                compare: Some(CompareFunction::LessEqual),
                ..base
            },
        ] {
            assert_ne!(rest, digest(desc));
        }
    }
}

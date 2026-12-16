use crate::graph::{BusParams, Layout};
use crate::source::Input;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Voice {
    pub(crate) slot: u32,
    pub(crate) token: u32,
}

#[derive(Debug)]
pub(crate) enum Command {
    Play {
        voice: Voice,
        input: Input,
        bus: Option<String>,
        gain: f32,
        pan: f32,
        cutoff: f32,
        looping: bool,
        pitch: f32,
        start: u64,
    },
    Update {
        voice: Voice,
        gain: f32,
        pan: f32,
        cutoff: f32,
        pitch: f32,
    },
    Route {
        voice: Voice,
        bus: Option<String>,
    },
    Replace {
        voice: Voice,
        input: Input,
        seek: u64,
        looping: bool,
    },
    Stop {
        voice: Voice,
    },
    Layout {
        layout: Arc<Layout>,
        params: Arc<Vec<BusParams>>,
    },
    Params {
        params: Arc<Vec<BusParams>>,
    },
    Master {
        gain: f32,
    },
    Paused {
        paused: bool,
    },
}

impl dome_ecs::State for Voice {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        state.feed_u32(self.slot);
        state.feed_u32(self.token);
    }
}

impl Command {
    pub(crate) fn master(gain: f32) -> Self {
        assert!(
            gain.is_finite() && (0.0..=1.0).contains(&gain),
            "the audio mixer of gain {gain} leaves the range from silence to unity",
        );
        Self::Master { gain }
    }

    pub(crate) fn releases(&self) -> usize {
        match self {
            Self::Play { .. } => 2,
            Self::Stop { .. } | Self::Replace { .. } | Self::Params { .. } | Self::Route { .. } => {
                1
            }
            Self::Layout { .. } => 2,
            Self::Update { .. } | Self::Master { .. } | Self::Paused { .. } => 0,
        }
    }
}

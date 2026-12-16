use crate::command::Voice;
use crate::component::AudioSource;
use crate::playback::{Playback, State as PlaybackState};
use dome_ecs::{Entity, State, StateHasher};
use std::collections::BTreeMap;

pub(crate) const MISSING_BEATS: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate {
    Natural,
    Stopped,
    Preempted,
}

pub(crate) struct Playing {
    pub(crate) voice: Voice,
    pub(crate) state: PlaybackState,
    pub(crate) fate: Fate,
    pub(crate) position: u64,
    pub(crate) starved: u64,
    pub(crate) missing: u32,
    pub(crate) sequence: u64,
    pub(crate) generation: u64,
    pub(crate) last: Params,
    pub(crate) bus: String,
    pub(crate) looping: bool,
    pub(crate) start: u64,
    pub(crate) priority: u8,
    pub(crate) source_fingerprint: u64,
    pub(crate) pitch: f32,
}

impl Playing {
    pub(crate) fn rebinds(&self, source: &AudioSource) -> bool {
        self.source_fingerprint != source.source().fingerprint() || self.looping != source.looping()
    }
}

impl State for Fate {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(match self {
            Self::Natural => 0,
            Self::Stopped => 1,
            Self::Preempted => 2,
        });
    }
}

impl State for Params {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_f32(self.gain);
        state.feed_f32(self.pan);
        state.feed_f32(self.cutoff);
    }
}

impl State for End {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(match self {
            Self::Played => 0,
            Self::Lost => 1,
        });
    }
}

impl State for Playing {
    fn feed_state(&self, state: &mut StateHasher) {
        self.voice.feed_state(state);
        state.feed_u32(self.state.code());
        self.fate.feed_state(state);
        state.feed_u64(self.position);
        state.feed_u64(self.starved);
        state.feed_u32(self.missing);
        state.feed_u64(self.sequence);
        state.feed_u64(self.generation);
        self.last.feed_state(state);
        self.bus.feed_state(state);
        state.feed_bool(self.looping);
        state.feed_u64(self.start);
        state.feed_u32(u32::from(self.priority));
        state.feed_u64(self.source_fingerprint);
        state.feed_f32(self.pitch);
    }
}

impl State for Voices {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u32(self.tokens);
        state.feed_u64(self.sequences);
        self.occupied.feed_state(state);
        state.feed_u64(self.playing.len() as u64);
        for (entity, playing) in &self.playing {
            entity.feed_state(state);
            playing.feed_state(state);
        }
        state.feed_u64(self.suspended.len() as u64);
        for (entity, value) in &self.suspended {
            entity.feed_state(state);
            value.feed_state(state);
        }
        state.feed_u64(self.owners.len() as u64);
        for (token, entity) in &self.owners {
            token.feed_state(state);
            entity.feed_state(state);
        }
        self.finished.feed_state(state);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum End {
    Played,
    Lost,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Params {
    pub(crate) gain: f32,
    pub(crate) pan: f32,
    pub(crate) cutoff: f32,
}

pub(crate) struct Voices {
    pub(crate) tokens: u32,
    pub(crate) sequences: u64,
    occupied: Vec<bool>,
    pub(crate) playing: BTreeMap<Entity, Playing>,
    pub(crate) suspended: BTreeMap<Entity, (u64, u64)>,
    owners: BTreeMap<u32, Entity>,
    pub(crate) finished: Vec<(Entity, u64)>,
}

impl Voices {
    pub(crate) fn new(capacity: usize) -> Self {
        assert!(
            capacity > 0 && capacity <= u32::MAX as usize,
            "a voice ledger of {capacity} slots spans no voice",
        );
        Self {
            tokens: 1,
            sequences: 0,
            occupied: vec![false; capacity],
            playing: BTreeMap::new(),
            suspended: BTreeMap::new(),
            owners: BTreeMap::new(),
            finished: Vec::new(),
        }
    }

    pub(crate) fn token(&mut self) -> u32 {
        let token = self.tokens;
        self.tokens = self
            .tokens
            .checked_add(1)
            .expect("the audio mixer does not hand out four billion voices");
        token
    }

    pub(crate) fn sequence(&mut self) -> u64 {
        let sequence = self.sequences;
        self.sequences = self.sequences.wrapping_add(1);
        sequence
    }

    pub(crate) fn reserve(&self, playback: &Playback) -> Option<u32> {
        (0..self.occupied.len() as u32).find(|slot| {
            !self.occupied[*slot as usize] && playback.report(*slot as usize).is_none()
        })
    }

    pub(crate) fn victim(&self, priority: u8, gain: f32) -> Option<Entity> {
        let (entity, playing) = self.playing.iter().min_by(|(_, left), (_, right)| {
            left.priority
                .cmp(&right.priority)
                .then_with(|| left.last.gain.total_cmp(&right.last.gain))
                .then_with(|| left.sequence.cmp(&right.sequence))
        })?;
        let worth = playing.priority < priority
            || (playing.priority == priority && playing.last.gain <= gain);
        worth.then_some(*entity)
    }

    pub(crate) fn attach(&mut self, entity: Entity, playing: Playing) {
        self.occupied[playing.voice.slot as usize] = true;
        self.owners.insert(playing.voice.token, entity);
        self.playing.insert(entity, playing);
    }

    pub(crate) fn detach(&mut self, entity: Entity) -> Option<Playing> {
        let playing = self.playing.remove(&entity)?;
        self.occupied[playing.voice.slot as usize] = false;
        self.owners.remove(&playing.voice.token);
        Some(playing)
    }

    pub(crate) fn owner(&self, token: u32) -> Option<Entity> {
        self.owners.get(&token).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Voice;
    use crate::playback::State as PlaybackState;
    use dome_ecs::World;

    fn entity() -> Entity {
        World::new().spawn()
    }

    fn digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    fn sample_playing() -> Playing {
        Playing {
            voice: Voice { slot: 1, token: 2 },
            state: PlaybackState::Playing,
            fate: Fate::Natural,
            position: 3,
            starved: 4,
            missing: 5,
            sequence: 6,
            generation: 7,
            last: Params {
                gain: 0.5,
                pan: 0.0,
                cutoff: 1.0,
            },
            bus: String::from("master"),
            looping: false,
            start: 8,
            priority: 9,
            source_fingerprint: 10,
            pitch: 1.0,
        }
    }

    #[test]
    fn every_playing_voice_field_reaches_the_digest() {
        let before = digest(&sample_playing());
        let mut held = sample_playing();
        held.voice = Voice { slot: 2, token: 2 };
        assert_ne!(before, digest(&held), "voice");
        let mut held = sample_playing();
        held.state = PlaybackState::Fading;
        assert_ne!(before, digest(&held), "state");
        let mut held = sample_playing();
        held.fate = Fate::Stopped;
        assert_ne!(before, digest(&held), "fate");
        let mut held = sample_playing();
        held.position = 4;
        assert_ne!(before, digest(&held), "position");
        let mut held = sample_playing();
        held.starved = 5;
        assert_ne!(before, digest(&held), "starved");
        let mut held = sample_playing();
        held.missing = 6;
        assert_ne!(before, digest(&held), "missing");
        let mut held = sample_playing();
        held.sequence = 7;
        assert_ne!(before, digest(&held), "sequence");
        let mut held = sample_playing();
        held.generation = 8;
        assert_ne!(before, digest(&held), "generation");
        let mut held = sample_playing();
        held.last.pan = 0.25;
        assert_ne!(before, digest(&held), "last");
        let mut held = sample_playing();
        held.bus = String::from("reverb");
        assert_ne!(before, digest(&held), "bus");
        let mut held = sample_playing();
        held.looping = true;
        assert_ne!(before, digest(&held), "looping");
        let mut held = sample_playing();
        held.start = 9;
        assert_ne!(before, digest(&held), "start");
        let mut held = sample_playing();
        held.priority = 10;
        assert_ne!(before, digest(&held), "priority");
        let mut held = sample_playing();
        held.source_fingerprint = 11;
        assert_ne!(before, digest(&held), "source_fingerprint");
        let mut held = sample_playing();
        held.pitch = 2.0;
        assert_ne!(before, digest(&held), "pitch");
    }

    #[test]
    fn every_voice_ledger_field_reaches_the_digest() {
        let before = digest(&Voices::new(4));
        let mut held = Voices::new(4);
        held.tokens = 2;
        assert_ne!(before, digest(&held), "tokens");
        let mut held = Voices::new(4);
        held.sequences = 1;
        assert_ne!(before, digest(&held), "sequences");
        let mut held = Voices::new(4);
        held.occupied[0] = true;
        assert_ne!(before, digest(&held), "occupied");
        let mut held = Voices::new(4);
        held.playing.insert(entity(), sample_playing());
        assert_ne!(before, digest(&held), "playing");
        let mut held = Voices::new(4);
        held.suspended.insert(entity(), (1, 2));
        assert_ne!(before, digest(&held), "suspended");
        let mut held = Voices::new(4);
        held.owners.insert(5, entity());
        assert_ne!(before, digest(&held), "owners");
        let mut held = Voices::new(4);
        held.finished.push((entity(), 1));
        assert_ne!(before, digest(&held), "finished");
    }

    #[test]
    fn playing_params_and_endings_reach_the_digest() {
        let params = Params {
            gain: 1.0,
            pan: 0.0,
            cutoff: 1.0,
        };
        let before = digest(&params);
        assert_ne!(
            before,
            digest(&Params {
                gain: 0.5,
                ..params
            })
        );
        assert_ne!(before, digest(&Params { pan: 0.5, ..params }));
        assert_ne!(
            before,
            digest(&Params {
                cutoff: 0.5,
                ..params
            })
        );
        assert_ne!(digest(&End::Played), digest(&End::Lost));
        assert_ne!(digest(&Fate::Natural), digest(&Fate::Stopped));
        assert_ne!(digest(&Fate::Stopped), digest(&Fate::Preempted));
    }
}

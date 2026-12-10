use crate::command::Voice;
use crate::component::AudioSource;
use crate::playback::{Playback, State};
use dome_ecs::Entity;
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
    pub(crate) state: State,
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
    pub(crate) source: u64,
    pub(crate) pitch: f32,
}

impl Playing {
    pub(crate) fn rebinds(&self, source: &AudioSource) -> bool {
        self.source != source.source().identity() || self.looping != source.looping()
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

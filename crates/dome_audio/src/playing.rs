use crate::command::Voice;
use crate::component::AudioSource;
use crate::playback::State;
use dome_ecs::Entity;
use std::collections::BTreeMap;

pub(crate) const MISSING_BEATS: u32 = 4;

pub(crate) struct Playing {
    pub(crate) voice: Voice,
    pub(crate) state: State,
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
    pub(crate) source: usize,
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

pub(crate) struct Stopping {
    pub(crate) voice: Voice,
    pub(crate) missing: u32,
}

pub(crate) enum Seized {
    Free(u32),
    Stopping(u32, Stopping),
    Victim(u32, Entity),
}

impl Seized {
    pub(crate) fn slot(&self) -> u32 {
        match self {
            Self::Free(slot) | Self::Stopping(slot, _) | Self::Victim(slot, _) => *slot,
        }
    }
}

pub(crate) struct Voices {
    pub(crate) free: Vec<u32>,
    pub(crate) tokens: u32,
    pub(crate) sequences: u64,
    pub(crate) playing: BTreeMap<Entity, Playing>,
    pub(crate) stopping: Vec<Stopping>,
    pub(crate) suspended: BTreeMap<Entity, (u64, u64)>,
    pub(crate) owners: BTreeMap<u32, Entity>,
    pub(crate) finished: Vec<(Entity, u64)>,
}

impl Voices {
    pub(crate) fn new(capacity: usize) -> Self {
        assert!(
            capacity > 0 && capacity <= u32::MAX as usize,
            "a voice ledger of {capacity} slots spans no voice",
        );
        Self {
            free: (0..capacity as u32).rev().collect(),
            tokens: 1,
            sequences: 0,
            playing: BTreeMap::new(),
            stopping: Vec::new(),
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

    pub(crate) fn reserve(&mut self, priority: u8, gain: f32) -> Option<Seized> {
        if let Some(slot) = self.free.pop() {
            return Some(Seized::Free(slot));
        }
        if let Some(stopping) = self.stopping.pop() {
            return Some(Seized::Stopping(stopping.voice.slot, stopping));
        }
        let entity = self.victim(priority, gain)?;
        let slot = self.playing.get(&entity)?.voice.slot;
        Some(Seized::Victim(slot, entity))
    }

    pub(crate) fn seize(&mut self, entity: Entity) -> Option<Playing> {
        let playing = self.playing.remove(&entity)?;
        self.owners.remove(&playing.voice.token);
        Some(playing)
    }

    pub(crate) fn unreserve(&mut self, seized: Seized) {
        match seized {
            Seized::Victim(..) => {}
            Seized::Stopping(_, stopping) => self.stopping.push(stopping),
            Seized::Free(slot) => self.free.push(slot),
        }
    }
}

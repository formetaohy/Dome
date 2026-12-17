use crate::bus::{AudioBus, AudioCompressor, AudioFilter, AudioReverb, BusState};
use crate::command::{Command, Voice};
use crate::component::{AudioListener, AudioSource};
use crate::deck::Deck;
use crate::device::Hangup;
use crate::graph::{self, BusParams, Layout};
use crate::mixer::MAX_VOICES;
use crate::playback::{Playback, State as PlaybackState};
use crate::playing::{End, Fate, MISSING_BEATS, Params, Playing, Voices};
use crate::source::Source;
use crate::spatial::{self, Listener};
use dome_ecs::State as _;
use dome_ecs::{
    Access, EffectiveHidden, Entity, PreviousTransform, World, WorldTransform, WorldView,
};
use dome_math::Mat4;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub use crate::device::Unavailable as AudioUnavailable;

const RETRY: Duration = Duration::from_secs(1);

pub struct Audio {
    deck: Option<Deck>,
    failure: Option<AudioUnavailable>,
    stream_failure: Option<String>,
    retry: Instant,
    playback: Arc<Playback>,
    voices: Voices,
    beat: u64,
    underruns: u64,
    master: f32,
    paused: bool,
    sent: Option<(f32, bool)>,
    layout: Arc<Layout>,
    described: Arc<Layout>,
    bus_entities: Vec<Entity>,
    buses: Vec<BusParams>,
    scratch: Vec<BusParams>,
    queue: Vec<(std::cmp::Reverse<u8>, Entity)>,
    stale: Vec<Entity>,
    ended: Vec<(Entity, End)>,
    generation: u64,
    pending: Pending,
    revision: u64,
    reopen: bool,
    ended_events: Vec<Entity>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Synced,
    Layout,
    Params,
}

impl Audio {
    pub fn open() -> Self {
        let mut audio = Self {
            deck: None,
            failure: None,
            stream_failure: None,
            retry: Instant::now(),
            playback: Playback::new(MAX_VOICES),
            voices: Voices::new(MAX_VOICES),
            beat: 0,
            underruns: 0,
            master: 1.0,
            paused: false,
            sent: None,
            layout: Arc::new(Layout::master()),
            described: Arc::new(Layout::master()),
            bus_entities: Vec::new(),
            buses: vec![BusParams::default()],
            scratch: vec![BusParams::default()],
            queue: Vec::new(),
            stale: Vec::new(),
            ended: Vec::new(),
            generation: 0,
            pending: Pending::Synced,
            revision: 0,
            reopen: true,
            ended_events: Vec::new(),
        };
        audio.acquire();
        audio
    }

    pub fn take_ended(&mut self) -> Vec<Entity> {
        std::mem::take(&mut self.ended_events)
    }

    pub fn unavailable(&self) -> Option<&AudioUnavailable> {
        self.failure.as_ref()
    }

    pub fn take_stream_failure(&mut self) -> Option<String> {
        self.stream_failure.take()
    }

    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    pub fn reduction(&self) -> f32 {
        self.deck.as_ref().map_or(0.0, |deck| {
            f32::from_bits(deck.reduction.swap(0, Ordering::Relaxed) as u32)
        })
    }

    pub fn alive(&self) -> bool {
        self.deck.as_ref().is_some_and(Deck::alive)
    }

    pub fn active(&self) -> usize {
        self.deck
            .as_ref()
            .map_or(0, |deck| deck.active.load(Ordering::Relaxed))
    }

    pub fn master(&self) -> f32 {
        self.master
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn set_master(&mut self, gain: f32) {
        assert!(
            gain.is_finite() && (0.0..=1.0).contains(&gain),
            "the audio mixer of gain {gain} leaves the range from silence to unity",
        );
        if self.master == gain {
            return;
        }
        self.master = gain;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn buses(&self) -> impl Iterator<Item = BusState<'_>> + '_ {
        assert_eq!(
            self.layout.len(),
            self.buses.len(),
            "the audio mixer holds {} buses of {} accepted parameter sets",
            self.layout.len(),
            self.buses.len(),
        );
        self.layout
            .buses()
            .iter()
            .zip(&self.buses)
            .filter(|(bus, _)| !bus.id().is_empty())
            .map(|(bus, params)| BusState {
                id: bus.id(),
                gain_db: params.gain_db,
                mute: params.mute,
                send_db: params.send_db,
            })
    }

    fn acquire(&mut self) {
        self.retry = Instant::now() + RETRY;
        match Deck::open(Arc::clone(&self.playback)) {
            Ok(deck) => {
                self.deck = Some(deck);
                self.failure = None;
                self.reopen = true;
                self.sent = None;
                self.beat = 0;
            }
            Err(error) => {
                self.deck = None;
                self.failure = Some(error);
            }
        }
    }

    fn supervise(&mut self) {
        if let Some(deck) = &mut self.deck {
            deck.drain();
            if let Some(reason) = deck.take_failure() {
                self.stream_failure = Some(String::from(reason));
            }
            match deck.take_hangup() {
                Some(Hangup::Device(error)) => self.failure = Some(error),
                Some(Hangup::Callback(reason)) => {
                    panic!("the audio mixer stops mid frame: {reason}")
                }
                None => {}
            }
            if deck.alive() {
                return;
            }
        }
        if self.deck.is_some() {
            self.deck = None;
            self.playback.release_all();
            self.suspend_all();
            self.retry = Instant::now();
        }
        if Instant::now() < self.retry {
            return;
        }
        self.acquire();
    }

    fn suspend_all(&mut self) {
        self.stale.clear();
        self.stale.extend(self.voices.playing.keys().copied());
        for at in 0..self.stale.len() {
            let entity = self.stale[at];
            if let Some(playing) = self.voices.detach(entity) {
                self.voices.suspended.insert(
                    entity,
                    (playing.generation, playing.position.max(playing.start)),
                );
            }
        }
    }

    fn sync_mixer(&mut self) {
        let desired = (self.master, self.paused);
        if self.sent == Some(desired) {
            return;
        }
        let master = self.master;
        let paused = self.paused;
        if self.send_with(|| Command::master(master))
            && self.send_with(|| Command::Paused { paused })
        {
            self.sent = Some(desired);
        }
    }

    fn sync_buses(&mut self, world: &WorldView) {
        let generation = world.generation::<AudioBus>();
        let empty = world.count::<AudioBus>() == 0;
        let mut rebuilt = std::mem::take(&mut self.reopen);
        if empty {
            let synthetic = !self.described.synthetic();
            if synthetic {
                self.described = Arc::new(Layout::master());
                self.bus_entities.clear();
            }
            rebuilt |= synthetic;
        } else if self.described.synthetic() || generation != self.generation {
            let (layout, entities) = graph::compile(world);
            self.described = Arc::new(layout);
            self.bus_entities = entities;
            rebuilt = true;
        }
        self.generation = generation;
        graph::params(
            world,
            &self.described,
            &self.bus_entities,
            &mut self.scratch,
        );
        if rebuilt {
            self.pending = Pending::Layout;
        } else if self.pending != Pending::Layout && self.scratch != self.buses {
            self.pending = Pending::Params;
        }
        let accepted = match self.pending {
            Pending::Synced => return,
            Pending::Layout => {
                let layout = Arc::clone(&self.described);
                let params = Arc::new(self.scratch.clone());
                self.send_with(|| Command::Layout { layout, params })
            }
            Pending::Params => {
                let params = Arc::new(self.scratch.clone());
                self.send_with(|| Command::Params { params })
            }
        };
        if accepted {
            std::mem::swap(&mut self.scratch, &mut self.buses);
            if self.pending == Pending::Layout {
                self.layout = Arc::clone(&self.described);
            }
            self.pending = Pending::Synced;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn settled(&self) -> bool {
        self.pending != Pending::Layout
    }

    fn send_with(&self, build: impl FnOnce() -> Command) -> bool {
        match &self.deck {
            Some(deck) => deck.send_with(build),
            None => false,
        }
    }

    fn start(&mut self, entity: Entity, source: &AudioSource, params: Params, start: u64) -> bool {
        if self.deck.is_none() {
            if !source.looping() {
                self.voices.finished.push((entity, source.generation()));
            }
            return false;
        }
        assert!(
            !self.voices.playing.contains_key(&entity),
            "the audio source of entity {} starts a second voice",
            entity.index(),
        );
        if !source.bus().is_empty() && self.described.index(source.bus()).is_none() {
            panic!(
                "the audio source of entity {} plays through the bus {}, which the mixer does not hold",
                entity.index(),
                source.bus(),
            );
        }
        let Some(slot) = self.voices.reserve(&self.playback) else {
            self.preempt(source.priority(), params.gain);
            return false;
        };
        let gain = params.gain;
        let pan = params.pan;
        let cutoff = params.cutoff;
        let looping = source.looping();
        let pitch = source.pitch();
        let bus = source.bus();
        let deck = self.deck.as_ref();
        let voices = &mut self.voices;
        let mut handed = None;
        let accepted = deck.is_some_and(|deck| {
            deck.send_with(|| {
                let input = source
                    .source()
                    .open(looping, start)
                    .unwrap_or_else(|error| panic!("{error}"));
                let token = voices.token();
                let voice = Voice { slot, token };
                handed = Some(voice);
                Command::Play {
                    voice,
                    input,
                    bus: (!bus.is_empty()).then(|| String::from(bus)),
                    gain,
                    pan,
                    cutoff,
                    looping,
                    pitch,
                    start,
                }
            })
        });
        if !accepted {
            return false;
        }
        let voice = handed.expect("an accepted play hands out its voice");
        let sequence = self.voices.sequence();
        self.voices.attach(
            entity,
            Playing {
                voice,
                state: PlaybackState::Pending,
                fate: Fate::Natural,
                position: start,
                starved: 0,
                missing: 0,
                sequence,
                generation: source.generation(),
                last: params,
                bus: String::from(source.bus()),
                looping,
                start,
                priority: source.priority(),
                source_fingerprint: source.source().fingerprint(),
                pitch,
            },
        );
        self.voices.suspended.remove(&entity);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    fn preempt(&mut self, priority: u8, gain: f32) {
        let Some(victim) = self.voices.victim(priority, gain) else {
            return;
        };
        self.stop(victim, Fate::Preempted);
    }

    fn stop(&mut self, entity: Entity, fate: Fate) -> bool {
        self.voices.suspended.remove(&entity);
        let Some(held) = self.voices.playing.get(&entity) else {
            return true;
        };
        if held.state == PlaybackState::Fading {
            return true;
        }
        let voice = held.voice;
        if !self.send_with(|| Command::Stop { voice }) {
            return false;
        }
        if let Some(held) = self.voices.playing.get_mut(&entity) {
            held.state = PlaybackState::Fading;
            held.fate = fate;
            held.missing = 0;
        }
        true
    }

    fn finish(&mut self, entity: Entity, end: End) {
        let Some(held) = self.voices.detach(entity) else {
            return;
        };
        let resume = (held.generation, held.position.max(held.start));
        let voice = held.voice;
        if matches!(end, End::Lost) {
            self.send_with(|| Command::Stop { voice });
        }
        match (end, held.fate, held.looping) {
            (End::Played, Fate::Stopped, _) => {
                self.playback.release(voice.slot as usize, voice.token);
            }
            (End::Played, Fate::Natural, _) => {
                self.playback.release(voice.slot as usize, voice.token);
                self.voices.finished.push((entity, held.generation));
            }
            (End::Played, Fate::Preempted, false) => {
                self.playback.release(voice.slot as usize, voice.token);
                self.voices.finished.push((entity, held.generation));
            }
            (End::Played, Fate::Preempted, true) => {
                self.playback.release(voice.slot as usize, voice.token);
                self.voices.suspended.insert(entity, resume);
            }
            (End::Lost, _, true) => {
                self.voices.suspended.insert(entity, resume);
            }
            (End::Lost, _, false) => self.voices.finished.push((entity, held.generation)),
        }
        self.revision = self.revision.wrapping_add(1);
    }

    fn reconcile(&mut self) {
        let beat = self.playback.beat();
        if beat != self.beat {
            self.beat = beat;
            for playing in self.voices.playing.values_mut() {
                playing.missing = playing.missing.saturating_add(1);
            }
        }
        let mut ended = std::mem::take(&mut self.ended);
        ended.clear();
        let mut starved = 0u64;
        for slot in 0..self.playback.len() {
            let Some(report) = self.playback.report(slot) else {
                continue;
            };
            let Some(entity) = self.voices.owner(report.token) else {
                if report.state == PlaybackState::Finished {
                    self.playback.release(slot, report.token);
                }
                continue;
            };
            let Some(playing) = self.voices.playing.get_mut(&entity) else {
                continue;
            };
            if playing.voice.slot as usize != slot {
                continue;
            }
            if report.state == PlaybackState::Finished {
                ended.push((entity, End::Played));
                continue;
            }
            playing.missing = 0;
            if report.state != PlaybackState::Pending {
                playing.position = report.position;
            }
            playing.state = report.state;
            if report.starved > playing.starved {
                starved = starved.saturating_add(report.starved - playing.starved);
                playing.starved = report.starved;
            }
        }
        self.underruns = self.underruns.saturating_add(starved);
        let mut stale = std::mem::take(&mut self.stale);
        stale.clear();
        stale.extend(
            self.voices.playing.iter().filter_map(|(entity, playing)| {
                (playing.missing > MISSING_BEATS).then_some(*entity)
            }),
        );
        for entity in stale.iter().copied() {
            ended.push((entity, End::Lost));
        }
        self.stale = stale;
        for (entity, end) in ended.iter().copied() {
            self.finish(entity, end);
        }
        self.ended = ended;
    }

    fn take_finished(&mut self) -> Vec<(Entity, u64)> {
        std::mem::take(&mut self.voices.finished)
    }

    fn ensure(&mut self, entity: Entity, source: &AudioSource, params: Params) {
        let held = self.voices.playing.get(&entity).map(|playing| {
            (
                playing.voice,
                playing.state,
                playing.generation,
                playing.position,
                playing.rebinds(source),
            )
        });
        let Some((voice, state, generation, position, rebinds)) = held else {
            self.start(entity, source, params, 0);
            return;
        };
        if state == PlaybackState::Fading {
            return;
        }
        if generation != source.generation() {
            self.stop(entity, Fate::Stopped);
            return;
        }
        if let Some(playing) = self.voices.playing.get_mut(&entity) {
            playing.priority = source.priority();
        }
        if rebinds {
            self.exchange(entity, voice, position, source, params);
            return;
        }
        self.route(entity, voice, source);
        self.update(entity, voice, params, source.pitch());
    }

    fn exchange(
        &mut self,
        entity: Entity,
        voice: Voice,
        position: u64,
        source: &AudioSource,
        params: Params,
    ) {
        let same = self
            .voices
            .playing
            .get(&entity)
            .is_some_and(|playing| playing.source_fingerprint == source.source().fingerprint());
        let seek = if same {
            resume_at(position, source)
        } else {
            match source.source() {
                Source::Decoded(_) => 0,
                Source::Stream(_) => resume_at(position, source),
            }
        };
        let looping = source.looping();
        let deck = self.deck.as_ref();
        let accepted = deck.is_some_and(|deck| {
            deck.send_with(|| {
                let input = source
                    .source()
                    .open(looping, seek)
                    .unwrap_or_else(|error| panic!("{error}"));
                Command::Replace {
                    voice,
                    input,
                    seek,
                    looping,
                }
            })
        });
        if !accepted {
            return;
        }
        if let Some(playing) = self.voices.playing.get_mut(&entity) {
            playing.source_fingerprint = source.source().fingerprint();
            playing.position = seek;
            playing.looping = looping;
        }
        self.route(entity, voice, source);
        self.update(entity, voice, params, source.pitch());
    }

    fn route(&mut self, entity: Entity, voice: Voice, source: &AudioSource) {
        if !self.settled() {
            return;
        }
        if self
            .voices
            .playing
            .get(&entity)
            .is_none_or(|playing| playing.bus == source.bus())
        {
            return;
        }
        if !source.bus().is_empty() && self.described.index(source.bus()).is_none() {
            panic!(
                "the audio source of entity {} plays through the bus {}, which the mixer does not hold",
                entity.index(),
                source.bus(),
            );
        }
        let bus = source.bus();
        if self.send_with(|| Command::Route {
            voice,
            bus: (!bus.is_empty()).then(|| String::from(bus)),
        }) && let Some(playing) = self.voices.playing.get_mut(&entity)
        {
            playing.bus = String::from(source.bus());
        }
    }

    fn update(&mut self, entity: Entity, voice: Voice, params: Params, pitch: f32) {
        let held = self
            .voices
            .playing
            .get(&entity)
            .is_some_and(|playing| playing.last == params && playing.pitch == pitch);
        if held {
            return;
        }
        let gain = params.gain;
        let pan = params.pan;
        let cutoff = params.cutoff;
        let accepted = self.send_with(|| Command::Update {
            voice,
            gain,
            pan,
            cutoff,
            pitch,
        });
        if accepted && let Some(playing) = self.voices.playing.get_mut(&entity) {
            playing.last = params;
            playing.pitch = pitch;
        }
    }

    fn retain(&mut self, world: &WorldView) {
        self.stale.clear();
        self.stale.extend(
            self.voices
                .playing
                .keys()
                .copied()
                .filter(|entity| world.get::<AudioSource>(*entity).is_none()),
        );
        for at in 0..self.stale.len() {
            self.stop(self.stale[at], Fate::Stopped);
        }
        self.voices
            .suspended
            .retain(|entity, _| world.contains::<AudioSource>(*entity));
    }
}

pub fn access() -> Access {
    Access::new()
        .write_resource::<Audio>()
        .write_component::<AudioSource>()
        .read_component::<AudioListener>()
        .read_component::<AudioBus>()
        .read_component::<AudioFilter>()
        .read_component::<AudioCompressor>()
        .read_component::<AudioReverb>()
        .read_component::<EffectiveHidden>()
        .read_component::<WorldTransform>()
        .read_component::<PreviousTransform>()
}

pub fn sync(world: &mut World, phase: f32) {
    world.with_view(access(), |view| sync_view(view, phase));
}

pub fn sync_view(view: &mut WorldView, phase: f32) {
    if !view.contains_resource::<Audio>() {
        return;
    }
    let listener = listener(view, phase);
    view.with_resource_mut::<Audio, _>(|audio, view| {
        audio.supervise();
        audio.sync_buses(view);
        audio.sync_mixer();
        audio.reconcile();
        for (entity, generation) in audio.take_finished() {
            let ended = if let Some(mut source) = view.get_mut::<AudioSource>(entity) {
                source.finished(generation)
            } else {
                false
            };
            if ended {
                audio.ended_events.push(entity);
            }
        }
        audio.retain(view);
        let mut queue = std::mem::take(&mut audio.queue);
        queue.clear();
        queue.extend(
            view.iter::<AudioSource>()
                .map(|(entity, source)| (std::cmp::Reverse(source.priority()), entity)),
        );
        queue.sort_unstable();
        let routing = audio.settled();
        let hidden = view.column::<EffectiveHidden>();
        for (.., entity) in queue.drain(..) {
            let Some(source) = view.get::<AudioSource>(entity) else {
                continue;
            };
            if !source.is_playing() || hidden.is_some_and(|column| column.contains(entity)) {
                audio.stop(entity, Fate::Stopped);
                continue;
            }
            let position = source.spatial().then(|| {
                pose_view(view, entity, phase)
                    .map(|transform| transform.translation())
                    .unwrap_or_else(|| {
                        panic!(
                            "the spatial audio source of entity {} holds no transform",
                            entity.index(),
                        )
                    })
            });
            let (gain, pan, cutoff) = spatial::place(
                listener.as_ref(),
                position,
                source.gain(),
                source.min_distance(),
                source.max_distance(),
                source.spatial(),
            );
            let params = Params { gain, pan, cutoff };
            if !routing {
                break;
            }
            let held = audio
                .voices
                .suspended
                .get(&entity)
                .copied()
                .filter(|(generation, _)| *generation == source.generation());
            if let Some((_, start)) = held {
                audio.start(entity, source, params, resume_at(start, source));
                continue;
            }
            if audio.voices.suspended.remove(&entity).is_some() {
                audio.start(entity, source, params, 0);
                continue;
            }
            audio.ensure(entity, source, params);
        }
        audio.queue = queue;
    });
}

fn pose_view(view: &WorldView, entity: Entity, phase: f32) -> Option<Mat4> {
    assert!(
        phase.is_finite() && (0.0..=1.0).contains(&phase),
        "an entity poses at {phase} outside the span of its fixed step",
    );
    let current = view.get::<WorldTransform>(entity)?.0;
    if phase >= 1.0 {
        return Some(current);
    }
    Some(match view.get::<PreviousTransform>(entity) {
        Some(previous) => Mat4::interpolate(previous.0, current, phase),
        None => current,
    })
}

fn resume_at(position: u64, source: &AudioSource) -> u64 {
    position.min(source.source().frame_count())
}

fn listener(world: &WorldView, phase: f32) -> Option<Listener> {
    let hidden = world.column::<EffectiveHidden>();
    let entity = world
        .iter::<AudioListener>()
        .filter(|(entity, _)| !hidden.is_some_and(|column| column.contains(*entity)))
        .map(|(entity, _)| entity)
        .min()?;
    let transform = pose_view(world, entity, phase).unwrap_or_else(|| {
        panic!(
            "the audio listener of entity {} holds no transform",
            entity.index()
        )
    });
    Some(Listener::of(&transform))
}

impl Audio {
    fn feed_deterministic(&self, state: &mut dome_ecs::StateHasher) {
        self.voices.feed_state(state);
        state.feed_u64(self.beat);
        state.feed_u64(self.underruns);
        state.feed_f32(self.master);
        state.feed_bool(self.paused);
        self.sent.feed_state(state);
        self.layout.feed_state(state);
        self.described.feed_state(state);
        self.bus_entities.feed_state(state);
        self.buses.feed_state(state);
        self.scratch.feed_state(state);
        state.feed_u64(self.queue.len() as u64);
        for (priority, entity) in &self.queue {
            state.feed_u32(u32::from(priority.0));
            state.feed_entity(*entity);
        }
        self.stale.feed_state(state);
        state.feed_u64(self.ended.len() as u64);
        for (entity, end) in &self.ended {
            state.feed_entity(*entity);
            end.feed_state(state);
        }
        state.feed_u64(self.generation);
        state.feed_u32(match self.pending {
            Pending::Synced => 0,
            Pending::Layout => 1,
            Pending::Params => 2,
        });
        state.feed_u64(self.revision);
        state.feed_bool(self.reopen);
    }
}

impl dome_ecs::State for Audio {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        self.feed_deterministic(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_ecs::{Hidden, LocalTransform, propagate, set_parent};
    use dome_math::{Transform, Vec3};

    fn placed(world: &mut World, x: f32) -> Entity {
        let entity = world.spawn();
        world.insert(
            entity,
            LocalTransform(Transform::from_translation(Vec3::new(x, 0.0, 0.0))),
        );
        entity
    }

    fn digest(audio: &Audio) -> u64 {
        let mut state = dome_ecs::StateHasher::new();
        dome_ecs::State::feed_state(audio, &mut state);
        state.finish()
    }

    fn entity() -> Entity {
        World::new().spawn()
    }

    fn silent() -> Audio {
        Audio {
            deck: None,
            failure: None,
            stream_failure: None,
            retry: Instant::now(),
            playback: Playback::new(MAX_VOICES),
            voices: Voices::new(MAX_VOICES),
            beat: 0,
            underruns: 0,
            master: 1.0,
            paused: false,
            sent: None,
            layout: Arc::new(Layout::master()),
            described: Arc::new(Layout::master()),
            bus_entities: Vec::new(),
            buses: vec![BusParams::default()],
            scratch: vec![BusParams::default()],
            queue: Vec::new(),
            stale: Vec::new(),
            ended: Vec::new(),
            generation: 0,
            pending: Pending::Synced,
            revision: 0,
            reopen: true,
            ended_events: Vec::new(),
        }
    }

    fn assert_effect(name: &str, mutate: impl FnOnce(&mut Audio)) {
        let base = silent();
        let before = digest(&base);
        let mut held = silent();
        mutate(&mut held);
        assert_ne!(before, digest(&held), "{name}");
    }

    #[test]
    fn every_audio_deterministic_field_reaches_the_digest() {
        assert_effect("voices", |audio| {
            audio.voices.tokens = audio.voices.tokens.wrapping_add(1);
        });
        assert_effect("beat", |audio| audio.beat = 1);
        assert_effect("underruns", |audio| audio.underruns = 1);
        assert_effect("master", |audio| audio.master = 0.5);
        assert_effect("paused", |audio| audio.paused = true);
        assert_effect("sent", |audio| audio.sent = Some((0.5, true)));
        assert_effect("layout", |audio| {
            audio.layout = Arc::new(crate::graph::state_tests::sample_layout());
        });
        assert_effect("described", |audio| {
            audio.described = Arc::new(crate::graph::state_tests::sample_layout());
        });
        assert_effect("bus_entities", |audio| {
            audio.bus_entities.push(entity());
        });
        assert_effect("buses", |audio| {
            audio.buses.push(BusParams::default());
        });
        assert_effect("scratch", |audio| {
            audio.scratch.push(BusParams::default());
        });
        assert_effect("queue", |audio| {
            audio.queue.push((std::cmp::Reverse(1), entity()));
        });
        assert_effect("stale", |audio| {
            audio.stale.push(entity());
        });
        assert_effect("ended", |audio| {
            audio.ended.push((entity(), End::Played));
        });
        assert_effect("generation", |audio| audio.generation = 1);
        assert_effect("pending", |audio| audio.pending = Pending::Layout);
        assert_effect("revision", |audio| audio.revision = 1);
        assert_effect("reopen", |audio| audio.reopen = false);
    }

    #[test]
    fn audio_device_and_clock_state_is_excluded_from_the_digest() {
        let base = silent();
        let before = digest(&base);
        let mut held = silent();
        held.failure = Some(AudioUnavailable::new("no output device"));
        assert_eq!(before, digest(&held));
        let mut held = silent();
        held.stream_failure = Some(String::from("broken stream"));
        assert_eq!(before, digest(&held));
        let mut held = silent();
        held.retry += RETRY;
        assert_eq!(before, digest(&held));
        let held = silent();
        held.playback.tick();
        assert_eq!(before, digest(&held));
    }

    #[test]
    fn listener_selection_skips_hidden_subtrees() {
        let mut world = World::new();
        let root = placed(&mut world, 0.0);
        let hidden_listener = placed(&mut world, 1.0);
        set_parent(&mut world, hidden_listener, root);
        world.insert(hidden_listener, AudioListener);
        let visible_listener = placed(&mut world, 5.0);
        world.insert(visible_listener, AudioListener);
        world.insert(root, Hidden);
        propagate(&mut world);
        let selected = world
            .with_view(access(), |view| listener(view, 1.0))
            .expect("a visible listener remains");
        let (gain, _, _) = crate::spatial::place(
            Some(&selected),
            Some(Vec3::new(5.0, 0.0, 0.0)),
            2.0,
            0.0,
            0.0,
            true,
        );
        assert_eq!(gain, 2.0);
    }

    #[test]
    fn audio_sync_runs_as_a_declared_shared_system() {
        let mut world = World::new();
        let entity = placed(&mut world, 0.0);
        let sound = Arc::new(crate::sound::Sound::new(
            48_000,
            crate::sound::Channels::Mono,
            vec![0.0; 16],
        ));
        let mut source = AudioSource::new("beep", Source::decoded(sound));
        source.set_spatial(false);
        world.insert(entity, source);
        world.insert_resource(silent());
        let mut schedule = dome_ecs::Schedule::new();
        schedule.add_parallel(access(), |view| sync_view(view, 1.0));
        schedule.run(&mut world);
        assert!(world.contains_resource::<Audio>());
        assert!(world.contains::<AudioSource>(entity));
    }
}

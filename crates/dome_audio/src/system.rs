use crate::bus::{AudioBus, BusState};
use crate::command::{Command, Voice};
use crate::component::{AudioListener, AudioSource};
use crate::deck::Deck;
use crate::device::Hangup;
use crate::graph::{self, BusParams, Layout};
use crate::mixer::MAX_VOICES;
use crate::playback::{Playback, State};
use crate::playing::{End, MISSING_BEATS, Params, Playing, Seized, Stopping, Voices};
use crate::source::Source;
use crate::spatial::{self, Listener};
use dome_ecs::{Entity, World};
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
    generation: u64,
    pending: Pending,
    revision: u64,
    reopen: bool,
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
            generation: 0,
            pending: Pending::Synced,
            revision: 0,
            reopen: true,
        };
        audio.acquire();
        audio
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
        let entities = self.voices.playing.keys().copied().collect::<Vec<_>>();
        for entity in entities {
            if let Some(playing) = self.release(entity) {
                self.voices.suspended.insert(
                    entity,
                    (playing.generation, playing.position.max(playing.start)),
                );
            }
        }
        for stopping in self.voices.stopping.drain(..) {
            self.voices.free.push(stopping.voice.slot);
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

    fn sync_buses(&mut self, world: &World) {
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
        let Some(seized) = self.voices.reserve(source.priority(), params.gain) else {
            if !source.looping() {
                self.voices.finished.push((entity, source.generation()));
            }
            return false;
        };
        let slot = seized.slot();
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
            self.voices.unreserve(seized);
            return false;
        }
        let voice = handed.expect("an accepted play hands out its voice");
        if let Seized::Victim(_, stolen) = seized
            && let Some(playing) = self.voices.seize(stolen)
        {
            if playing.looping {
                self.voices.suspended.insert(
                    stolen,
                    (playing.generation, playing.position.max(playing.start)),
                );
            } else {
                self.voices.finished.push((stolen, playing.generation));
            }
        }
        let sequence = self.voices.sequence();
        self.voices.playing.insert(
            entity,
            Playing {
                voice,
                state: State::Pending,
                position: start,
                starved: 0,
                missing: 0,
                sequence,
                generation: source.generation(),
                last: params,
                bus: String::from(source.bus()),
                looping: source.looping(),
                start,
                priority: source.priority(),
                source: source.source().identity(),
                pitch: source.pitch(),
            },
        );
        self.voices.owners.insert(voice.token, entity);
        self.voices.suspended.remove(&entity);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    fn detach(&mut self, entity: Entity) -> Option<Playing> {
        let playing = self.voices.playing.remove(&entity)?;
        self.voices.owners.remove(&playing.voice.token);
        self.revision = self.revision.wrapping_add(1);
        Some(playing)
    }

    fn release(&mut self, entity: Entity) -> Option<Playing> {
        let playing = self.detach(entity)?;
        self.playback
            .release(playing.voice.slot as usize, playing.voice.token);
        self.voices.free.push(playing.voice.slot);
        Some(playing)
    }

    fn stop(&mut self, entity: Entity) -> bool {
        self.voices.suspended.remove(&entity);
        let Some(playing) = self.voices.playing.get(&entity) else {
            return true;
        };
        let voice = playing.voice;
        if !self.send_with(|| Command::Stop { voice }) {
            return false;
        }
        let Some(playing) = self.detach(entity) else {
            return true;
        };
        self.voices.stopping.push(Stopping {
            voice: playing.voice,
            missing: 0,
        });
        true
    }

    fn reconcile(&mut self) {
        let beat = self.playback.beat();
        if beat != self.beat {
            self.beat = beat;
            for playing in self.voices.playing.values_mut() {
                playing.missing = playing.missing.saturating_add(1);
            }
            for stopping in &mut self.voices.stopping {
                stopping.missing = stopping.missing.saturating_add(1);
            }
        }
        let mut confirmed = vec![false; self.voices.stopping.len()];
        let mut starved = 0u64;
        for slot in 0..self.playback.len() {
            let Some(report) = self.playback.report(slot) else {
                continue;
            };
            if let Some(at) = self
                .voices
                .stopping
                .iter()
                .position(|stopping| stopping.voice.token == report.token)
            {
                match report.state {
                    State::Finished => confirmed[at] = true,
                    State::Fading => self.voices.stopping[at].missing = 0,
                    _ => {}
                }
                continue;
            }
            let Some(entity) = self.voices.owners.get(&report.token).copied() else {
                continue;
            };
            let Some(playing) = self.voices.playing.get_mut(&entity) else {
                continue;
            };
            if playing.voice.slot as usize != slot {
                continue;
            }
            playing.missing = 0;
            if report.state != State::Pending {
                playing.position = report.position;
            }
            playing.state = report.state;
            if report.starved > playing.starved {
                starved = starved.saturating_add(report.starved - playing.starved);
                playing.starved = report.starved;
            }
        }
        self.underruns = self.underruns.saturating_add(starved);
        let mut at = self.voices.stopping.len();
        while at > 0 {
            at -= 1;
            let done = confirmed[at] || self.voices.stopping[at].missing > MISSING_BEATS;
            if done {
                let stopping = self.voices.stopping.swap_remove(at);
                self.playback
                    .release(stopping.voice.slot as usize, stopping.voice.token);
                self.voices.free.push(stopping.voice.slot);
            }
        }
        let ended = self
            .voices
            .playing
            .iter()
            .filter_map(|(entity, playing)| match playing.state {
                State::Finished => Some((*entity, End::Played)),
                State::Pending => None,
                _ if playing.missing > MISSING_BEATS => Some((*entity, End::Lost)),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (entity, end) in ended {
            let Some(playing) = self.release(entity) else {
                continue;
            };
            match end {
                End::Played => self.voices.finished.push((entity, playing.generation)),
                End::Lost if playing.looping => {
                    self.voices.suspended.insert(
                        entity,
                        (playing.generation, playing.position.max(playing.start)),
                    );
                }
                End::Lost => self.voices.finished.push((entity, playing.generation)),
            }
        }
    }

    fn take_finished(&mut self) -> Vec<(Entity, u64)> {
        std::mem::take(&mut self.voices.finished)
    }

    fn ensure(&mut self, entity: Entity, source: &AudioSource, params: Params) {
        let held = self.voices.playing.get(&entity).map(|playing| {
            (
                playing.voice,
                playing.generation,
                playing.position,
                playing.rebinds(source),
            )
        });
        let Some((voice, generation, position, rebinds)) = held else {
            self.start(entity, source, params, 0);
            return;
        };
        if generation != source.generation() {
            if self.stop(entity) {
                self.start(entity, source, params, 0);
            }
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
            .is_some_and(|playing| playing.source == source.source().identity());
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
            playing.source = source.source().identity();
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

    fn retain(&mut self, world: &World) {
        self.stale.clear();
        self.stale.extend(
            self.voices
                .playing
                .keys()
                .copied()
                .filter(|entity| world.get::<AudioSource>(*entity).is_none()),
        );
        for at in 0..self.stale.len() {
            self.stop(self.stale[at]);
        }
        self.voices
            .suspended
            .retain(|entity, _| world.contains::<AudioSource>(*entity));
    }
}

pub fn sync(world: &mut World, phase: f32) {
    if !world.contains_resource::<Audio>() {
        return;
    }
    let listener = listener(world, phase);
    let Some(mut audio) = world.remove_resource::<Audio>() else {
        return;
    };
    audio.supervise();
    audio.sync_buses(world);
    audio.sync_mixer();
    audio.reconcile();
    for (entity, generation) in audio.take_finished() {
        if let Some(mut source) = world.get_mut::<AudioSource>(entity) {
            source.finished(generation);
        }
    }
    audio.retain(world);
    let mut queue = std::mem::take(&mut audio.queue);
    queue.clear();
    queue.extend(
        world
            .iter::<AudioSource>()
            .map(|(entity, source)| (std::cmp::Reverse(source.priority()), entity)),
    );
    queue.sort_unstable();
    let routing = audio.settled();
    for (.., entity) in queue.drain(..) {
        let Some(source) = world.get::<AudioSource>(entity) else {
            continue;
        };
        if !source.is_playing() {
            audio.stop(entity);
            continue;
        }
        let position = source.spatial().then(|| {
            dome_ecs::pose(world, entity, phase)
                .map(|transform| transform.translation)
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
    world.insert_resource(audio);
}

fn resume_at(position: u64, source: &AudioSource) -> u64 {
    position.min(source.source().frame_count())
}

fn listener(world: &World, phase: f32) -> Option<Listener> {
    let entity = world
        .iter::<AudioListener>()
        .map(|(entity, _)| entity)
        .min()?;
    let transform = dome_ecs::pose(world, entity, phase).unwrap_or_else(|| {
        panic!(
            "the audio listener of entity {} holds no transform",
            entity.index()
        )
    });
    Some(Listener::of(&transform))
}

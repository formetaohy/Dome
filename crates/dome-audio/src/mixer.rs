use crate::bus::decibels;
use crate::command::{Command, Voice};
use crate::effect::{Compressor, Filter, Reverb};
use crate::garbage::{self, Garbage};
use crate::graph::{BLOCK_FRAMES, BusParams, Layout, MAX_BUSES};
use crate::limiter::Limiter;
use crate::playback::{Playback, State};
use crate::ring::Consumer;
use crate::slew::{GAIN_RAMP_FRAMES, Slew};
use crate::voice::{Settings, Voice as Playing};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

pub(crate) const MAX_VOICES: usize = 256;
const COMMAND_BUDGET: usize = 512;

struct Bus {
    id: Arc<str>,
    buffer: Vec<f32>,
    gain: Slew,
    send: Slew,
    params: BusParams,
    filter: Filter,
    compressor: Compressor,
    reverb: Reverb,
}

impl Bus {
    fn new(rate: u32, id: Arc<str>) -> Self {
        let params = BusParams::default();
        Self {
            id,
            buffer: vec![0.0; BLOCK_FRAMES * 2],
            gain: Slew::new(1.0, GAIN_RAMP_FRAMES),
            send: Slew::new(1.0, GAIN_RAMP_FRAMES),
            filter: Filter::new(&params.filter, rate),
            compressor: Compressor::new(&params.compressor, rate),
            reverb: Reverb::new(&params.reverb, rate),
            params,
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.gain.snap(1.0);
        self.send.snap(1.0);
        self.params = BusParams::default();
        self.filter.reset();
        self.compressor.reset();
        self.reverb.reset();
    }

    fn follow(&mut self, params: BusParams) {
        self.params = params;
        let (gain, send) = if params.mute {
            (0.0, 0.0)
        } else {
            (decibels(params.gain_db), decibels(params.send_db))
        };
        self.gain.set(gain);
        self.send.set(send);
        self.filter.follow(&params.filter);
        self.compressor.follow(&params.compressor);
        self.reverb.follow(&params.reverb);
    }

    fn snap(&mut self, params: BusParams) {
        self.follow(params);
        self.gain.settle();
        self.send.settle();
        self.filter.settle(&params.filter);
        self.compressor.settle(&params.compressor);
        self.reverb.settle(&params.reverb);
    }

    fn flush(&mut self) {
        self.filter.flush();
        self.compressor.flush();
        self.reverb.flush();
    }
}

struct Assigned {
    voice: Voice,
    playing: Playing,
    bus: Option<String>,
    index: usize,
}

impl Assigned {
    fn discard(self) -> Garbage {
        Garbage::Voice {
            input: self.playing.release(),
            bus: self.bus,
        }
    }

    fn holds(&self, voice: Voice) -> bool {
        self.voice.token == voice.token
    }
}

enum Slot {
    Idle,
    Sounding(Assigned),
    Ending(Assigned),
}

impl Slot {
    fn idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    fn sounding(&mut self, voice: Voice) -> Option<&mut Assigned> {
        match self {
            Self::Sounding(held) if held.holds(voice) => Some(held),
            _ => None,
        }
    }
}

struct Master {
    gain: Slew,
    pause: Slew,
    limiter: Limiter,
}

impl Master {
    fn new(rate: u32, reduction: Arc<AtomicU64>) -> Self {
        Self {
            gain: Slew::new(1.0, GAIN_RAMP_FRAMES),
            pause: Slew::new(1.0, GAIN_RAMP_FRAMES),
            limiter: Limiter::new(rate, reduction),
        }
    }

    fn set(&mut self, gain: f32) {
        self.gain.set(gain);
    }

    fn set_paused(&mut self, paused: bool) {
        self.pause.set(if paused { 0.0 } else { 1.0 });
    }

    fn silent(&self) -> bool {
        self.pause.value() <= 0.0
    }

    fn flush(&mut self) {
        self.limiter.flush();
    }

    fn process(&mut self, frames: &mut [f32]) {
        for [left, right] in frames.as_chunks_mut::<2>().0 {
            let gain = self.gain.advance().clamp(0.0, 1.0) * self.pause.advance().clamp(0.0, 1.0);
            *left *= gain;
            *right *= gain;
        }
        self.limiter.process(frames);
    }
}

pub(crate) struct Mixer {
    rate: u32,
    commands: Consumer<Command>,
    pending: Option<Command>,
    garbage: garbage::Queue,
    playback: Arc<Playback>,
    slots: Box<[Slot; MAX_VOICES]>,
    buses: Vec<Bus>,
    spares: Vec<Bus>,
    pool: Vec<Option<Bus>>,
    matched: Vec<Option<usize>>,
    layout: Arc<Layout>,
    active: Arc<AtomicUsize>,
    master: Master,
    paused: bool,
}

impl Mixer {
    pub(crate) fn new(
        rate: u32,
        commands: Consumer<Command>,
        garbage: garbage::Queue,
        playback: Arc<Playback>,
        active: Arc<AtomicUsize>,
        reduction: Arc<AtomicU64>,
    ) -> Self {
        let layout = Arc::new(Layout::master());
        let vacant = || Arc::from("");
        let mut buses = Vec::with_capacity(MAX_BUSES);
        buses.push(Bus::new(
            rate,
            Arc::clone(&layout.buses()[layout.root()].id),
        ));
        let mut spares = Vec::with_capacity(MAX_BUSES);
        spares.extend((1..MAX_BUSES).map(|_| Bus::new(rate, vacant())));
        assert_eq!(
            playback.len(),
            MAX_VOICES,
            "the mixer addresses {} voices where its playback table holds {}",
            MAX_VOICES,
            playback.len(),
        );
        Self {
            rate,
            commands,
            pending: None,
            garbage,
            playback,
            slots: Box::new(std::array::from_fn(|_| Slot::Idle)),
            buses,
            spares,
            pool: Vec::with_capacity(MAX_BUSES),
            matched: Vec::with_capacity(MAX_BUSES),
            layout,
            active,
            master: Master::new(rate, reduction),
            paused: false,
        }
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) {
        self.playback.tick();
        self.drain_commands();
        out.fill(0.0);
        let frames = out.len() / 2;
        let silent = self.paused && self.master.silent();
        if silent {
            self.retire_ended();
            self.release_ended();
        }
        if silent || frames == 0 {
            self.master.process(&mut out[..frames * 2]);
            self.republish();
            self.active.store(self.count(), Ordering::Relaxed);
            return;
        }
        let layout = Arc::clone(&self.layout);
        for chunk in out.chunks_mut(BLOCK_FRAMES * 2) {
            self.render_block(chunk, &layout);
        }
        self.master.process(&mut out[..frames * 2]);
        self.flush_denormals();
        self.active.store(self.count(), Ordering::Relaxed);
    }

    fn flush_denormals(&mut self) {
        self.master.flush();
        for bus in &mut self.buses {
            bus.flush();
        }
        for slot in self.slots.iter_mut() {
            match slot {
                Slot::Idle => {}
                Slot::Sounding(assigned) | Slot::Ending(assigned) => assigned.playing.flush(),
            }
        }
    }

    fn drain_commands(&mut self) {
        let mut budget = COMMAND_BUDGET;
        while budget > 0 {
            let command = match self.pending.take() {
                Some(held) => held,
                None => match self.commands.take() {
                    Some(held) => held,
                    None => return,
                },
            };
            if !self
                .garbage
                .spare(command.releases() + self.awaiting_release())
            {
                self.pending = Some(command);
                return;
            }
            self.apply(command);
            budget -= 1;
        }
    }

    fn count(&self) -> usize {
        self.slots.iter().filter(|slot| !slot.idle()).count()
    }

    fn awaiting_release(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| matches!(slot, Slot::Ending(_)))
            .count()
    }

    fn retire_ended(&mut self) {
        for slot in self.slots.iter_mut() {
            let ended = match slot {
                Slot::Sounding(assigned) => assigned.playing.reported() == State::Finished,
                _ => false,
            };
            if ended {
                let Slot::Sounding(assigned) = std::mem::replace(slot, Slot::Idle) else {
                    continue;
                };
                *slot = Slot::Ending(assigned);
            }
        }
    }

    fn release_ended(&mut self) {
        for at in 0..self.slots.len() {
            if !matches!(self.slots[at], Slot::Ending(_)) {
                continue;
            }
            if !self.garbage.spare(1) {
                return;
            }
            let Slot::Ending(assigned) = std::mem::replace(&mut self.slots[at], Slot::Idle) else {
                continue;
            };
            let voice = assigned.voice;
            let position = assigned.playing.position();
            self.playback
                .publish(voice.slot as usize, voice.token, State::Finished, position);
            self.garbage.discard(assigned.discard());
        }
    }

    fn republish(&mut self) {
        for (at, slot) in self.slots.iter().enumerate() {
            let Slot::Sounding(assigned) = slot else {
                continue;
            };
            let voice = assigned.voice;
            self.playback.publish(
                at,
                voice.token,
                assigned.playing.reported(),
                assigned.playing.position(),
            );
            self.playback
                .starve(at, voice.token, assigned.playing.starved());
        }
    }

    fn render_block(&mut self, out: &mut [f32], layout: &Layout) {
        let frames = out.len() / 2;
        let samples = frames * 2;
        {
            let Self {
                slots,
                buses,
                playback,
                ..
            } = self;
            for bus in buses.iter_mut() {
                bus.buffer[..samples].fill(0.0);
            }
            for (at, slot) in slots.iter_mut().enumerate() {
                let Slot::Sounding(assigned) = slot else {
                    continue;
                };
                let index = assigned.index;
                let stage = assigned
                    .playing
                    .advance(&mut buses[index].buffer[..samples]);
                let voice = assigned.voice;
                let position = assigned.playing.position();
                if !stage.ended() {
                    playback.publish(at, voice.token, stage.reported(), position);
                }
                playback.starve(at, voice.token, assigned.playing.starved());
                if stage.ended() {
                    let Slot::Sounding(assigned) = std::mem::replace(slot, Slot::Idle) else {
                        continue;
                    };
                    *slot = Slot::Ending(assigned);
                }
            }
            for &index in layout.order() {
                let mut buffer = std::mem::take(&mut buses[index].buffer);
                {
                    let bus = &mut buses[index];
                    for frame in 0..frames {
                        let gain = bus.gain.advance().clamp(0.0, 8.0);
                        buffer[frame * 2] *= gain;
                        buffer[frame * 2 + 1] *= gain;
                    }
                    bus.filter
                        .process(&bus.params.filter, &mut buffer[..samples]);
                    bus.compressor
                        .process(&bus.params.compressor, &mut buffer[..samples]);
                    bus.reverb
                        .process(&bus.params.reverb, &mut buffer[..samples]);
                }
                if layout.root() == index {
                    for (output, sample) in out.iter_mut().zip(&buffer[..samples]) {
                        *output += *sample;
                    }
                }
                if let Some(parent) = layout.buses()[index].parent() {
                    mix_into(&mut buses[parent].buffer[..samples], &buffer[..samples]);
                }
                if let Some(send) = layout.buses()[index].send() {
                    let mut slew = buses[index].send;
                    let held = &mut buses[send].buffer[..samples];
                    for frame in 0..frames {
                        let gain = slew.advance().clamp(0.0, 8.0);
                        held[frame * 2] += buffer[frame * 2] * gain;
                        held[frame * 2 + 1] += buffer[frame * 2 + 1] * gain;
                    }
                    buses[index].send = slew;
                }
                buses[index].buffer = buffer;
            }
        }
        self.release_ended();
    }

    fn adopt(&mut self, layout: &Arc<Layout>, params: &[BusParams]) {
        let used = layout.len();
        assert_eq!(
            params.len(),
            used,
            "an audio layout of {used} buses carries {} parameter sets",
            params.len(),
        );
        assert!(
            used <= MAX_BUSES,
            "an audio layout of {used} buses outruns the {MAX_BUSES} the mixer holds",
        );
        let mut pool = std::mem::take(&mut self.pool);
        pool.clear();
        let mut buses = std::mem::take(&mut self.buses);
        pool.extend(buses.drain(..).map(Some));
        let mut matched = std::mem::take(&mut self.matched);
        matched.clear();
        matched.resize(used, None);
        for at in 0..used {
            let id = &layout.buses()[at].id;
            matched[at] = pool.iter().enumerate().position(|(index, held)| {
                matched.iter().flatten().all(|taken| *taken != index)
                    && held.as_ref().is_some_and(|bus| bus.id == *id)
            });
        }
        for (index, held) in pool.iter_mut().enumerate() {
            if !matched.contains(&Some(index))
                && let Some(bus) = held.take()
            {
                self.spares.push(bus);
            }
        }
        for at in 0..used {
            let node = &layout.buses()[at];
            let mut bus = match matched[at] {
                Some(index) => pool[index]
                    .take()
                    .expect("a bus migrates to the layout entry that names it"),
                None => {
                    let mut spare = self
                        .spares
                        .pop()
                        .expect("a layout of at most every bus leaves one vacant");
                    spare.reset();
                    spare
                }
            };
            bus.id = Arc::clone(&node.id);
            if matched[at].is_some() {
                bus.follow(params[at]);
            } else {
                bus.snap(params[at]);
            }
            buses.push(bus);
        }
        self.buses = buses;
        self.pool = pool;
        self.matched = matched;
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::Play {
                voice,
                input,
                bus,
                gain,
                pan,
                cutoff,
                looping,
                pitch,
                start,
            } => {
                let Some(slot) = slot_of(voice) else {
                    self.garbage.discard(Garbage::Voice { input, bus });
                    return;
                };
                assert!(
                    self.slots[slot].idle(),
                    "the mixer starts the voice of slot {slot} where it still sounds one",
                );
                let settings = Settings {
                    gain,
                    pan,
                    cutoff,
                    looping,
                    pitch,
                    start,
                };
                let index = bus_index(bus.as_deref(), &self.layout);
                let playing = Playing::new(input, settings, self.rate);
                self.playback
                    .begin(slot, voice.token, playing.reported(), start);
                self.slots[slot] = Slot::Sounding(Assigned {
                    voice,
                    playing,
                    bus,
                    index,
                });
            }
            Command::Update {
                voice,
                gain,
                pan,
                cutoff,
                pitch,
            } => {
                if let Some(held) = self.sounding(voice) {
                    held.playing.update(gain, pan, cutoff, pitch);
                }
            }
            Command::Route { voice, bus } => {
                let index = bus_index(bus.as_deref(), &self.layout);
                let replaced = match self.sounding(voice) {
                    Some(held) => {
                        held.index = index;
                        std::mem::replace(&mut held.bus, bus)
                    }
                    None => bus,
                };
                self.garbage.discard(Garbage::Bus(replaced));
            }
            Command::Replace {
                voice,
                input,
                seek,
                looping,
            } => {
                let playback = Arc::clone(&self.playback);
                let Some(held) = self.sounding(voice) else {
                    self.garbage.discard(Garbage::Voice { input, bus: None });
                    return;
                };
                let replaced = held.playing.replace(input, seek, looping);
                playback.publish(
                    voice.slot as usize,
                    held.voice.token,
                    held.playing.reported(),
                    held.playing.position(),
                );
                self.garbage.discard(Garbage::Voice {
                    input: replaced,
                    bus: None,
                });
            }
            Command::Stop { voice } => {
                let Some(slot) = slot_of(voice) else {
                    return;
                };
                let Slot::Sounding(held) = &mut self.slots[slot] else {
                    return;
                };
                if !held.holds(voice) {
                    return;
                }
                held.playing.stop();
                let position = held.playing.position();
                self.playback
                    .publish(voice.slot as usize, voice.token, State::Fading, position);
            }
            Command::Layout { layout, params } => {
                self.adopt(&layout, &params);
                for slot in self.slots.iter_mut() {
                    match slot {
                        Slot::Idle => {}
                        Slot::Sounding(assigned) | Slot::Ending(assigned) => {
                            assigned.index = bus_index(assigned.bus.as_deref(), &layout);
                        }
                    }
                }
                let replaced = std::mem::replace(&mut self.layout, layout);
                self.garbage.discard(Garbage::Layout(replaced));
                self.garbage.discard(Garbage::Params(params));
            }
            Command::Params { params } => {
                assert_eq!(
                    params.len(),
                    self.buses.len(),
                    "a mixer of {} buses follows {} parameter sets",
                    self.buses.len(),
                    params.len(),
                );
                for (bus, held) in self.buses.iter_mut().zip(params.iter()) {
                    bus.follow(*held);
                }
                self.garbage.discard(Garbage::Params(params));
            }
            Command::Master { gain } => self.master.set(gain),
            Command::Paused { paused } => {
                self.paused = paused;
                self.master.set_paused(paused);
            }
        }
    }

    fn sounding(&mut self, voice: Voice) -> Option<&mut Assigned> {
        self.slots[slot_of(voice)?].sounding(voice)
    }
}

fn slot_of(voice: Voice) -> Option<usize> {
    let slot = voice.slot as usize;
    (slot < MAX_VOICES).then_some(slot)
}

fn bus_index(bus: Option<&str>, layout: &Layout) -> usize {
    bus.and_then(|id| layout.index(id))
        .unwrap_or_else(|| layout.root())
}

fn mix_into(target: &mut [f32], source: &[f32]) {
    for (target, source) in target.iter_mut().zip(source) {
        *target += *source;
    }
}

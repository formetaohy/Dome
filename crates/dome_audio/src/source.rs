use crate::seam::Seam;
use crate::sound::{Channels, Sound};
use crate::stream::{Halt, Stream, Track, TrackState};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

const LOOKAHEAD: usize = 4;

#[derive(Clone)]
pub enum Source {
    Decoded(Arc<Sound>),
    Stream(Arc<Stream>),
}

pub(crate) enum Input {
    Decoded(Arc<Sound>),
    Stream(Streamed),
}

impl std::fmt::Debug for Source {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decoded(sound) => formatter.debug_tuple("Decoded").field(sound).finish(),
            Self::Stream(stream) => formatter.debug_tuple("Stream").field(stream).finish(),
        }
    }
}

impl std::fmt::Debug for Input {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decoded(sound) => formatter.debug_tuple("Decoded").field(sound).finish(),
            Self::Stream(stream) => formatter.debug_tuple("Stream").field(stream).finish(),
        }
    }
}

impl std::fmt::Debug for Streamed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Streamed")
            .field("track", &self.track)
            .field("base", &self.base)
            .finish()
    }
}

pub(crate) struct Streamed {
    track: Track,
    window: VecDeque<[f32; 2]>,
    base: u64,
}

impl Source {
    pub fn decoded(sound: Arc<Sound>) -> Self {
        Self::Decoded(sound)
    }

    pub fn stream(path: impl Into<PathBuf>) -> Result<Self, String> {
        Ok(Self::Stream(Arc::new(Stream::open(path)?)))
    }

    pub fn identity(&self) -> u64 {
        match self {
            Self::Decoded(sound) => sound.identity(),
            Self::Stream(stream) => stream.identity(),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        match self {
            Self::Decoded(sound) => sound.sample_rate(),
            Self::Stream(stream) => stream.sample_rate(),
        }
    }

    pub fn channels(&self) -> Channels {
        match self {
            Self::Decoded(sound) => sound.channels(),
            Self::Stream(stream) => stream.channels(),
        }
    }

    pub fn frame_count(&self) -> u64 {
        match self {
            Self::Decoded(sound) => sound.frame_count() as u64,
            Self::Stream(stream) => stream.frame_count(),
        }
    }

    pub(crate) fn open(&self, looping: bool, start: u64) -> Result<Input, String> {
        if looping && self.frame_count() < 2 {
            return Err(format!(
                "an audio source of {} frames loops no seam",
                self.frame_count(),
            ));
        }
        match self {
            Self::Decoded(sound) => Ok(Input::Decoded(Arc::clone(sound))),
            Self::Stream(stream) => Ok(Input::Stream(Streamed::new(stream.track(looping, start)?))),
        }
    }
}

impl Input {
    pub(crate) fn sample_rate(&self) -> u32 {
        match self {
            Self::Decoded(sound) => sound.sample_rate(),
            Self::Stream(stream) => stream.track.sample_rate(),
        }
    }

    pub(crate) fn channels(&self) -> Channels {
        match self {
            Self::Decoded(sound) => sound.channels(),
            Self::Stream(stream) => stream.track.channels(),
        }
    }

    pub(crate) fn origin(&self, start: u64) -> f64 {
        match self {
            Self::Decoded(_) => start as f64,
            Self::Stream(_) => 0.0,
        }
    }

    pub(crate) fn sample(&mut self, position: f64, looping: bool) -> Option<[f32; 2]> {
        match self {
            Self::Stream(stream) => stream.sample(position),
            Self::Decoded(sound) => Some(seamed(sound, position, looping)),
        }
    }

    pub(crate) fn seam(&self) -> Option<Seam> {
        match self {
            Self::Decoded(sound) => Seam::of(sound.sample_rate(), sound.frame_count() as u64),
            Self::Stream(_) => None,
        }
    }

    pub(crate) fn finished(&self, position: f64, looping: bool) -> bool {
        match self {
            Self::Decoded(sound) => {
                let frames = sound.frame_count() as f64;
                frames == 0.0 || (!looping && position >= frames)
            }
            Self::Stream(stream) => match stream.track.state() {
                TrackState::Failed => true,
                _ => stream
                    .track
                    .total()
                    .or(stream.track.end())
                    .is_some_and(|end| position >= end as f64),
            },
        }
    }

    pub(crate) fn end(&self) -> Option<f64> {
        match self {
            Self::Decoded(sound) => Some(sound.frame_count() as f64),
            Self::Stream(stream) => stream.track.end().map(|end| end as f64),
        }
    }

    pub(crate) fn playhead(&self, position: f64) -> u64 {
        match self {
            Self::Decoded(_) => position.max(0.0) as u64,
            Self::Stream(stream) => stream.track.playhead(position),
        }
    }

    pub(crate) fn failure(&self) -> Option<Box<str>> {
        match self {
            Self::Decoded(_) => None,
            Self::Stream(stream) => stream.track.failure(),
        }
    }

    pub(crate) fn halt(&self, halt: Halt) {
        if let Self::Stream(stream) = self {
            stream.track.halt(halt);
        }
    }

    pub(crate) fn ready(&self) -> bool {
        match self {
            Self::Decoded(_) => true,
            Self::Stream(stream) => {
                stream.track.state() != TrackState::Open
                    || stream.track.buffered()
                        >= (u64::from(stream.track.sample_rate()) * PRE_ROLL_MS) / 1000
            }
        }
    }
}

const PRE_ROLL_MS: u64 = 50;

impl Streamed {
    pub(crate) fn new(track: Track) -> Self {
        Self {
            track,
            window: VecDeque::with_capacity(LOOKAHEAD),
            base: 0,
        }
    }

    fn sample(&mut self, position: f64) -> Option<[f32; 2]> {
        let floor = position.floor();
        let at = floor.max(0.0) as u64;
        while at + 2 >= self.base + self.window.len() as u64 {
            let Some(frame) = self.track.take() else {
                break;
            };
            if self.window.len() == LOOKAHEAD {
                self.window.pop_front();
                self.base += 1;
            }
            self.window.push_back(frame);
        }
        let held = self.frame(at)?;
        let next = self.frame(at + 1);
        let fraction = (position - floor) as f32;
        if let Some(next) = next {
            let frame = match (self.frame(at.wrapping_sub(1)), self.frame(at + 2)) {
                (Some(previous), Some(after)) => [
                    interpolate(previous[0], held[0], next[0], after[0], fraction),
                    interpolate(previous[1], held[1], next[1], after[1], fraction),
                ],
                _ => [
                    blend(held[0], next[0], fraction),
                    blend(held[1], next[1], fraction),
                ],
            };
            return Some(frame);
        }
        self.track.exhausted().then_some(held)
    }

    fn frame(&self, index: u64) -> Option<[f32; 2]> {
        self.window
            .get(index.checked_sub(self.base)? as usize)
            .copied()
    }
}

fn seamed(sound: &Sound, position: f64, looping: bool) -> [f32; 2] {
    let held = sampled(sound, position, looping);
    if !looping {
        return held;
    }
    let Some(seam) = Seam::of(sound.sample_rate(), sound.frame_count() as u64) else {
        return held;
    };
    let Some(at) = seam.within(position) else {
        return held;
    };
    let fade = seam.fade(at);
    let head = sampled(sound, at, true);
    [
        held[0] * fade.tail + head[0] * fade.head,
        held[1] * fade.tail + head[1] * fade.head,
    ]
}

fn sampled(sound: &Sound, position: f64, looping: bool) -> [f32; 2] {
    let base = position.floor();
    let fraction = (position - base) as f32;
    let at = base as isize;
    let end = sound.frame_count() as isize;
    let sample = |channel: usize| {
        interpolate(
            held(sound, at - 1, channel, end, looping),
            held(sound, at, channel, end, looping),
            held(sound, at + 1, channel, end, looping),
            held(sound, at + 2, channel, end, looping),
            fraction,
        )
    };
    match sound.channels() {
        Channels::Mono => {
            let left = sample(0);
            [left, left]
        }
        Channels::Stereo => [sample(0), sample(1)],
    }
}

fn held(sound: &Sound, index: isize, channel: usize, end: isize, looping: bool) -> f32 {
    let index = if looping {
        index.rem_euclid(end)
    } else {
        index.clamp(0, end - 1)
    } as usize;
    sound.samples()[index * sound.channels().count() + channel]
}

fn interpolate(previous: f32, held: f32, next: f32, after: f32, fraction: f32) -> f32 {
    let a = -previous + 3.0 * held - 3.0 * next + after;
    let b = 2.0 * previous - 5.0 * held + 4.0 * next - after;
    let c = next - previous;
    0.5 * (a * fraction * fraction * fraction + b * fraction * fraction + c * fraction + 2.0 * held)
}

fn blend(held: f32, next: f32, fraction: f32) -> f32 {
    held + (next - held) * fraction
}

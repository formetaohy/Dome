use crate::sound::{Channels, Sound};
use crate::stream::{Stream, Track, TrackState};
use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;
use std::sync::Arc;

const LOOKAHEAD: usize = 4;
const SEAM_MILLIS: u64 = 10;
const SEAM_FLOOR_MILLIS: u64 = 5;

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

#[derive(Clone, Copy)]
pub(crate) struct Seam {
    pub(crate) period: u64,
    pub(crate) span: u64,
    pub(crate) wrap: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct Fade {
    pub(crate) at: f64,
    pub(crate) tail: f32,
    pub(crate) head: f32,
}

impl Seam {
    pub(crate) fn of(rate: u32, period: u64) -> Option<Self> {
        if period < 2 {
            return None;
        }
        let wanted = u64::from(rate) * SEAM_MILLIS / 1_000;
        let floor = u64::from(rate) * SEAM_FLOOR_MILLIS / 1_000;
        let quarter = period / 4;
        let span = if quarter >= floor.max(1) {
            wanted.min(quarter).max(1)
        } else {
            (period / 2).max(1)
        };
        Some(Self {
            period,
            span,
            wrap: period - span,
        })
    }

    pub(crate) fn fade(&self, position: f64) -> Option<Fade> {
        let within = position.rem_euclid(self.period as f64);
        if within < self.wrap as f64 {
            return None;
        }
        let at = within - self.wrap as f64;
        let angle = (at / self.span as f64) as f32 * FRAC_PI_2;
        Some(Fade {
            at,
            tail: angle.cos(),
            head: angle.sin(),
        })
    }

    pub(crate) fn rewrap(&self, cursor: f64) -> f64 {
        let turned = (cursor - self.period as f64).rem_euclid(self.wrap as f64);
        self.span as f64 + turned
    }
}

pub(crate) struct Streamed {
    track: Track,
    window: VecDeque<[f32; 2]>,
    base: u64,
    held: [f32; 2],
    head: Vec<[f32; 2]>,
    filled: usize,
    period: Option<u64>,
}

impl Source {
    pub fn decoded(sound: Arc<Sound>) -> Self {
        Self::Decoded(sound)
    }

    pub fn stream(path: impl Into<PathBuf>) -> Result<Self, String> {
        let stream = Stream::open(path)?;
        if stream.frame_count() == Some(0) {
            return Err(format!(
                "the stream {} holds no sample frame",
                stream.path().display(),
            ));
        }
        Ok(Self::Stream(Arc::new(stream)))
    }

    pub fn identity(&self) -> usize {
        match self {
            Self::Decoded(sound) => Arc::as_ptr(sound) as usize,
            Self::Stream(stream) => Arc::as_ptr(stream) as usize,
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

    pub fn frame_count(&self) -> Option<u64> {
        match self {
            Self::Decoded(sound) => Some(sound.frame_count() as u64),
            Self::Stream(stream) => stream.frame_count(),
        }
    }

    pub(crate) fn open(&self, looping: bool, start: u64) -> Result<Input, String> {
        if looping
            && let Some(frames) = self.frame_count()
            && frames < 2
        {
            return Err(format!("an audio source of {frames} frames loops no seam",));
        }
        match self {
            Self::Decoded(sound) => Ok(Input::Decoded(Arc::clone(sound))),
            Self::Stream(stream) => Ok(Input::Stream(Streamed::new(
                stream.track(looping, start)?,
                start,
            ))),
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

    pub(crate) fn sample(&mut self, position: f64, looping: bool) -> [f32; 2] {
        let held = match self {
            Self::Decoded(sound) => sampled(sound, position, looping),
            Self::Stream(stream) => stream.sample(position),
        };
        if !looping {
            return held;
        }
        let Some(seam) = self.seam() else {
            return held;
        };
        let Some(fade) = seam.fade(position) else {
            return held;
        };
        let head = match self {
            Self::Decoded(sound) => sampled(sound, fade.at, true),
            Self::Stream(stream) => match stream.head(fade.at) {
                Some(head) => head,
                None => return held,
            },
        };
        [
            held[0] * fade.tail + head[0] * fade.head,
            held[1] * fade.tail + head[1] * fade.head,
        ]
    }

    pub(crate) fn period(&self) -> Option<u64> {
        match self {
            Self::Decoded(sound) => Some(sound.frame_count() as u64),
            Self::Stream(stream) => stream.track.period(),
        }
    }

    pub(crate) fn seam(&self) -> Option<Seam> {
        Seam::of(self.sample_rate(), self.period()?)
    }

    pub(crate) fn decoded_seam(&self) -> Option<Seam> {
        match self {
            Self::Decoded(_) => self.seam(),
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
                    .is_some_and(|total| position >= total as f64),
            },
        }
    }

    pub(crate) fn end(&self) -> Option<f64> {
        match self {
            Self::Decoded(sound) => Some(sound.frame_count() as f64),
            Self::Stream(stream) => stream
                .track
                .total()
                .or(stream.track.end())
                .map(|total| total as f64),
        }
    }

    pub(crate) fn playhead(&self, position: f64) -> u64 {
        let at = position.max(0.0) as u64;
        match self {
            Self::Decoded(_) => at,
            Self::Stream(stream) => stream.track.period().map_or(at, |period| at % period),
        }
    }

    pub(crate) fn failure(&self) -> Option<Box<str>> {
        match self {
            Self::Decoded(_) => None,
            Self::Stream(stream) => stream.track.failure(),
        }
    }
}

impl Streamed {
    pub(crate) fn new(track: Track, start: u64) -> Self {
        let period = track.period();
        let head = period
            .and_then(|period| Seam::of(track.sample_rate(), period))
            .map_or_else(Vec::new, |seam| vec![[0.0; 2]; seam.span as usize + 2]);
        Self {
            track,
            window: VecDeque::with_capacity(LOOKAHEAD),
            base: start,
            held: [0.0; 2],
            head,
            filled: 0,
            period,
        }
    }

    fn sample(&mut self, position: f64) -> [f32; 2] {
        if self.track.state() == TrackState::Failed {
            return [0.0; 2];
        }
        let floor = position.floor();
        let at = floor.max(0.0) as u64;
        while at + 2 >= self.base + self.window.len() as u64 {
            let index = self.base + self.window.len() as u64;
            let Some(frame) = self.pull(index) else {
                break;
            };
            if self.window.len() == LOOKAHEAD {
                self.window.pop_front();
                self.base += 1;
            }
            self.window.push_back(frame);
        }
        let read = |index: u64| -> [f32; 2] {
            if index < self.base {
                return self.window.front().copied().unwrap_or(self.held);
            }
            self.window
                .get((index - self.base) as usize)
                .copied()
                .unwrap_or(self.held)
        };
        let previous = read(at.saturating_sub(1));
        let held = read(at);
        let next = read(at + 1);
        let after = read(at + 2);
        let fraction = (position - floor) as f32;
        [
            interpolate(previous[0], held[0], next[0], after[0], fraction),
            interpolate(previous[1], held[1], next[1], after[1], fraction),
        ]
    }

    fn pull(&mut self, index: u64) -> Option<[f32; 2]> {
        let frame = self.track.take()?;
        self.held = frame;
        if let Some(period) = self.period
            && self.filled < self.head.len()
        {
            let slot = (index % period) as usize;
            if slot < self.head.len() {
                self.head[slot] = frame;
                if slot == self.filled {
                    self.filled += 1;
                }
            }
        }
        Some(frame)
    }

    fn head(&self, at: f64) -> Option<[f32; 2]> {
        if at < 0.0 || self.filled < self.head.len() || self.head.len() < 2 {
            return None;
        }
        let floor = at.floor();
        let index = floor as usize;
        if index + 1 >= self.head.len() {
            return None;
        }
        let fraction = (at - floor) as f32;
        let held = self.head[index];
        let next = self.head[index + 1];
        Some([
            held[0] + (next[0] - held[0]) * fraction,
            held[1] + (next[1] - held[1]) * fraction,
        ])
    }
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

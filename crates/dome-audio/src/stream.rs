use crate::decode;
use crate::frames;
use crate::seam::Seam;
use crate::sound::Channels;
use dome_ecs::StateHasher;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const LOOKAHEAD: usize = 1 << 15;
const UNKNOWN: u64 = u64::MAX;
const SECONDS: u64 = u32::MAX as u64;
const PRIMING_TAG: u64 = 1 << 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackState {
    Open = 0,
    Done = 1,
    Failed = 2,
}

impl TrackState {
    fn of(code: u8) -> Self {
        match code {
            0 => Self::Open,
            1 => Self::Done,
            _ => Self::Failed,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Halt {
    Priming(u64),
    Starved(u64),
}

impl Halt {
    fn code(self) -> u64 {
        let (tag, seconds) = match self {
            Self::Priming(seconds) => (PRIMING_TAG, seconds),
            Self::Starved(seconds) => (0, seconds),
        };
        tag | (seconds & SECONDS)
    }

    fn of(code: u64) -> Option<Self> {
        let seconds = code & SECONDS;
        match (code & PRIMING_TAG != 0, seconds) {
            (_, 0) => None,
            (true, seconds) => Some(Self::Priming(seconds)),
            (false, seconds) => Some(Self::Starved(seconds)),
        }
    }

    fn reason(self, path: &Path) -> String {
        match self {
            Self::Priming(seconds) => format!(
                "the stream {} primes no frame within {seconds} seconds",
                path.display(),
            ),
            Self::Starved(seconds) => format!(
                "the stream {} serves no frame for {seconds} seconds",
                path.display(),
            ),
        }
    }
}

struct Signals {
    path: PathBuf,
    total: AtomicU64,
    state: AtomicU8,
    halted: AtomicU64,
    failure: Mutex<Option<Box<str>>>,
}

impl Signals {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            total: AtomicU64::new(UNKNOWN),
            state: AtomicU8::new(TrackState::Open as u8),
            halted: AtomicU64::new(0),
            failure: Mutex::new(None),
        }
    }

    fn settle(&self, to: TrackState) {
        let _ = self.state.compare_exchange(
            TrackState::Open as u8,
            to as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    fn conclude(&self, reason: Option<String>, served: u64) {
        self.total.store(served, Ordering::Release);
        match reason {
            Some(reason) => {
                *self
                    .failure
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = Some(reason.into_boxed_str());
                self.settle(TrackState::Failed);
            }
            None => self.settle(TrackState::Done),
        }
    }

    fn halt(&self, halt: Halt) {
        self.halted.store(halt.code(), Ordering::Release);
        self.settle(TrackState::Failed);
    }

    fn total(&self) -> Option<u64> {
        match self.total.load(Ordering::Acquire) {
            UNKNOWN => None,
            total => Some(total),
        }
    }

    fn state(&self) -> TrackState {
        TrackState::of(self.state.load(Ordering::Acquire))
    }

    fn failure(&self) -> Option<Box<str>> {
        if let Some(held) = self
            .failure
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
        {
            return Some(held);
        }
        let halt = Halt::of(self.halted.load(Ordering::Acquire))?;
        Some(halt.reason(&self.path).into_boxed_str())
    }
}

pub struct Stream {
    path: PathBuf,
    sample_rate: u32,
    channels: Channels,
    frames: u64,
    container: decode::Container,
    fingerprint: u64,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Stream")
            .field("path", &self.path)
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("frames", &self.frames)
            .finish()
    }
}

impl Stream {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let opening = decode::describe(&path)?;
        let mut state = StateHasher::new();
        state.feed_text(path.to_string_lossy().as_ref());
        state.feed_u32(opening.sample_rate);
        state.feed_u32(opening.channels.count() as u32);
        state.feed_u64(opening.frames);
        Ok(Self {
            path,
            sample_rate: opening.sample_rate,
            channels: opening.channels,
            frames: opening.frames,
            container: opening.container,
            fingerprint: state.finish(),
        })
    }

    pub(crate) fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> Channels {
        self.channels
    }

    pub fn frame_count(&self) -> u64 {
        self.frames
    }

    pub(crate) fn track(&self, looping: bool, start: u64) -> Result<Track, String> {
        let seam = looping
            .then(|| Seam::of(self.sample_rate, self.frames))
            .flatten();
        assert!(
            start <= self.frames,
            "the stream {} starts at frame {start} past its {} frames",
            self.path.display(),
            self.frames,
        );
        let start = if seam.is_some() {
            start % self.frames
        } else {
            start
        };
        let (producer, consumer) = frames::channel(LOOKAHEAD);
        let signals = Arc::new(Signals::new(self.path.clone()));
        let held = Arc::clone(&signals);
        let container = self.container.clone();
        let channels = self.channels;
        thread::Builder::new()
            .name(String::from("dome audio stream"))
            .spawn(move || {
                let mut producer = producer;
                let path = held.path.clone();
                let decoded = panic::catch_unwind(AssertUnwindSafe(|| {
                    let mut source = decode::open(&path, &container, channels)?;
                    let mut sink = decode::Sink::new(&mut producer);
                    decode::run(source.as_mut(), seam, start, &mut sink).map(|()| sink.served())
                }));
                let (reason, served) = match decoded {
                    Ok(Ok(served)) => (None, served),
                    Ok(Err(error)) => (Some(error), 0),
                    Err(payload) => (Some(crate::panic::describe(payload)), 0),
                };
                held.conclude(reason, served);
            })
            .map_err(|error| {
                format!(
                    "the sound {} starts no stream: {error}",
                    self.path.display(),
                )
            })?;
        Ok(Track {
            frames: consumer,
            signals,
            looping,
            start,
            length: self.frames,
            seam,
            sample_rate: self.sample_rate,
            channels: self.channels,
        })
    }
}

pub struct Track {
    frames: frames::Consumer,
    signals: Arc<Signals>,
    looping: bool,
    start: u64,
    length: u64,
    seam: Option<Seam>,
    sample_rate: u32,
    channels: Channels,
}

impl std::fmt::Debug for Track {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Track")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("total", &self.total())
            .field("state", &self.state())
            .field("loop", &self.seam)
            .field("end", &self.end())
            .finish()
    }
}

impl Track {
    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn take(&mut self) -> Option<[f32; 2]> {
        self.frames.take()
    }

    pub(crate) fn buffered(&self) -> u64 {
        self.frames.available()
    }

    pub(crate) fn exhausted(&self) -> bool {
        self.state() != TrackState::Open && self.frames.available() == 0
    }

    pub(crate) fn total(&self) -> Option<u64> {
        match self.signals.total() {
            Some(_) if self.looping => None,
            total => total,
        }
    }

    pub(crate) fn state(&self) -> TrackState {
        self.signals.state()
    }

    pub(crate) fn failure(&self) -> Option<Box<str>> {
        self.signals.failure()
    }

    pub(crate) fn halt(&self, halt: Halt) {
        self.signals.halt(halt);
    }

    pub(crate) fn end(&self) -> Option<u64> {
        (!self.looping).then(|| self.length - self.start)
    }

    pub(crate) fn playhead(&self, position: f64) -> u64 {
        let index = position.max(0.0) as u64;
        let Some(seam) = self.seam else {
            return self.start + index;
        };
        let first = self.length - self.start;
        if index < first {
            self.start + index
        } else {
            seam.span + (index - first) % seam.wrap
        }
    }
}

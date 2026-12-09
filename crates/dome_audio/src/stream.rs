use crate::decode;
use crate::frames;
use crate::seam::Seam;
use crate::sound::Channels;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const LOOKAHEAD: usize = 1 << 15;
const UNKNOWN: u64 = u64::MAX;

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

pub struct Stream {
    path: PathBuf,
    sample_rate: u32,
    channels: Channels,
    frames: u64,
    container: decode::Container,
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
        Ok(Self {
            path,
            sample_rate: opening.sample_rate,
            channels: opening.channels,
            frames: opening.frames,
            container: opening.container,
        })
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
        let total = Arc::new(AtomicU64::new(UNKNOWN));
        let state = Arc::new(AtomicU8::new(TrackState::Open as u8));
        let failure = Arc::new(Mutex::new(None));
        let held_total = Arc::clone(&total);
        let held_state = Arc::clone(&state);
        let held_failure = Arc::clone(&failure);
        let path = self.path.clone();
        let container = self.container.clone();
        let channels = self.channels;
        thread::Builder::new()
            .name(String::from("dome audio stream"))
            .spawn(move || {
                let mut producer = producer;
                let decoded = panic::catch_unwind(AssertUnwindSafe(|| {
                    let mut source = decode::open(&path, &container, channels)?;
                    let mut sink = decode::Sink::new(&mut producer);
                    decode::run(source.as_mut(), seam, start, &mut sink).map(|()| sink.served())
                }));
                let mut failure = held_failure
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let (reason, served) = match decoded {
                    Ok(Ok(served)) => (None, served),
                    Ok(Err(error)) => (Some(error), 0),
                    Err(payload) => (Some(raise(payload)), 0),
                };
                if let Some(reason) = reason.as_ref() {
                    *failure = Some(reason.clone().into_boxed_str());
                }
                drop(failure);
                held_total.store(served, Ordering::Release);
                held_state.store(
                    match reason {
                        Some(_) => TrackState::Failed,
                        None => TrackState::Done,
                    } as u8,
                    Ordering::Release,
                );
            })
            .map_err(|error| {
                format!(
                    "the sound {} starts no stream: {error}",
                    self.path.display(),
                )
            })?;
        Ok(Track {
            frames: consumer,
            total,
            state,
            failure,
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
    total: Arc<AtomicU64>,
    state: Arc<AtomicU8>,
    failure: Arc<Mutex<Option<Box<str>>>>,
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

    pub(crate) fn channels(&self) -> Channels {
        self.channels
    }

    pub(crate) fn take(&mut self) -> Option<[f32; 2]> {
        self.frames.take()
    }

    pub(crate) fn total(&self) -> Option<u64> {
        match self.total.load(Ordering::Acquire) {
            UNKNOWN => None,
            _ if self.looping => None,
            total => Some(total),
        }
    }

    pub(crate) fn state(&self) -> TrackState {
        TrackState::of(self.state.load(Ordering::Acquire))
    }

    pub(crate) fn failure(&self) -> Option<Box<str>> {
        self.failure
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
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

fn raise(payload: Box<dyn std::any::Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => match payload.downcast::<&'static str>() {
            Ok(message) => String::from(*message),
            Err(_) => String::from("the stream thread panics without a message"),
        },
    }
}

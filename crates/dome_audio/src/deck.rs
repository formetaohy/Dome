use crate::command::Command;
use crate::device::{Hangup, Output, Render, Stream, Unavailable as AudioUnavailable};
use crate::garbage;
use crate::mixer::Mixer;
use crate::playback::Playback;
use crate::ring;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex};

pub(crate) const COMMAND_CAPACITY: usize = 8192;
pub(crate) const GARBAGE_CAPACITY: usize = 1024;

pub(crate) struct Deck {
    pub(crate) stream: Stream,
    pub(crate) commands: Mutex<ring::Producer<Command>>,
    pub(crate) garbage: garbage::Bin,
    pub(crate) active: Arc<AtomicUsize>,
    pub(crate) reduction: Arc<AtomicU64>,
}

impl Deck {
    pub(crate) fn open(playback: Arc<Playback>) -> Result<Self, AudioUnavailable> {
        let output = Output::open()?;
        let format = output.format();
        let (commands, command_consumer) = ring::channel(COMMAND_CAPACITY);
        let (garbage, bin) = garbage::channel(GARBAGE_CAPACITY);
        let active = Arc::new(AtomicUsize::new(0));
        let reduction = Arc::new(AtomicU64::new(0));
        let mut mixer = Mixer::new(
            format.sample_rate(),
            command_consumer,
            garbage,
            playback,
            Arc::clone(&active),
            Arc::clone(&reduction),
        );
        let stream = output.start(Render::new(Box::new(move |out: &mut [f32]| {
            mixer.render(out)
        })))?;
        Ok(Self {
            stream,
            commands: Mutex::new(commands),
            garbage: bin,
            active,
            reduction,
        })
    }

    pub(crate) fn alive(&self) -> bool {
        self.stream.alive()
    }

    pub(crate) fn drain(&mut self) -> usize {
        self.garbage.drain()
    }

    pub(crate) fn take_failure(&mut self) -> Option<Box<str>> {
        self.garbage.take_failure()
    }

    pub(crate) fn take_hangup(&self) -> Option<Hangup> {
        self.stream.take_hangup()
    }

    pub(crate) fn send_with(&self, build: impl FnOnce() -> Command) -> bool {
        if !self.alive() {
            return false;
        }
        let mut commands = self
            .commands
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        commands.send_with(build)
    }
}

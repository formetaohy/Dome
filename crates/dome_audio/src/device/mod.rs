#[cfg(target_os = "windows")]
mod wasapi;

#[cfg(target_os = "windows")]
use wasapi::Session;

#[cfg(target_os = "linux")]
mod alsa;

#[cfg(target_os = "linux")]
use alsa::Session;

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod coreaudio;

#[cfg(any(target_os = "macos", target_os = "ios"))]
use coreaudio::Session;

#[cfg(target_os = "android")]
mod aaudio;

#[cfg(target_os = "android")]
use aaudio::Session;

#[cfg(not(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "ios",
    target_os = "android"
)))]
compile_error!("no audio device backend targets this platform");

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
#[cfg(any(target_os = "macos", target_os = "ios"))]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

type Body = Box<dyn FnMut(&mut [f32]) + Send>;

#[cfg(any(target_os = "macos", target_os = "ios"))]
#[derive(Default)]
pub(crate) struct Violation {
    frames: AtomicU32,
    buffers: AtomicU32,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
impl Violation {
    fn message(&self) -> String {
        format!(
            "the audio output unit renders {} frames into {} buffers, which holds no interleaved stereo frame",
            self.frames.load(Ordering::Acquire),
            self.buffers.load(Ordering::Acquire),
        )
    }
}

pub struct Render {
    body: Body,
    failed: Arc<AtomicBool>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    violated: Arc<AtomicBool>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    violation: Arc<Violation>,
    reason: Arc<Mutex<Option<String>>>,
}

impl Render {
    pub fn new(body: Body) -> Self {
        Self {
            body,
            failed: Arc::new(AtomicBool::new(false)),
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            violated: Arc::new(AtomicBool::new(false)),
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            violation: Arc::new(Violation::default()),
            reason: Arc::new(Mutex::new(None)),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) fn failure(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.failed)
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) fn violation(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.violated)
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) fn reject(&mut self, frames: u32, buffers: u32) {
        self.violation.frames.store(frames, Ordering::Release);
        self.violation.buffers.store(buffers, Ordering::Release);
        self.violated.store(true, Ordering::Release);
        self.failed.store(true, Ordering::Release);
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) fn violated(&self) -> String {
        self.violation.message()
    }

    pub(crate) fn reason(&self) -> String {
        self.reason
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
            .unwrap_or_else(|| String::from("the audio mixer stops without a message"))
    }

    pub(crate) fn mix(&mut self, block: &mut [f32]) -> bool {
        if self.failed.load(Ordering::Acquire) {
            block.fill(0.0);
            return false;
        }
        match catch_unwind(AssertUnwindSafe(|| (self.body)(block))) {
            Ok(()) => true,
            Err(payload) => {
                let reason = crate::panic::describe(payload);
                *self
                    .reason
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = Some(reason);
                self.failed.store(true, Ordering::Release);
                block.fill(0.0);
                false
            }
        }
    }
}

pub(crate) enum Ending {
    Stopped,
    Device(Unavailable),
    Callback(String),
}

pub(crate) enum Hangup {
    Device(Unavailable),
    Callback(String),
}

fn record(hangup: &Mutex<Option<Hangup>>, ending: Hangup) {
    *hangup.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(ending);
}

const THREAD: &str = "dome audio";

struct Life(Arc<AtomicBool>);

impl Drop for Life {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputFormat {
    sample_rate: u32,
    channels: u16,
}

impl OutputFormat {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        assert!(
            sample_rate > 0,
            "an audio output format of {sample_rate} hertz plays no frame",
        );
        assert!(
            channels == 2,
            "an audio output format of {channels} channels does not mix stereo frames",
        );
        Self {
            sample_rate,
            channels,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

#[derive(Clone, Debug)]
pub struct Unavailable(String);

impl Unavailable {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Unavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Unavailable {}

pub struct Output {
    format: OutputFormat,
    render: Option<SyncSender<Render>>,
    parked: Arc<Mutex<Option<Render>>>,
    ready: Receiver<Result<(), Unavailable>>,
    hangup: Arc<Mutex<Option<Hangup>>>,
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Output {
    pub fn open() -> Result<Self, Unavailable> {
        let (format_send, format_recv) = sync_channel(1);
        let (render_send, render_recv) = sync_channel(1);
        let parked = Arc::new(Mutex::new(None));
        let thread_parked = Arc::clone(&parked);
        let (ready_send, ready_recv) = sync_channel(1);
        let hangup = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let thread_stop = Arc::clone(&stop);
        let thread_alive = Arc::clone(&alive);
        let thread_hangup = Arc::clone(&hangup);
        let join = thread::Builder::new()
            .name(String::from(THREAD))
            .spawn(move || {
                let _life = Life(thread_alive);
                let format_send_outer = format_send.clone();
                let ready_send_outer = ready_send.clone();
                let panicked = catch_unwind(AssertUnwindSafe(|| {
                    let session = match Session::open() {
                        Ok(session) => session,
                        Err(error) => {
                            let _ = format_send.send(Err(error.clone()));
                            let _ = ready_send.send(Err(error));
                            return;
                        }
                    };
                    if format_send.send(Ok(session.format())).is_err() {
                        return;
                    }
                    let Ok(mut render) = render_recv.recv() else {
                        return;
                    };
                    let playing = AtomicBool::new(false);
                    let ready = || {
                        playing.store(true, Ordering::Release);
                        let _ = ready_send.send(Ok(()));
                    };
                    let ending = match catch_unwind(AssertUnwindSafe(|| {
                        session.play(&mut render, &thread_stop, &ready)
                    })) {
                        Ok(ending) => ending,
                        Err(payload) => Ending::Callback(crate::panic::describe(payload)),
                    };
                    *thread_parked
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner()) = Some(render);
                    match ending {
                        Ending::Stopped => {}
                        Ending::Device(error) => {
                            if playing.load(Ordering::Acquire) {
                                record(&thread_hangup, Hangup::Device(error));
                            } else {
                                let _ = ready_send.send(Err(error));
                            }
                        }
                        Ending::Callback(reason) => {
                            record(&thread_hangup, Hangup::Callback(reason));
                        }
                    }
                }));
                if let Err(payload) = panicked {
                    let error = Unavailable::new(format!(
                        "the audio device thread panics: {}",
                        crate::panic::describe(payload)
                    ));
                    let _ = format_send_outer.send(Err(error.clone()));
                    let _ = ready_send_outer.send(Err(error));
                }
            })
            .expect("the audio device thread spawns");
        let format = match format_recv.recv() {
            Ok(Ok(format)) => format,
            Ok(Err(error)) => {
                let _ = join.join();
                return Err(error);
            }
            Err(_) => {
                let _ = join.join();
                return Err(Unavailable::new(
                    "the audio device thread stops before it names an output format",
                ));
            }
        };
        Ok(Self {
            format,
            render: Some(render_send),
            parked,
            ready: ready_recv,
            hangup,
            stop,
            alive,
            join: Some(join),
        })
    }

    pub fn format(&self) -> OutputFormat {
        self.format
    }

    pub fn start(mut self, render: Render) -> Result<Stream, Unavailable> {
        let Some(sender) = self.render.take() else {
            panic!("an audio output starts one stream");
        };
        if sender.send(render).is_err() {
            self.stop();
            return Err(Unavailable::new(
                "the audio device thread stops before it plays a frame",
            ));
        }
        match self.ready.recv() {
            Ok(Ok(())) => {
                let join = self.join.take();
                Ok(Stream {
                    stop: Arc::clone(&self.stop),
                    alive: Arc::clone(&self.alive),
                    hangup: Arc::clone(&self.hangup),
                    parked: Arc::clone(&self.parked),
                    join,
                })
            }
            Ok(Err(error)) => {
                self.stop();
                Err(error)
            }
            Err(_) => {
                self.stop();
                Err(Unavailable::new(
                    "the audio device thread stops before it starts its stream",
                ))
            }
        }
    }

    fn stop(&mut self) {
        let Some(join) = self.join.take() else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        self.render = None;
        let _ = join.join();
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Stream {
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    hangup: Arc<Mutex<Option<Hangup>>>,
    parked: Arc<Mutex<Option<Render>>>,
    join: Option<JoinHandle<()>>,
}

impl Stream {
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub(crate) fn take_hangup(&self) -> Option<Hangup> {
        self.hangup
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        let parked = self
            .parked
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        drop(parked);
    }
}

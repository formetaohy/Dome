use crate::frames;
use crate::ogg;
use crate::sound::Channels;
use crate::vorbis;
use crate::wav;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const RIFF: &[u8; 4] = b"RIFF";
const OGG: &[u8; 4] = b"OggS";
const LOOKAHEAD: usize = 1 << 15;
const BLOCK: usize = 4096;
const UNKNOWN: u64 = u64::MAX;

#[derive(Clone, Debug)]
enum Container {
    Wav(wav::Header),
    Vorbis(ogg::Index),
}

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
    frames: Option<u64>,
    container: Container,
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
        let mut file = File::open(&path)
            .map_err(|error| format!("the sound {} opens no stream: {error}", path.display()))?;
        let mut magic = [0u8; 4];
        file.read_exact(&mut magic).map_err(|error| {
            format!(
                "the sound {} holds no stream header: {error}",
                path.display()
            )
        })?;
        let what = format!("the sound {}", path.display());
        let (sample_rate, channels, frames, container) = if &magic == RIFF {
            file.seek(SeekFrom::Start(0))
                .map_err(|error| format!("{what} seeks no header: {error}"))?;
            let header = wav::header(&mut file, &what)?;
            let pcm = header.pcm();
            (
                pcm.sample_rate(),
                pcm.channels(),
                Some(header.frames()),
                Container::Wav(header),
            )
        } else if &magic == OGG {
            file.seek(SeekFrom::Start(0))
                .map_err(|error| format!("{what} seeks no header: {error}"))?;
            let index = vorbis::scan(&mut file, &what)?;
            let mut packets = ogg::Packets::open(file, index.link(0).bos(), index.serial(), &what)?;
            let headers = vorbis::Headers::read(&mut packets, &what)?;
            (
                headers.sample_rate(),
                headers.channels(),
                Some(index.frames()),
                Container::Vorbis(index),
            )
        } else {
            return Err(format!("{what} holds no waveform or vorbis stream"));
        };
        if sample_rate == 0 {
            return Err(format!("{what} plays at no sample rate"));
        }
        Ok(Self {
            path,
            sample_rate,
            channels,
            frames,
            container,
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

    pub fn frame_count(&self) -> Option<u64> {
        self.frames
    }

    pub(crate) fn track(&self, looping: bool, start: u64) -> Result<Track, String> {
        assert!(
            self.frames.is_none_or(|frames| start <= frames),
            "the stream {} starts at frame {start} past its {} frames",
            self.path.display(),
            self.frames.unwrap_or(0),
        );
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
                let mut served = 0u64;
                let decoded = panic::catch_unwind(AssertUnwindSafe(|| {
                    decode(
                        &path,
                        &container,
                        channels,
                        looping,
                        start,
                        &mut producer,
                        &mut served,
                    )
                }));
                let mut failure = held_failure
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let reason = match decoded {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(error),
                    Err(payload) => Some(raise(payload)),
                };
                if let Some(reason) = reason.as_ref() {
                    *failure = Some(reason.clone().into_boxed_str());
                }
                drop(failure);
                held_total.store(start + served, Ordering::Release);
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
            length: self.frames,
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
    length: Option<u64>,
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
            .field("period", &self.period())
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

    pub(crate) fn period(&self) -> Option<u64> {
        if self.looping {
            self.length.filter(|length| *length > 0)
        } else {
            None
        }
    }

    pub(crate) fn end(&self) -> Option<u64> {
        if self.looping { None } else { self.length }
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

fn decode(
    path: &Path,
    container: &Container,
    channels: Channels,
    looping: bool,
    start: u64,
    producer: &mut frames::Producer,
    served: &mut u64,
) -> Result<(), String> {
    match container {
        Container::Wav(header) => decode_wav(
            path,
            header.clone(),
            looping,
            start,
            channels,
            producer,
            served,
        ),
        Container::Vorbis(index) => {
            decode_vorbis(path, index, looping, start, channels, producer, served)
        }
    }
}

fn decode_wav(
    path: &Path,
    header: wav::Header,
    looping: bool,
    start: u64,
    channels: Channels,
    producer: &mut frames::Producer,
    served: &mut u64,
) -> Result<(), String> {
    let what = format!("the sound {}", path.display());
    let file = File::open(path).map_err(|error| format!("{what} reopens no stream: {error}"))?;
    let mut reader = wav::Reader::open(file, header);
    reader
        .seek(start)
        .map_err(|error| format!("{what} seeks no frame {start}: {error}"))?;
    let mut from_zero = start == 0;
    let mut progress = 0u64;
    loop {
        if producer.closed() {
            return Ok(());
        }
        let samples = reader
            .read(BLOCK)
            .map_err(|error| format!("{what} decodes no wave: {error}"))?;
        if samples.is_empty() {
            if !looping || (from_zero && progress == 0) {
                return Ok(());
            }
            reader
                .seek(0)
                .map_err(|error| format!("{what} restarts no loop: {error}"))?;
            from_zero = true;
            progress = 0;
            continue;
        }
        let frames = stereo(&samples, channels);
        *served += frames.len() as u64;
        progress += frames.len() as u64;
        if !write(producer, &frames) {
            return Ok(());
        }
    }
}

fn decode_vorbis(
    path: &Path,
    index: &ogg::Index,
    looping: bool,
    start: u64,
    channels: Channels,
    producer: &mut frames::Producer,
    served: &mut u64,
) -> Result<(), String> {
    let what = format!("the sound {}", path.display());
    let mut at = start;
    loop {
        let before = *served;
        decode_vorbis_pass(path, index, at, channels, &what, producer, served)?;
        if !looping || (at == 0 && *served == before) {
            return Ok(());
        }
        at = 0;
    }
}

fn decode_vorbis_pass(
    path: &Path,
    index: &ogg::Index,
    at: u64,
    channels: Channels,
    what: &str,
    producer: &mut frames::Producer,
    served: &mut u64,
) -> Result<(), String> {
    if at == index.frames() || producer.closed() {
        return Ok(());
    }
    let (mut link, local, landing) = index.landing(at);
    let headers = vorbis::Headers::read(
        &mut ogg::Packets::open(
            open(path, what)?,
            index.link(link).bos(),
            index.link(link).serial(),
            what,
        )?,
        what,
    )?;
    let mut decoder = vorbis::Decoder::new(headers);
    let mut packets = ogg::Packets::open(
        open(path, what)?,
        landing.offset(),
        index.link(link).serial(),
        what,
    )?;
    let mut warming = landing.end() > 0;
    let mut skip = local - landing.end();
    let mut left = index.link(link).frames() - local;
    while let Some(packet) = packets.next()? {
        if producer.closed() {
            return Ok(());
        }
        let next = index.page_link(packet.page());
        if next != link {
            if left > 0 {
                return Err(format!(
                    "{what} holds a stream {} at {} that decodes fewer frames than the {} its pages hold",
                    index.link(link).serial(),
                    index.link(link).bos(),
                    index.link(link).frames(),
                ));
            }
            link = next;
            left = index.link(link).frames();
            decoder = vorbis::Decoder::new(vorbis::Headers::start(packet, &mut packets, what)?);
            continue;
        }
        if warming && packet.page() != landing.offset() {
            warming = false;
        }
        let frames = stereo(&decoder.samples(packet.data(), what)?, channels);
        if warming {
            continue;
        }
        if !serve(producer, frames, &mut skip, &mut left, served) {
            return Ok(());
        }
    }
    if left > 0 {
        return Err(format!(
            "{what} decodes fewer frames than the {} its pages hold",
            index.frames(),
        ));
    }
    Ok(())
}

fn open(path: &Path, what: &str) -> Result<BufReader<File>, String> {
    let file = File::open(path).map_err(|error| format!("{what} opens no stream: {error}"))?;
    Ok(BufReader::new(file))
}

fn serve(
    producer: &mut frames::Producer,
    frames: Vec<[f32; 2]>,
    skip: &mut u64,
    left: &mut u64,
    served: &mut u64,
) -> bool {
    let frames = skip_frames(frames, skip);
    let held = (*left).min(frames.len() as u64) as usize;
    *left -= held as u64;
    *served += held as u64;
    write(producer, &frames[..held])
}

fn skip_frames(mut frames: Vec<[f32; 2]>, skip: &mut u64) -> Vec<[f32; 2]> {
    if *skip == 0 {
        return frames;
    }
    let held = (*skip).min(frames.len() as u64) as usize;
    frames.drain(..held);
    *skip -= held as u64;
    frames
}

fn stereo(samples: &[f32], channels: Channels) -> Vec<[f32; 2]> {
    match channels {
        Channels::Mono => samples.iter().map(|sample| [*sample, *sample]).collect(),
        Channels::Stereo => samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| [pair[0], pair[1]])
            .collect(),
    }
}

fn write(producer: &mut frames::Producer, frames: &[[f32; 2]]) -> bool {
    let mut at = 0;
    while at < frames.len() {
        if producer.closed() {
            return false;
        }
        let written = producer.write(&frames[at..]);
        at += written;
        if written == 0 {
            thread::sleep(Duration::from_millis(1));
        }
    }
    true
}

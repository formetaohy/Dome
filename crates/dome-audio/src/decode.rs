use crate::frames;
use crate::ogg;
use crate::seam::Seam;
use crate::sound::Channels;
use crate::vorbis;
use crate::wav;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::thread;
use std::time::Duration;

const RIFF: &[u8; 4] = b"RIFF";
const OGG: &[u8; 4] = b"OggS";
const BLOCK: usize = 4096;

#[derive(Clone, Debug)]
pub(crate) enum Container {
    Wave(wav::Header),
    Vorbis(ogg::Index),
}

pub(crate) struct Opening {
    pub(crate) sample_rate: u32,
    pub(crate) channels: Channels,
    pub(crate) frames: u64,
    pub(crate) container: Container,
}

pub(crate) fn describe(path: &Path) -> Result<Opening, String> {
    let what = format!("the sound {}", path.display());
    let mut file = File::open(path).map_err(|error| format!("{what} opens no stream: {error}"))?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)
        .map_err(|error| format!("{what} holds no stream header: {error}"))?;
    let (sample_rate, channels, frames, container) = if &magic == RIFF {
        file.seek(SeekFrom::Start(0))
            .map_err(|error| format!("{what} seeks no header: {error}"))?;
        let header = wav::header(&mut file, &what)?;
        let (sample_rate, channels) = {
            let pcm = header.pcm();
            (pcm.sample_rate(), pcm.channels())
        };
        (
            sample_rate,
            channels,
            header.frames(),
            Container::Wave(header),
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
            index.frames(),
            Container::Vorbis(index),
        )
    } else {
        return Err(format!("{what} holds no waveform or vorbis stream"));
    };
    if sample_rate == 0 {
        return Err(format!("{what} plays at no sample rate"));
    }
    if frames == 0 {
        return Err(format!("{what} holds no sample frame"));
    }
    Ok(Opening {
        sample_rate,
        channels,
        frames,
        container,
    })
}

pub(crate) fn open(
    path: &Path,
    container: &Container,
    channels: Channels,
) -> Result<Box<dyn Source>, String> {
    let what = format!("the sound {}", path.display());
    Ok(match container {
        Container::Wave(header) => {
            let file =
                File::open(path).map_err(|error| format!("{what} reopens no stream: {error}"))?;
            let reader = wav::Reader::open(file, header.clone());
            Box::new(Wave {
                reader,
                channels,
                what,
            })
        }
        Container::Vorbis(index) => Box::new(Vorbis::open(path, index.clone(), channels, what)?),
    })
}

pub(crate) trait Source {
    fn what(&self) -> &str;

    fn reposition(&mut self, frame: u64) -> Result<(), String>;

    fn pull(&mut self, out: &mut Vec<[f32; 2]>, wanted: usize) -> Result<usize, String>;
}

pub(crate) fn run(
    source: &mut dyn Source,
    seam: Option<Seam>,
    start: u64,
    sink: &mut Sink<'_>,
) -> Result<(), String> {
    match seam {
        None => {
            source.reposition(start)?;
            pump(source, sink)
        }
        Some(seam) => hold(source, seam, start, sink),
    }
}

fn pump(source: &mut dyn Source, sink: &mut Sink<'_>) -> Result<(), String> {
    let mut buffer = Vec::new();
    loop {
        if sink.closed() {
            return Ok(());
        }
        if source.pull(&mut buffer, BLOCK)? == 0 {
            return Ok(());
        }
        if !sink.write(&buffer) {
            return Ok(());
        }
    }
}

fn hold(
    source: &mut dyn Source,
    seam: Seam,
    start: u64,
    sink: &mut Sink<'_>,
) -> Result<(), String> {
    let mut head = vec![[0.0f32; 2]; seam.span as usize];
    if start > 0 {
        source.reposition(0)?;
        let span = head.len();
        let held = source.pull(&mut head, span)?;
        if held < span {
            return Err(format!(
                "{} holds {held} samples where its {} frame seam needs {span}",
                source.what(),
                seam.period,
            ));
        }
    }
    source.reposition(start)?;
    let mut at = start;
    let mut buffer = Vec::new();
    loop {
        if sink.closed() {
            return Ok(());
        }
        if at >= seam.period {
            source.reposition(seam.span)?;
            at = seam.span;
        }
        let wanted = (seam.period - at).min(BLOCK as u64) as usize;
        let held = source.pull(&mut buffer, wanted)?;
        if held == 0 {
            return Err(format!(
                "{} decodes the {at} frames of its {} frame loop before the sound ends",
                source.what(),
                seam.period,
            ));
        }
        for (offset, frame) in buffer.iter_mut().enumerate() {
            let position = at + offset as u64;
            if start == 0 && position < seam.span {
                head[position as usize] = *frame;
            }
            if position >= seam.wrap {
                let fade = seam.fade((position - seam.wrap) as f64);
                let first = head[(position - seam.wrap) as usize];
                *frame = [
                    frame[0] * fade.tail + first[0] * fade.head,
                    frame[1] * fade.tail + first[1] * fade.head,
                ];
            }
        }
        if !sink.write(&buffer) {
            return Ok(());
        }
        at += held as u64;
    }
}

pub(crate) struct Sink<'a> {
    producer: &'a mut frames::Producer,
    served: u64,
}

impl<'a> Sink<'a> {
    pub(crate) fn new(producer: &'a mut frames::Producer) -> Self {
        Self {
            producer,
            served: 0,
        }
    }

    pub(crate) fn served(&self) -> u64 {
        self.served
    }

    fn closed(&self) -> bool {
        self.producer.closed()
    }

    fn write(&mut self, frames: &[[f32; 2]]) -> bool {
        let mut at = 0;
        while at < frames.len() {
            if self.producer.closed() {
                return false;
            }
            let written = self.producer.write(&frames[at..]);
            at += written;
            self.served += written as u64;
            if written == 0 {
                thread::sleep(Duration::from_millis(1));
            }
        }
        true
    }
}

struct Wave {
    reader: wav::Reader,
    channels: Channels,
    what: String,
}

impl Source for Wave {
    fn what(&self) -> &str {
        &self.what
    }

    fn reposition(&mut self, frame: u64) -> Result<(), String> {
        self.reader
            .seek(frame)
            .map_err(|error| format!("{} seeks no frame {frame}: {error}", self.what))
    }

    fn pull(&mut self, out: &mut Vec<[f32; 2]>, wanted: usize) -> Result<usize, String> {
        let samples = self
            .reader
            .read(wanted)
            .map_err(|error| format!("{} decodes no wave: {error}", self.what))?;
        *out = stereo(&samples, self.channels);
        Ok(out.len())
    }
}

struct Vorbis {
    index: ogg::Index,
    channels: Channels,
    what: String,
    packets: ogg::Packets<BufReader<File>>,
    decoders: Vec<Option<vorbis::Decoder>>,
    link: usize,
    left: u64,
    skip: u64,
    priming: bool,
    landing: u64,
    pending: VecDeque<[f32; 2]>,
}

impl Vorbis {
    fn open(
        path: &Path,
        index: ogg::Index,
        channels: Channels,
        what: String,
    ) -> Result<Self, String> {
        let file =
            File::open(path).map_err(|error| format!("{what} reopens no stream: {error}"))?;
        let packets = ogg::Packets::open(
            BufReader::new(file),
            index.link(0).bos(),
            index.serial(),
            &what,
        )?;
        let decoders = (0..index.link_count()).map(|_| None).collect();
        Ok(Self {
            index,
            channels,
            what,
            packets,
            decoders,
            link: 0,
            left: 0,
            skip: 0,
            priming: false,
            landing: 0,
            pending: VecDeque::new(),
        })
    }

    fn install(&mut self, link: usize) -> Result<(), String> {
        if self.decoders[link].is_some() {
            return Ok(());
        }
        let at = self.index.link(link);
        self.packets.rewind(at.bos(), at.serial())?;
        let headers = vorbis::Headers::read(&mut self.packets, &self.what)?;
        self.decoders[link] = Some(vorbis::Decoder::new(headers));
        Ok(())
    }

    fn adopt(&mut self, link: usize, first: ogg::Packet) -> Result<(), String> {
        if self.decoders[link].is_some() {
            vorbis::Headers::pass(&mut self.packets, &self.what)?;
            if let Some(decoder) = self.decoders[link].as_mut() {
                decoder.reset();
            }
        } else {
            let headers = vorbis::Headers::start(first, &mut self.packets, &self.what)?;
            self.decoders[link] = Some(vorbis::Decoder::new(headers));
        }
        self.link = link;
        self.left = self.index.link(link).frames();
        self.skip = 0;
        self.priming = false;
        self.pending.clear();
        Ok(())
    }

    fn feed(&mut self, mut frames: Vec<[f32; 2]>) {
        if self.skip > 0 {
            let dropped = self.skip.min(frames.len() as u64) as usize;
            frames.drain(..dropped);
            self.skip -= dropped as u64;
        }
        let count = self.left.min(frames.len() as u64) as usize;
        self.left -= count as u64;
        frames.truncate(count);
        self.pending.extend(frames);
    }
}

impl Source for Vorbis {
    fn what(&self) -> &str {
        &self.what
    }

    fn reposition(&mut self, at: u64) -> Result<(), String> {
        let (link, local, landing) = self.index.landing(at);
        self.install(link)?;
        let serial = self.index.link(link).serial();
        self.packets.rewind(landing.offset(), serial)?;
        self.link = link;
        self.left = self.index.link(link).frames() - local;
        self.skip = local - landing.end();
        self.priming = landing.end() > 0;
        self.landing = landing.offset();
        self.pending.clear();
        if let Some(decoder) = self.decoders[link].as_mut() {
            decoder.reset();
        }
        Ok(())
    }

    fn pull(&mut self, out: &mut Vec<[f32; 2]>, wanted: usize) -> Result<usize, String> {
        out.clear();
        while out.len() < wanted {
            if let Some(frame) = self.pending.pop_front() {
                out.push(frame);
                continue;
            }
            let Some(packet) = self.packets.next()? else {
                if self.left > 0 {
                    let at = self.index.link(self.link);
                    return Err(format!(
                        "{} holds a stream {} at {} that ends {} frames before the {} its pages hold",
                        self.what,
                        at.serial(),
                        at.bos(),
                        self.left,
                        at.frames(),
                    ));
                }
                break;
            };
            let link = self.index.page_link(packet.page());
            if link != self.link {
                let at = self.index.link(self.link);
                if self.left > 0 {
                    return Err(format!(
                        "{} holds a stream {} at {} that decodes fewer frames than the {} its pages hold",
                        self.what,
                        at.serial(),
                        at.bos(),
                        at.frames(),
                    ));
                }
                self.adopt(link, packet)?;
                continue;
            }
            if self.priming && packet.page() != self.landing {
                self.priming = false;
            }
            let channels = self.channels;
            let samples = {
                let Self {
                    decoders,
                    link,
                    what,
                    ..
                } = &mut *self;
                let decoder = decoders[*link].as_mut().unwrap_or_else(|| {
                    panic!("a vorbis stream at link {link} decodes before it reads its headers")
                });
                decoder.samples(packet.data(), what)?
            };
            if self.priming {
                continue;
            }
            self.feed(stereo(&samples, channels));
        }
        Ok(out.len())
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::Sound;
    use std::path::PathBuf;

    fn temp(name: &str, bytes: &[u8]) -> PathBuf {
        let held =
            std::env::temp_dir().join(format!("dome-audio-test-{name}-{}.bin", std::process::id()));
        std::fs::write(&held, bytes).unwrap();
        held
    }

    #[test]
    fn unknown_magic_fails() {
        let path = temp("magic", b"not a sound at all");
        let error = describe(&path).err().unwrap();
        assert!(error.contains("no waveform or vorbis stream"), "{error}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn short_stream_fails() {
        let path = temp("short", b"RI");
        assert!(describe(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn truncated_ogg_page_fails() {
        let path = temp("ogg", b"OggS\x00\x02");
        assert!(describe(&path).is_err());
        std::fs::remove_file(path).unwrap();
        assert!(Sound::decode(b"OggS", "the sound").is_err());
        assert!(Sound::decode(b"OggS\x00\x02garbagegarbagegarbage", "the sound").is_err());
    }
}

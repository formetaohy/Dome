use crate::ogg;
use crate::sound::{Channels, Sound};
use lewton::audio::{PreviousWindowRight, get_decoded_sample_count, read_audio_packet_generic};
use lewton::header::{
    IdentHeader, SetupHeader, read_header_comment, read_header_ident, read_header_setup,
};
use lewton::samples::InterleavedSamples;
use std::io::{Cursor, Read, Seek};

pub(crate) struct Headers {
    ident: IdentHeader,
    setup: SetupHeader,
    channels: Channels,
    sample_rate: u32,
}

impl Headers {
    pub(crate) fn read(
        packets: &mut ogg::Packets<impl Read + Seek>,
        what: &str,
    ) -> Result<Self, String> {
        let first = packet(packets, what)?;
        let ident = read_header_ident(first.data())
            .map_err(|error| format!("{what} holds no vorbis identity header: {error}"))?;
        Self::rest(ident, packets, what)
    }

    pub(crate) fn start(
        first: ogg::Packet,
        packets: &mut ogg::Packets<impl Read + Seek>,
        what: &str,
    ) -> Result<Self, String> {
        let ident = read_header_ident(first.data())
            .map_err(|error| format!("{what} holds no vorbis identity header: {error}"))?;
        Self::rest(ident, packets, what)
    }

    pub(crate) fn pass(
        packets: &mut ogg::Packets<impl Read + Seek>,
        what: &str,
    ) -> Result<(), String> {
        packet(packets, what)?;
        packet(packets, what)?;
        Ok(())
    }

    fn rest(
        ident: IdentHeader,
        packets: &mut ogg::Packets<impl Read + Seek>,
        what: &str,
    ) -> Result<Self, String> {
        read_header_comment(packet(packets, what)?.data())
            .map_err(|error| format!("{what} holds no vorbis comment header: {error}"))?;
        let setup = read_header_setup(
            packet(packets, what)?.data(),
            ident.audio_channels,
            (ident.blocksize_0, ident.blocksize_1),
        )
        .map_err(|error| format!("{what} holds no vorbis setup header: {error}"))?;
        let channels = match ident.audio_channels {
            1 => Channels::Mono,
            2 => Channels::Stereo,
            channels => {
                return Err(format!(
                    "{what} holds {channels} channels where one or two stand"
                ));
            }
        };
        if ident.audio_sample_rate == 0 {
            return Err(format!("{what} plays at no sample rate"));
        }
        Ok(Self {
            sample_rate: ident.audio_sample_rate,
            ident,
            setup,
            channels,
        })
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub(crate) fn channels(&self) -> Channels {
        self.channels
    }

    fn frames(&self, packet: &[u8], what: &str) -> Result<i64, String> {
        get_decoded_sample_count(&self.ident, &self.setup, packet)
            .map(|frames| frames as i64)
            .map_err(|error| format!("{what} spans no vorbis packet: {error}"))
    }
}

fn packet(packets: &mut ogg::Packets<impl Read + Seek>, what: &str) -> Result<ogg::Packet, String> {
    packets
        .next()?
        .ok_or_else(|| format!("{what} holds fewer vorbis headers than three"))
}

struct Chain {
    format: Option<(u32, Channels)>,
}

impl ogg::Origin for Chain {
    fn origin<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        link: &ogg::Link,
        what: &str,
    ) -> Result<i64, String> {
        let mut packets = ogg::Packets::open(reader, link.bos(), link.serial(), what)?;
        let headers = Headers::read(&mut packets, what)?;
        match self.format {
            Some((sample_rate, channels)) => {
                if headers.sample_rate() != sample_rate || headers.channels() != channels {
                    return Err(format!(
                        "{what} holds a stream {} at {} of {} hertz and {} channels where {sample_rate} hertz and {} channels stand",
                        link.serial(),
                        link.bos(),
                        headers.sample_rate(),
                        headers.channels().count(),
                        channels.count(),
                    ));
                }
            }
            None => self.format = Some((headers.sample_rate(), headers.channels())),
        }
        let first = link.pages().first().ok_or_else(|| {
            format!(
                "{what} holds no page of audio packets in stream {} at {}",
                link.serial(),
                link.bos(),
            )
        })?;
        let mut frames = 0i64;
        let mut primed = false;
        while let Some(packet) = packets.next()? {
            if packet.page() != first.offset() {
                break;
            }
            if primed {
                frames += headers.frames(packet.data(), what)?;
            }
            primed = true;
        }
        if !primed {
            return Err(format!(
                "{what} holds no packet on the page at {} of its stream {}",
                first.offset(),
                link.serial(),
            ));
        }
        Ok(first.granule() - frames)
    }
}

pub(crate) fn scan<R: Read + Seek>(reader: &mut R, what: &str) -> Result<ogg::Index, String> {
    ogg::Index::scan(reader, what, &mut Chain { format: None })
}

pub(crate) struct Decoder {
    ident: IdentHeader,
    setup: SetupHeader,
    window: PreviousWindowRight,
}

impl Decoder {
    pub(crate) fn new(headers: Headers) -> Self {
        Self {
            ident: headers.ident,
            setup: headers.setup,
            window: PreviousWindowRight::new(),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.window = PreviousWindowRight::new();
    }

    pub(crate) fn samples(&mut self, packet: &[u8], what: &str) -> Result<Vec<f32>, String> {
        let decoded: InterleavedSamples<i16> =
            read_audio_packet_generic(&self.ident, &self.setup, packet, &mut self.window)
                .map_err(|error| format!("{what} decodes no vorbis packet: {error}"))?;
        Ok(decoded
            .samples
            .iter()
            .map(|sample| f32::from(*sample) / 32_768.0)
            .collect())
    }
}

pub(crate) fn decode(bytes: &[u8], what: &str) -> Result<Sound, String> {
    let mut source = Cursor::new(bytes);
    let index = scan(&mut source, what)?;
    let mut packets = ogg::Packets::open(
        Cursor::new(bytes),
        index.link(0).bos(),
        index.serial(),
        what,
    )?;
    let headers = Headers::read(&mut packets, what)?;
    let channels = headers.channels();
    let sample_rate = headers.sample_rate();
    let mut decoder = Decoder::new(headers);
    let mut samples = Vec::new();
    let mut held = Vec::new();
    let mut link = 0usize;
    while let Some(packet) = packets.next()? {
        let at = index.page_link(packet.page());
        if at != link {
            append(&index, link, &mut held, &mut samples, channels, what)?;
            decoder = Decoder::new(Headers::start(packet, &mut packets, what)?);
            link = at;
            continue;
        }
        held.extend(decoder.samples(packet.data(), what)?);
    }
    append(&index, link, &mut held, &mut samples, channels, what)?;
    Ok(Sound::new(sample_rate, channels, samples))
}

fn append(
    index: &ogg::Index,
    link: usize,
    held: &mut Vec<f32>,
    samples: &mut Vec<f32>,
    channels: Channels,
    what: &str,
) -> Result<(), String> {
    let span = index.link(link).frames() * channels.count() as u64;
    if (held.len() as u64) < span {
        return Err(format!(
            "{what} holds a stream {} at {} that decodes fewer sample frames than the {} its pages hold",
            index.link(link).serial(),
            index.link(link).bos(),
            index.link(link).frames(),
        ));
    }
    held.truncate(span as usize);
    samples.append(held);
    Ok(())
}

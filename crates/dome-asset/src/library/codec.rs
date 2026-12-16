use super::work::PreparedTexture;
use crate::digest::Digest;
use dome_audio::{Channels, Sound, Source};
use dome_image::{AstcBlock, ColorSpace, PixelFormat, Spaces};
use dome_render::environment::Panorama;
use std::sync::Arc;

const COOK_VERSION: u64 = 1;

pub(super) fn image_key(fingerprint: Digest, spaces: Spaces) -> Digest {
    let mut key = Digest::builder();
    key.text("dome-cook")
        .number(COOK_VERSION)
        .text("image")
        .digest(fingerprint)
        .number(u64::from(spaces.holds(ColorSpace::Srgb)))
        .number(u64::from(spaces.holds(ColorSpace::Linear)));
    key.finish()
}

pub(super) fn mesh_key(fingerprint: Digest) -> Digest {
    let mut key = Digest::builder();
    key.text("dome-cook")
        .number(COOK_VERSION)
        .text("mesh")
        .digest(fingerprint);
    key.finish()
}

pub(super) fn sound_key(fingerprint: Digest) -> Digest {
    let mut key = Digest::builder();
    key.text("dome-cook")
        .number(COOK_VERSION)
        .text("sound")
        .digest(fingerprint);
    key.finish()
}

pub(super) fn environment_key(fingerprint: Digest) -> Digest {
    let mut key = Digest::builder();
    key.text("dome-cook")
        .number(COOK_VERSION)
        .text("environment")
        .digest(fingerprint);
    key.finish()
}

fn format_code(format: PixelFormat) -> u32 {
    let flag = |value: bool| u32::from(value);
    match format {
        PixelFormat::Rgba8 { srgb } => flag(srgb),
        PixelFormat::Bc1 { srgb } => 2 + flag(srgb),
        PixelFormat::Bc2 { srgb } => 4 + flag(srgb),
        PixelFormat::Bc3 { srgb } => 6 + flag(srgb),
        PixelFormat::Bc4 { signed } => 8 + flag(signed),
        PixelFormat::Bc5 { signed } => 10 + flag(signed),
        PixelFormat::Bc6h { signed } => 12 + flag(signed),
        PixelFormat::Bc7 { srgb } => 14 + flag(srgb),
        PixelFormat::Astc { block, srgb } => {
            let at = AstcBlock::ALL
                .iter()
                .position(|held| *held == block)
                .expect("a pixel format keeps an enumerated ASTC block")
                as u32;
            16 + at * 2 + flag(srgb)
        }
    }
}

fn format_from_code(code: u32) -> Option<PixelFormat> {
    let flag = |value: u32| value != 0;
    Some(match code {
        0..=1 => PixelFormat::Rgba8 { srgb: flag(code) },
        2..=3 => PixelFormat::Bc1 {
            srgb: flag(code - 2),
        },
        4..=5 => PixelFormat::Bc2 {
            srgb: flag(code - 4),
        },
        6..=7 => PixelFormat::Bc3 {
            srgb: flag(code - 6),
        },
        8..=9 => PixelFormat::Bc4 {
            signed: flag(code - 8),
        },
        10..=11 => PixelFormat::Bc5 {
            signed: flag(code - 10),
        },
        12..=13 => PixelFormat::Bc6h {
            signed: flag(code - 12),
        },
        14..=15 => PixelFormat::Bc7 {
            srgb: flag(code - 14),
        },
        _ => {
            let at = (code - 16) as usize;
            let block = AstcBlock::ALL.get(at / 2).copied()?;
            PixelFormat::Astc {
                block,
                srgb: flag((at % 2) as u32),
            }
        }
    })
}

pub(super) fn encode_image(extent: u32, textures: &[PreparedTexture]) -> Vec<u8> {
    let mut out = Payload::default();
    out.u32(extent);
    out.u32(textures.len() as u32);
    for texture in textures {
        out.u8(match texture.key.1 {
            ColorSpace::Srgb => 0,
            ColorSpace::Linear => 1,
        });
        out.u32(texture.width);
        out.u32(texture.height);
        out.u32(format_code(texture.source_format));
        out.u32(texture.mip_levels);
        out.u8(u8::from(texture.generate_mips));
        out.u32(texture.data.len() as u32);
        for level in texture.data.iter() {
            out.bytes(level);
        }
    }
    out.bytes
}

pub(super) fn decode_image(
    bytes: &[u8],
    id: &str,
    fingerprint: Digest,
    extent: u32,
) -> Option<Vec<PreparedTexture>> {
    let mut input = Input::new(bytes);
    if input.u32()? < extent {
        return None;
    }
    let count = input.count(16)?;
    let mut textures = Vec::with_capacity(count);
    for _ in 0..count {
        let color = match input.u8()? {
            0 => ColorSpace::Srgb,
            1 => ColorSpace::Linear,
            _ => return None,
        };
        let width = input.u32()?;
        let height = input.u32()?;
        if width == 0 || height == 0 || width > extent || height > extent {
            return None;
        }
        let source_format = format_from_code(input.u32()?)?;
        let mip_levels = input.u32()?;
        if mip_levels == 0 {
            return None;
        }
        let generate_mips = match input.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let levels = input.count(4)?;
        if levels == 0 {
            return None;
        }
        let mut data = Vec::with_capacity(levels);
        for _ in 0..levels {
            data.push(input.bytes()?.to_vec());
        }
        textures.push(PreparedTexture {
            key: super::work::texture_key(id, color),
            fingerprint,
            width,
            height,
            source_format,
            format: super::work::texture_format(source_format),
            data: Arc::from(data),
            mip_levels,
            generate_mips,
        });
    }
    input.finished().then_some(textures)
}

pub(super) fn encode_sound(sound: &Sound) -> Vec<u8> {
    let mut out = Payload::default();
    out.u32(sound.sample_rate());
    out.u8(match sound.channels() {
        Channels::Mono => 0,
        Channels::Stereo => 1,
    });
    out.u32(sound.samples().len() as u32);
    for sample in sound.samples() {
        out.f32(*sample);
    }
    out.bytes
}

pub(super) fn decode_sound(bytes: &[u8]) -> Option<Source> {
    let mut input = Input::new(bytes);
    let sample_rate = input.u32()?;
    let channels = match input.u8()? {
        0 => Channels::Mono,
        1 => Channels::Stereo,
        _ => return None,
    };
    let count = input.count(4)?;
    if count == 0 || sample_rate == 0 || count % channels.count() != 0 {
        return None;
    }
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        samples.push(input.f32()?);
    }
    if !input.finished() {
        return None;
    }
    Some(Source::decoded(Arc::new(Sound::new(
        sample_rate,
        channels,
        samples,
    ))))
}

pub(super) fn encode_panorama(extent: u32, panorama: &Panorama) -> Vec<u8> {
    let mut out = Payload::default();
    out.u32(extent);
    out.u32(panorama.width());
    out.u32(panorama.height());
    for texel in panorama.texels() {
        out.f32(texel.x);
        out.f32(texel.y);
        out.f32(texel.z);
    }
    out.bytes
}

pub(super) fn decode_panorama(bytes: &[u8], extent: u32) -> Option<Panorama> {
    let mut input = Input::new(bytes);
    if input.u32()? < extent {
        return None;
    }
    let width = input.u32()?;
    let height = input.u32()?;
    if width == 0 || height == 0 || width > extent || height > extent {
        return None;
    }
    let texels = u64::from(width).checked_mul(u64::from(height))?;
    let needed = texels.checked_mul(12)?;
    if needed > input.remaining() as u64 {
        return None;
    }
    let texels = texels as usize;
    let mut rgb = Vec::with_capacity(texels * 3);
    for _ in 0..texels {
        rgb.push(input.f32()?);
        rgb.push(input.f32()?);
        rgb.push(input.f32()?);
    }
    if !input.finished() {
        return None;
    }
    Some(Panorama::new(width, height, &rgb))
}

#[derive(Default)]
struct Payload {
    bytes: Vec<u8>,
}

impl Payload {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn bytes(&mut self, values: &[u8]) {
        self.u32(values.len() as u32);
        self.bytes.extend_from_slice(values);
    }
}

struct Input<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Input<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn finished(&self) -> bool {
        self.at == self.bytes.len()
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        if len > self.remaining() {
            return None;
        }
        let held = &self.bytes[self.at..self.at + len];
        self.at += len;
        Some(held)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.u32()?))
    }

    fn count(&mut self, unit: usize) -> Option<usize> {
        let count = self.u32()? as usize;
        (count <= self.remaining() / unit.max(1)).then_some(count)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.u32()? as usize;
        self.take(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::work::{PreparedTexture, texture_format, texture_key};

    fn texture(color: ColorSpace, width: u32, height: u32) -> PreparedTexture {
        let source_format = match color {
            ColorSpace::Srgb => PixelFormat::Rgba8 { srgb: true },
            ColorSpace::Linear => PixelFormat::Rgba8 { srgb: false },
        };
        let fill = match color {
            ColorSpace::Srgb => 1u8,
            ColorSpace::Linear => 2u8,
        };
        PreparedTexture {
            key: texture_key("pixel", color),
            fingerprint: Digest::of(b"image"),
            width,
            height,
            source_format,
            format: texture_format(source_format),
            data: Arc::from(vec![vec![fill; 4]; height as usize]),
            mip_levels: 1,
            generate_mips: false,
        }
    }

    #[test]
    fn pixel_format_codes_roundtrip_every_format() {
        let mut formats = vec![
            PixelFormat::Rgba8 { srgb: false },
            PixelFormat::Rgba8 { srgb: true },
            PixelFormat::Bc1 { srgb: false },
            PixelFormat::Bc1 { srgb: true },
            PixelFormat::Bc2 { srgb: false },
            PixelFormat::Bc2 { srgb: true },
            PixelFormat::Bc3 { srgb: false },
            PixelFormat::Bc3 { srgb: true },
            PixelFormat::Bc4 { signed: false },
            PixelFormat::Bc4 { signed: true },
            PixelFormat::Bc5 { signed: false },
            PixelFormat::Bc5 { signed: true },
            PixelFormat::Bc6h { signed: false },
            PixelFormat::Bc6h { signed: true },
            PixelFormat::Bc7 { srgb: false },
            PixelFormat::Bc7 { srgb: true },
        ];
        for block in AstcBlock::ALL {
            formats.push(PixelFormat::Astc { block, srgb: false });
            formats.push(PixelFormat::Astc { block, srgb: true });
        }
        let mut seen = Vec::new();
        for format in formats {
            let code = format_code(format);
            assert!(!seen.contains(&code), "{format:?} repeats the code {code}");
            seen.push(code);
            assert_eq!(format_from_code(code), Some(format));
        }
        assert_eq!(format_from_code(1_000_000), None);
    }

    #[test]
    fn image_cache_reuses_only_textures_that_keep_the_requested_extent() {
        let fingerprint = Digest::of(b"image");
        let textures = vec![
            texture(ColorSpace::Srgb, 4, 2),
            texture(ColorSpace::Linear, 4, 2),
        ];
        let bytes = encode_image(128, &textures);
        let decoded = decode_image(&bytes, "pixel", fingerprint, 64).unwrap();
        assert_eq!(decoded.len(), 2);
        for (held, source) in decoded.iter().zip(&textures) {
            assert_eq!(held.key, source.key);
            assert_eq!(held.fingerprint, fingerprint);
            assert_eq!(held.width, source.width);
            assert_eq!(held.height, source.height);
            assert_eq!(held.format, source.format);
            assert_eq!(held.data, source.data);
        }
        assert!(decode_image(&bytes, "pixel", fingerprint, 2).is_none());
        let small = encode_image(32, &textures);
        assert!(decode_image(&small, "pixel", fingerprint, 64).is_none());
        assert!(decode_image(&bytes[..bytes.len() - 1], "pixel", fingerprint, 64).is_none());
    }

    #[test]
    fn sound_cache_roundtrips_pcm_frames() {
        let sound = Sound::new(48_000, Channels::Stereo, vec![0.0, 0.25, -0.5, 1.0]);
        let bytes = encode_sound(&sound);
        let source = decode_sound(&bytes).unwrap();
        assert_eq!(source.sample_rate(), 48_000);
        assert_eq!(source.channels(), Channels::Stereo);
        assert_eq!(source.frame_count(), 2);
        let Source::Decoded(decoded) = source else {
            panic!("a cached sound decodes its frames");
        };
        assert_eq!(decoded.samples(), sound.samples());
        assert!(decode_sound(&bytes[..bytes.len() - 1]).is_none());
    }

    #[test]
    fn panorama_cache_roundtrips_texels_and_extent() {
        let rgb = [
            0.1f32, 0.2, 0.3, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0,
        ];
        let panorama = Panorama::new(2, 2, &rgb);
        let bytes = encode_panorama(64, &panorama);
        let decoded = decode_panorama(&bytes, 32).unwrap();
        assert_eq!(decoded.width(), 2);
        assert_eq!(decoded.height(), 2);
        assert_eq!(decoded.texels(), panorama.texels());
        assert!(decode_panorama(&bytes, 1).is_none());
        let small = encode_panorama(4, &panorama);
        assert!(decode_panorama(&small, 32).is_none());
    }
}

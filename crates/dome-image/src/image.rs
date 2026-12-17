use crate::limit::DecodeLimit;
use crate::pixel::PixelFormat;
use crate::space::{ColorSpace, Spaces};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::Arc;

pub(crate) const PNG_MAGIC: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
pub(crate) const JPEG_MAGIC: [u8; 2] = [0xFF, 0xD8];

pub struct Image {
    width: u32,
    height: u32,
    format: PixelFormat,
    levels: Arc<[Vec<u8>]>,
}

impl Image {
    pub(crate) fn from_rgba(width: u32, height: u32, color: ColorSpace, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            format: PixelFormat::Rgba8 {
                srgb: matches!(color, ColorSpace::Srgb),
            },
            levels: Arc::from(vec![rgba]),
        }
    }

    pub(crate) fn from_levels(
        width: u32,
        height: u32,
        format: PixelFormat,
        levels: Vec<Vec<u8>>,
    ) -> Self {
        assert!(
            !levels.is_empty(),
            "a texture of {width} by {height} texels holds no level",
        );
        Self {
            width,
            height,
            format,
            levels: Arc::from(levels),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn levels(&self) -> u32 {
        self.levels.len() as u32
    }

    pub fn level(&self, level: u32) -> &[u8] {
        assert!(level < self.levels(), "the image holds no level {level}");
        &self.levels[level as usize]
    }

    pub fn shared_levels(&self) -> Arc<[Vec<u8>]> {
        Arc::clone(&self.levels)
    }

    pub fn rgba(&self) -> &[u8] {
        assert!(
            matches!(self.format, PixelFormat::Rgba8 { .. }),
            "the {:?} image holds no eight bit RGBA texels",
            self.format,
        );
        self.level(0)
    }

    pub fn shared(&self) -> Arc<[u8]> {
        Arc::from(self.rgba())
    }
}

pub struct Images {
    srgb: Option<Image>,
    linear: Option<Image>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    pub format: Option<PixelFormat>,
}

impl Images {
    pub fn probe(
        bytes: &[u8],
        what: &str,
        limit: DecodeLimit,
        spaces: Spaces,
    ) -> Result<ImageInfo, String> {
        if bytes.starts_with(&crate::ktx2::KTX2_MAGIC) {
            return crate::ktx2::probe(bytes, what, limit, spaces);
        }
        if bytes.starts_with(&PNG_MAGIC) {
            return crate::png::probe(bytes, what, limit);
        }
        if bytes.starts_with(&JPEG_MAGIC) {
            return crate::jpeg::probe(bytes, what, limit);
        }
        if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return crate::webp::probe_reader(Cursor::new(bytes), what, limit);
        }
        Err(format!(
            "{what} holds neither a PNG, a JPEG, a WebP nor a KTX2 image"
        ))
    }

    pub fn streams(prefix: &[u8]) -> bool {
        prefix.starts_with(&PNG_MAGIC)
            || (prefix.len() >= 12 && &prefix[..4] == b"RIFF" && &prefix[8..12] == b"WEBP")
    }

    pub fn probe_reader<R: Read + Seek>(
        reader: &mut R,
        what: &str,
        limit: DecodeLimit,
    ) -> Result<ImageInfo, String> {
        let mut head = [0u8; 12];
        let mut read = 0usize;
        while read < head.len() {
            let held = reader
                .read(&mut head[read..])
                .map_err(|error| format!("{what} reads no header: {error}"))?;
            if held == 0 {
                break;
            }
            read += held;
        }
        let head = &head[..read];
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|error| format!("{what} seeks no header: {error}"))?;
        if head.starts_with(&PNG_MAGIC) {
            return crate::png::probe_reader(reader, what, limit);
        }
        if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
            return crate::webp::probe_reader(reader, what, limit);
        }
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .map_err(|error| format!("{what} reads no bytes: {error}"))?;
        Images::probe(&bytes, what, limit, Spaces::SRGB)
    }

    pub fn decode_reader<R: Read + Seek>(
        reader: &mut R,
        what: &str,
        limit: DecodeLimit,
        spaces: Spaces,
    ) -> Result<Images, String> {
        let mut head = [0u8; 12];
        let mut read = 0usize;
        while read < head.len() {
            let held = reader
                .read(&mut head[read..])
                .map_err(|error| format!("{what} reads no header: {error}"))?;
            if held == 0 {
                break;
            }
            read += held;
        }
        let head = &head[..read];
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|error| format!("{what} seeks no header: {error}"))?;
        if head.starts_with(&PNG_MAGIC) {
            return crate::png::read_reader(reader, what, limit, spaces);
        }
        if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
            return crate::webp::decode_reader(reader, what, limit, spaces);
        }
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .map_err(|error| format!("{what} reads no bytes: {error}"))?;
        Images::decode(&bytes, what, limit, spaces)
    }

    pub fn ktx2_levels(
        bytes: &[u8],
        what: &str,
        limit: DecodeLimit,
        spaces: Spaces,
        first: u32,
        count: u32,
    ) -> Result<Images, String> {
        crate::ktx2::read_range(bytes, what, limit, spaces, first, count)
    }
    pub fn decode(
        bytes: &[u8],
        what: &str,
        limit: DecodeLimit,
        spaces: Spaces,
    ) -> Result<Images, String> {
        if bytes.starts_with(&crate::ktx2::KTX2_MAGIC) {
            return crate::ktx2::read(bytes, what, limit, spaces);
        }
        if bytes.starts_with(&PNG_MAGIC) {
            return crate::png::read(bytes, what, limit, spaces);
        }
        if bytes.starts_with(&JPEG_MAGIC) {
            return crate::jpeg::decode(bytes, what, limit, spaces);
        }
        if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return crate::webp::decode_reader(Cursor::new(bytes), what, limit, spaces);
        }
        Err(format!(
            "{what} holds neither a PNG, a JPEG, a WebP nor a KTX2 image"
        ))
    }

    pub(crate) fn new() -> Self {
        Self {
            srgb: None,
            linear: None,
        }
    }

    pub(crate) fn insert(&mut self, color: ColorSpace, image: Image) {
        assert_eq!(
            image.format().color_space(),
            color,
            "a decoded image enters the color space its format holds",
        );
        let held = match color {
            ColorSpace::Srgb => &mut self.srgb,
            ColorSpace::Linear => &mut self.linear,
        };
        assert!(
            held.replace(image).is_none(),
            "a decode holds the {color:?} texels of an image once",
        );
    }

    pub fn take(&mut self, color: ColorSpace) -> Image {
        let held = match color {
            ColorSpace::Srgb => &mut self.srgb,
            ColorSpace::Linear => &mut self.linear,
        };
        held.take()
            .unwrap_or_else(|| panic!("a decode holds the {color:?} texels of an image"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::ColorSpace;

    fn decode(bytes: &[u8]) -> Result<Images, String> {
        Images::decode(bytes, "the picture", DecodeLimit::of(4096), Spaces::SRGB)
    }

    fn small_png() -> Vec<u8> {
        crate::png::encode(
            2,
            2,
            &[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ],
        )
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn png_roundtrip() {
        let mut images = decode(&small_png()).unwrap();
        let image = images.take(ColorSpace::Srgb);
        assert_eq!((image.width(), image.height()), (2, 2));
        assert_eq!(image.format(), PixelFormat::Rgba8 { srgb: true });
        assert_eq!(image.levels(), 1);
        assert_eq!(
            image.rgba(),
            [
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255
            ]
        );
    }

    #[test]
    fn truncated_png_fails() {
        let png = small_png();
        assert!(decode(&png[..png.len() / 2]).is_err());
        assert!(decode(&png[..PNG_MAGIC.len() + 2]).is_err());
        assert!(decode(&[]).is_err());
    }

    #[test]
    fn corrupted_png_chunk_fails() {
        let mut png = small_png();
        let at = png.windows(4).position(|window| window == b"IDAT").unwrap() + 6;
        png[at] ^= 0xFF;
        let error = decode(&png).err().unwrap();
        assert!(error.contains("checksum"), "{error}");
    }

    #[test]
    fn oversized_png_header_fails() {
        let mut png = small_png();
        png[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        png[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        let crc = crc32(&png[12..29]);
        png[29..33].copy_from_slice(&crc.to_be_bytes());
        let error = decode(&png).err().unwrap();
        assert!(error.contains("texels"), "{error}");
    }

    #[test]
    fn broken_jpeg_fails() {
        assert!(decode(&[0xFF, 0xD8]).is_err());
        let mut garbage = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        garbage.extend_from_slice(b"JFIF\0");
        garbage.extend_from_slice(&[0u8; 4]);
        assert!(decode(&garbage).is_err());
    }

    #[test]
    fn unknown_magic_fails() {
        let error = decode(b"not an image").err().unwrap();
        assert!(
            error.contains("neither a PNG, a JPEG, a WebP nor a KTX2"),
            "{error}"
        );
    }

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut signed = kind.to_vec();
        signed.extend_from_slice(data);
        out.extend_from_slice(&crc32(&signed).to_be_bytes());
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn craft(width: u32, color: u8, middle: &[(&[u8; 4], Vec<u8>)], scanline: &[u8]) -> Vec<u8> {
        let mut png = PNG_MAGIC.to_vec();
        let mut header = Vec::new();
        header.extend_from_slice(&width.to_be_bytes());
        header.extend_from_slice(&1u32.to_be_bytes());
        header.extend_from_slice(&[8, color, 0, 0, 0]);
        chunk(&mut png, b"IHDR", &header);
        for (kind, data) in middle {
            chunk(&mut png, kind, data);
        }
        chunk(&mut png, b"IDAT", &zlib(scanline));
        chunk(&mut png, b"IEND", &[]);
        png
    }

    #[test]
    fn palette_index_out_of_range_fails() {
        let png = craft(1, 3, &[(b"PLTE", vec![255, 0, 0])], &[0, 5]);
        let error = decode(&png).err().unwrap();
        assert!(error.contains("palette index 5"), "{error}");
        let mut images = decode(&craft(1, 3, &[(b"PLTE", vec![255, 0, 0])], &[0, 0])).unwrap();
        assert_eq!(images.take(ColorSpace::Srgb).rgba(), [255, 0, 0, 255]);
    }

    #[test]
    fn invalid_filter_byte_fails() {
        let png = craft(1, 6, &[], &[5, 10, 20, 30, 40]);
        let error = decode(&png).err().unwrap();
        assert!(error.contains("filter 5"), "{error}");
    }

    fn small_webp() -> Vec<u8> {
        let mut held = Vec::new();
        let encoder = image_webp::WebPEncoder::new(&mut held);
        encoder
            .encode(
                &[
                    255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 255, 255,
                ],
                2,
                2,
                image_webp::ColorType::Rgba8,
            )
            .unwrap();
        held
    }

    #[test]
    fn webp_roundtrip() {
        let mut images = decode(&small_webp()).unwrap();
        let image = images.take(ColorSpace::Srgb);
        assert_eq!((image.width(), image.height()), (2, 2));
        assert_eq!(
            image.rgba(),
            [
                255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 255, 255
            ]
        );
    }

    #[test]
    fn truncated_webp_fails() {
        let webp = small_webp();
        assert!(decode(&webp[..webp.len() / 2]).is_err());
        assert!(decode(b"RIFF\x04\x00\x00\x00WEBP").is_err());
    }

    #[test]
    fn oversized_webp_header_fails() {
        let mut webp = small_webp();
        let at = webp
            .windows(4)
            .position(|window| window == b"VP8L")
            .unwrap()
            + 9;
        let packed = u32::from_le_bytes(webp[at..at + 4].try_into().unwrap());
        let packed = (packed & 0x7) | (99_999 << 3) | (99_999 << 17);
        webp[at..at + 4].copy_from_slice(&packed.to_le_bytes());
        let error = decode(&webp).err().unwrap();
        assert!(error.contains("texels"), "{error}");
    }

    #[test]
    fn corrupt_zlib_stream_fails() {
        let mut png = PNG_MAGIC.to_vec();
        let mut header = Vec::new();
        header.extend_from_slice(&1u32.to_be_bytes());
        header.extend_from_slice(&1u32.to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(&mut png, b"IHDR", &header);
        chunk(&mut png, b"IDAT", &[0xFFu8; 16]);
        chunk(&mut png, b"IEND", &[]);
        assert!(decode(&png).is_err());
    }

    struct Drip<R> {
        inner: R,
        step: usize,
    }

    impl<R: Read> Read for Drip<R> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let take = out.len().min(self.step);
            self.inner.read(&mut out[..take])
        }
    }

    impl<R: Seek> Seek for Drip<R> {
        fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(position)
        }
    }

    #[test]
    fn streaming_decoders_match_whole_byte_decodes_png_and_webp() {
        for (bytes, expected) in [
            (
                small_png(),
                vec![
                    255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
                ],
            ),
            (
                small_webp(),
                vec![
                    255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 255, 255,
                ],
            ),
        ] {
            let mut reader = Drip {
                inner: Cursor::new(&bytes),
                step: 3,
            };
            let info =
                Images::probe_reader(&mut reader, "the streaming picture", DecodeLimit::of(4096))
                    .expect("the streaming header probes");
            assert_eq!((info.width, info.height), (2, 2));
            let mut images = Images::decode_reader(
                &mut reader,
                "the streaming picture",
                DecodeLimit::of(4096),
                Spaces::SRGB,
            )
            .expect("the streaming picture decodes");
            assert_eq!(images.take(ColorSpace::Srgb).rgba(), expected);
        }
    }
}

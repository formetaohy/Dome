use crate::limit::DecodeLimit;
use crate::space::{ColorSpace, Spaces};
use std::sync::Arc;

pub(crate) const PNG_MAGIC: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
pub(crate) const JPEG_MAGIC: [u8; 2] = [0xFF, 0xD8];

pub struct Image {
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
}

impl Image {
    pub(crate) fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba: Arc::from(rgba),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    pub fn shared(&self) -> Arc<[u8]> {
        Arc::clone(&self.rgba)
    }
}

pub struct Images {
    srgb: Option<Image>,
    linear: Option<Image>,
}

impl Images {
    pub fn decode(
        bytes: &[u8],
        what: &str,
        limit: DecodeLimit,
        spaces: Spaces,
    ) -> Result<Images, String> {
        if bytes.starts_with(&PNG_MAGIC) {
            return crate::png::read(bytes, what, limit, spaces);
        }
        if bytes.starts_with(&JPEG_MAGIC) {
            return crate::jpeg::decode(bytes, what, limit, spaces);
        }
        Err(format!("{what} holds neither a PNG nor a JPEG image"))
    }

    pub(crate) fn new() -> Self {
        Self {
            srgb: None,
            linear: None,
        }
    }

    pub(crate) fn insert(&mut self, color: ColorSpace, image: Image) {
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
        assert!(error.contains("neither a PNG nor a JPEG"), "{error}");
    }
}

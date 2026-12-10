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

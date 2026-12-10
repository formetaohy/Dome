use dome_image::DecodeLimit;
use std::sync::Arc;

pub struct Image {
    identity: u64,
    bytes: Arc<[u8]>,
}

impl Image {
    pub(crate) fn new(identity: u64, bytes: Arc<[u8]>) -> Self {
        Self { identity, bytes }
    }

    pub fn identity(&self) -> u64 {
        self.identity
    }

    pub fn decode(&self, what: &str, limit: DecodeLimit) -> Result<dome_image::Image, String> {
        dome_image::Image::decode(&self.bytes, what, limit)
    }
}

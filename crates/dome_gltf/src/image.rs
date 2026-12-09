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

    pub fn measure(&self, what: &str) -> Result<(u32, u32), String> {
        dome_image::Image::measure(&self.bytes, what)
    }

    pub fn decode(&self, what: &str) -> Result<dome_image::Image, String> {
        dome_image::Image::decode(&self.bytes, what)
    }
}

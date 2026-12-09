use std::borrow::Cow;
use std::fs;
use std::path::Path;

pub trait Blobs {
    fn read(&self, path: &Path) -> Result<Cow<'_, [u8]>, String>;
}

pub struct Files;

impl Blobs for Files {
    fn read(&self, path: &Path) -> Result<Cow<'_, [u8]>, String> {
        fs::read(path)
            .map(Cow::Owned)
            .map_err(|error| error.to_string())
    }
}

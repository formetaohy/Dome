mod chunk;
mod encode;
mod expand;
mod header;
mod pass;
mod stream;

use crate::image::{ImageInfo, Images};
use crate::limit::DecodeLimit;
use crate::space::Spaces;
use std::io::Read;

pub use encode::encode;

pub(crate) fn probe_reader<R: Read>(
    reader: R,
    what: &str,
    limit: DecodeLimit,
) -> Result<ImageInfo, String> {
    stream::probe_reader(reader, what, limit)
}

pub(crate) fn read_reader<R: Read>(
    reader: R,
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    stream::decode_reader(reader, what, limit, spaces)
}

pub(crate) fn read(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    stream::decode_reader(std::io::Cursor::new(bytes), what, limit, spaces)
}

pub(crate) fn probe(bytes: &[u8], what: &str, limit: DecodeLimit) -> Result<ImageInfo, String> {
    stream::probe_reader(std::io::Cursor::new(bytes), what, limit)
}

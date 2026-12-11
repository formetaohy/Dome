const ZLIB_HEADER: u64 = 2;
const ZLIB_TRAILER: u64 = 4;
const DEFLATE_RATIO: u64 = 1032;

pub(crate) fn reachable(held: usize, expected: u64, what: &str) -> Result<(), String> {
    let least = expected.div_ceil(DEFLATE_RATIO) + ZLIB_HEADER + ZLIB_TRAILER;
    if (held as u64) < least {
        return Err(format!(
            "{what} holds {held} image data bytes where its scanlines need at least {least}",
        ));
    }
    Ok(())
}

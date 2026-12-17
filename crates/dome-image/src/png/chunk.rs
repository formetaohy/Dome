pub(crate) fn name(kind: [u8; 4]) -> String {
    String::from_utf8_lossy(&kind).into_owned()
}

pub(crate) fn palette(data: &[u8], what: &str) -> Result<Vec<[u8; 3]>, String> {
    if data.is_empty() || !data.len().is_multiple_of(3) || data.len() > 256 * 3 {
        return Err(format!("{what} holds a palette of {} bytes", data.len()));
    }
    Ok(data.as_chunks::<3>().0.to_vec())
}

pub(crate) fn crc_start() -> u32 {
    u32::MAX
}

pub(crate) fn crc_update(crc: u32, bytes: &[u8]) -> u32 {
    let mut crc = crc;
    for byte in bytes {
        let index = ((crc ^ u32::from(*byte)) & 0xff) as usize;
        crc = CRC[index] ^ (crc >> 8);
    }
    crc
}

pub(crate) fn crc_finish(crc: u32) -> u32 {
    crc ^ u32::MAX
}

const CRC: [u32; 256] = table();

const fn table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 {
                EDGE ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}

const EDGE: u32 = 0xedb8_8320;

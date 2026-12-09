mod chunk;
mod encode;
mod expand;
mod header;
mod inflate;
mod pass;

pub use encode::encode;

pub struct Image {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: std::sync::Arc<[u8]>,
}

const PNG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const JPEG: [u8; 2] = [0xFF, 0xD8];

impl Image {
    pub fn decode(bytes: &[u8], what: &str) -> Result<Self, String> {
        if bytes.starts_with(&PNG) {
            return Self::read(bytes, what);
        }
        if bytes.starts_with(&JPEG) {
            return crate::jpeg::decode(bytes, what);
        }
        Err(format!("{what} holds neither a PNG nor a JPEG image"))
    }

    pub fn measure(bytes: &[u8], what: &str) -> Result<(u32, u32), String> {
        if bytes.starts_with(&PNG) {
            return measure(bytes, what);
        }
        if bytes.starts_with(&JPEG) {
            return crate::jpeg::measure(bytes, what);
        }
        Err(format!("{what} holds neither a PNG nor a JPEG image"))
    }

    pub(crate) fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba: std::sync::Arc::from(rgba),
        }
    }

    pub(crate) fn read(bytes: &[u8], what: &str) -> Result<Self, String> {
        if !bytes.starts_with(&PNG) {
            return Err(format!("{what} holds no portably networked graphic"));
        }
        let mut header = None;
        let mut palette = None;
        let mut transparency = None;
        let mut data = Vec::new();
        let mut sealed = false;
        let mut ended = false;
        for chunk in chunk::read(&bytes[PNG.len()..], what)? {
            if ended {
                return Err(format!("{what} holds a chunk after its end"));
            }
            if chunk.kind != *b"IDAT" && !data.is_empty() {
                sealed = true;
            }
            match &chunk.kind {
                b"IHDR" => {
                    if header.is_some() || palette.is_some() || transparency.is_some() || sealed {
                        return Err(format!("{what} holds a header after another chunk"));
                    }
                    header = Some(header::parse(chunk.data, what)?);
                }
                b"PLTE" => {
                    let Some(header) = &header else {
                        return Err(format!("{what} holds a palette before its header"));
                    };
                    if palette.is_some() || sealed {
                        return Err(format!("{what} holds a palette after its image data"));
                    }
                    if !matches!(header.color, header::Color::Rgb | header::Color::Palette) {
                        return Err(format!(
                            "{what} holds a palette of colour type {:?}",
                            header.color,
                        ));
                    }
                    palette = Some(chunk::palette(chunk.data, what)?);
                }
                b"tRNS" => {
                    let Some(header) = &header else {
                        return Err(format!("{what} holds a transparency before its header"));
                    };
                    if transparency.is_some() || sealed {
                        return Err(format!("{what} holds a transparency after its image data"));
                    }
                    if header.color == header::Color::Palette && palette.is_none() {
                        return Err(format!("{what} holds a transparency before its palette"));
                    }
                    transparency = Some(chunk.data.to_vec());
                }
                b"IDAT" => {
                    if header.is_none() {
                        return Err(format!("{what} holds image data before its header"));
                    }
                    if sealed {
                        return Err(format!(
                            "{what} holds an image data run that another chunk breaks"
                        ));
                    }
                    data.extend_from_slice(chunk.data);
                }
                b"IEND" => {
                    if !chunk.data.is_empty() {
                        return Err(format!("{what} holds a sized end chunk"));
                    }
                    ended = true;
                }
                kind if kind[0].is_ascii_uppercase() => {
                    return Err(format!(
                        "{what} holds the unknown critical chunk {}",
                        chunk::name(*kind),
                    ));
                }
                _ => {}
            }
        }
        let header = header.ok_or_else(|| format!("{what} holds no header"))?;
        let texels = crate::limit::DecodeLimit::DEFAULT.guard(header.width, header.height, what)?;
        let layout = pass::layout(&header);
        let raw_bytes = layout.raw_bytes();
        inflate::reachable(&data, raw_bytes, what)?;
        let mut raw = inflate::inflate(&data, raw_bytes, what)?;
        let rgba = expand::expand(
            &header,
            palette,
            transparency,
            &mut raw,
            &layout,
            texels,
            what,
        )?;
        Ok(Self {
            width: header.width,
            height: header.height,
            rgba: std::sync::Arc::from(rgba),
        })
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

    pub fn shared(&self) -> std::sync::Arc<[u8]> {
        std::sync::Arc::clone(&self.rgba)
    }
}

pub fn measure(bytes: &[u8], what: &str) -> Result<(u32, u32), String> {
    if !bytes.starts_with(&PNG) {
        return Err(format!("{what} holds no portably networked graphic"));
    }
    let body = &bytes[PNG.len()..];
    if body.len() < 8 {
        return Err(format!("{what} ends inside a chunk header"));
    }
    let length = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
    if &body[4..8] != b"IHDR" {
        return Err(format!("{what} holds no header"));
    }
    let end = length
        .checked_add(8)
        .filter(|end| *end <= body.len())
        .ok_or_else(|| format!("{what} ends inside its header chunk"))?;
    let header = header::parse(&body[8..end], what)?;
    Ok((header.width, header.height))
}

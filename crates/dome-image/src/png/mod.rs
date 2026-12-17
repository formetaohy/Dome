mod chain;
mod chunk;
mod encode;
mod expand;
mod header;
mod inflate;
mod pass;
mod stream;

use crate::image::{Images, PNG_MAGIC};
use crate::limit::DecodeLimit;
use crate::space::Spaces;

pub use encode::encode;

pub(crate) fn read(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    let parsed = parse(bytes, what, limit)?;
    stream::decode(
        &parsed.header,
        &parsed.key,
        &parsed.layout,
        &parsed.data,
        limit,
        spaces,
        what,
    )
}

pub(crate) fn probe(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
) -> Result<crate::image::ImageInfo, String> {
    let parsed = parse(bytes, what, limit)?;
    Ok(crate::image::ImageInfo {
        width: parsed.header.width,
        height: parsed.header.height,
        levels: 1,
        format: None,
    })
}

struct Parsed<'a> {
    header: header::Header,
    key: expand::Key,
    layout: pass::Layout,
    data: Vec<&'a [u8]>,
}

fn parse<'a>(bytes: &'a [u8], what: &str, limit: DecodeLimit) -> Result<Parsed<'a>, String> {
    if !bytes.starts_with(&PNG_MAGIC) {
        return Err(format!("{what} holds no portably networked graphic"));
    }
    let mut header = None;
    let mut palette = None;
    let mut transparency = None;
    let mut data: Vec<&[u8]> = Vec::new();
    let mut begun = false;
    let mut ended = false;
    for chunk in chunk::read(&bytes[PNG_MAGIC.len()..], what)? {
        if ended {
            return Err(format!("{what} holds a chunk after its end"));
        }
        let sealed = begun && chunk.kind != *b"IDAT";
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
                if !matches!(
                    header.color,
                    header::Color::Rgb | header::Color::Rgba | header::Color::Palette
                ) {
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
                begun = true;
                data.push(chunk.data);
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
    limit.span(header.width, header.height, what)?;
    let layout = pass::layout(&header, what)?;
    let key = expand::key(&header, palette, transparency, what)?;
    Ok(Parsed {
        header,
        key,
        layout,
        data,
    })
}

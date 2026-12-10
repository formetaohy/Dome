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
use crate::reduce::Group;
use crate::space::Spaces;

pub use encode::encode;

use chain::Chained;

const RESIDENT_BYTES: u64 = 4;

pub(crate) fn read(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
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
    let layout = pass::layout(&header);
    let key = expand::key(&header, palette, transparency, what)?;
    let mut group = Group::new(limit, header.width, header.height, spaces, what);
    if header.interlaced {
        limit.plane(
            header.width,
            header.height,
            RESIDENT_BYTES + layout.bpp as u64,
            what,
        )?;
        let texels = (u64::from(header.width) * u64::from(header.height)) as usize;
        inflate::reachable(Chained::len(&data), layout.raw_bytes(), what)?;
        let mut raw = inflate::inflate(Chained::of(&data), layout.raw_bytes(), what)?;
        let rgba = expand::expand(&header, &key, &mut raw, &layout, texels, what)?;
        let width = header.width as usize;
        for row in 0..header.height {
            let at = row as usize * width * 4;
            group.push(row, rgba[at..at + width * 4].as_chunks::<4>().0);
        }
    } else {
        stream::rows(&header, &key, &layout, &data, &mut group, limit, what)?;
    }
    Ok(group.finish())
}

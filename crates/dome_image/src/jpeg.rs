use crate::image::{Images, JPEG_MAGIC};
use crate::limit::DecodeLimit;
use crate::reduce::Group;
use crate::space::Spaces;
use jpeg_decoder::PixelFormat;
use std::io::Cursor;

const GREY_BYTES: u64 = 1;
const COLOUR_BYTES: u64 = 3;

pub(crate) fn decode(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    if !bytes.starts_with(&JPEG_MAGIC) {
        return Err(format!("{what} holds no jointly photographed expert group"));
    }
    let (mut decoder, info) = header(bytes, what)?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    limit.span(width, height, what)?;
    let plane = match info.pixel_format {
        PixelFormat::L8 => GREY_BYTES,
        PixelFormat::RGB24 => COLOUR_BYTES,
        other => return Err(format!("{what} holds a JPEG of the {other:?} layout")),
    };
    limit.plane(width, height, plane, what)?;
    let pixels = decoder
        .decode()
        .map_err(|error| format!("{what} decodes no JPEG image: {error}"))?;
    let texels = u64::from(width) * u64::from(height);
    if pixels.len() as u64 != texels * plane {
        return Err(format!("{what} holds a JPEG of another size"));
    }
    let mut group = Group::new(limit, width, height, spaces, what);
    let mut row = vec![[0u8; 4]; width as usize];
    for y in 0..height as usize {
        let at = y * width as usize;
        match info.pixel_format {
            PixelFormat::L8 => {
                for (texel, value) in row.iter_mut().zip(&pixels[at..at + width as usize]) {
                    *texel = [*value, *value, *value, 255];
                }
            }
            _ => {
                for (texel, held) in row
                    .iter_mut()
                    .zip(pixels[at * 3..(at + width as usize) * 3].as_chunks::<3>().0)
                {
                    *texel = [held[0], held[1], held[2], 255];
                }
            }
        }
        group.push(y as u32, &row);
    }
    Ok(group.finish())
}

type Header<'a> = (
    jpeg_decoder::Decoder<Cursor<&'a [u8]>>,
    jpeg_decoder::ImageInfo,
);

fn header<'a>(bytes: &'a [u8], what: &str) -> Result<Header<'a>, String> {
    let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    decoder
        .read_info()
        .map_err(|error| format!("{what} decodes no JPEG image: {error}"))?;
    let info = decoder
        .info()
        .ok_or_else(|| format!("{what} holds no JPEG header"))?;
    Ok((decoder, info))
}

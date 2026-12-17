use crate::image::{ImageInfo, Images};
use crate::limit::DecodeLimit;
use crate::reduce::Group;
use crate::space::Spaces;
use image_webp::WebPDecoder;
use std::io::{BufReader, Read, Seek};

const RESIDENT_BYTES: u64 = 4;

struct Opened<R> {
    decoder: WebPDecoder<BufReader<R>>,
    width: u32,
    height: u32,
    plane: u64,
}

fn open<R: Read + Seek>(reader: R, what: &str, limit: DecodeLimit) -> Result<Opened<R>, String> {
    let mut decoder = WebPDecoder::new(BufReader::new(reader))
        .map_err(|error| format!("{what} decodes no WebP image: {error}"))?;
    decoder.set_memory_limit(limit.bytes() as usize);
    let (width, height) = decoder.dimensions();
    limit.span(width, height, what)?;
    let plane: u64 = if decoder.has_alpha() { 4 } else { 3 };
    limit.plane(width, height, plane, what)?;
    Ok(Opened {
        decoder,
        width,
        height,
        plane,
    })
}

pub(crate) fn probe_reader<R: Read + Seek>(
    reader: R,
    what: &str,
    limit: DecodeLimit,
) -> Result<ImageInfo, String> {
    let opened = open(reader, what, limit)?;
    Ok(ImageInfo {
        width: opened.width,
        height: opened.height,
        levels: 1,
        format: None,
    })
}

pub(crate) fn decode_reader<R: Read + Seek>(
    reader: R,
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    let Opened {
        mut decoder,
        width,
        height,
        plane,
    } = open(reader, what, limit)?;
    let size = decoder
        .output_buffer_size()
        .ok_or_else(|| format!("{what} holds a WebP image of unspanable size"))?;
    let expected = (u64::from(width) * u64::from(height) * plane) as usize;
    if size != expected {
        return Err(format!("{what} holds a WebP image of another size"));
    }
    let (resident_width, resident_height) =
        limit.resident(width, height, spaces.count(), RESIDENT_BYTES);
    let mut pixels = vec![0u8; size];
    decoder
        .read_image(&mut pixels)
        .map_err(|error| format!("{what} decodes no WebP image: {error}"))?;
    let mut group = Group::new(width, height, resident_width, resident_height, spaces, what);
    let stride = width as usize * plane as usize;
    let mut row = vec![[0u8; 4]; width as usize];
    for y in 0..height as usize {
        let line = &pixels[y * stride..(y + 1) * stride];
        if plane == 4 {
            for (texel, held) in row.iter_mut().zip(line.as_chunks::<4>().0) {
                *texel = *held;
            }
        } else {
            for (texel, held) in row.iter_mut().zip(line.as_chunks::<3>().0) {
                *texel = [held[0], held[1], held[2], 255];
            }
        }
        group.push(y as u32, &row);
    }
    Ok(group.finish())
}

use crate::image::Images;
use crate::limit::DecodeLimit;
use crate::png::chain::Chained;
use crate::png::expand::{self, Key};
use crate::png::header::Header;
use crate::png::inflate;
use crate::png::pass::{Layout, Pass, unfilter_row};
use crate::reduce::{Group, SCATTER_TEXEL_BYTES, Scatter};
use crate::space::Spaces;
use flate2::read::ZlibDecoder;
use std::io::Read;
use std::mem::size_of;

const RESIDENT_BYTES: u64 = 4;

pub(crate) fn decode(
    header: &Header,
    key: &Key,
    layout: &Layout,
    data: &[&[u8]],
    limit: DecodeLimit,
    spaces: Spaces,
    what: &str,
) -> Result<Images, String> {
    limit.line(
        header.width,
        (2 * layout.bpp + size_of::<[u8; 4]>()) as u64,
        what,
    )?;
    inflate::reachable(Chained::len(data), layout.raw_bytes, what)?;
    let mut decoder = ZlibDecoder::new(Chained::of(data));
    if header.interlaced {
        let resident = limit.resident(header.width, header.height, spaces.count(), RESIDENT_BYTES);
        let (width, height) = if resident == (header.width, header.height) {
            resident
        } else {
            limit.resident(
                header.width,
                header.height,
                spaces.count(),
                SCATTER_TEXEL_BYTES,
            )
        };
        let mut scatter = Scatter::new(header.width, header.height, width, height, spaces, what);
        pump(
            header,
            key,
            layout,
            &mut decoder,
            what,
            &mut |pass, row, texels| {
                let y = pass.y0 + row as u32 * pass.dy;
                for (column, texel) in texels.iter().enumerate() {
                    let x = pass.x0 + column as u32 * pass.dx;
                    scatter.texel(x, y, *texel);
                }
            },
        )?;
        Ok(scatter.finish())
    } else {
        let (width, height) =
            limit.resident(header.width, header.height, spaces.count(), RESIDENT_BYTES);
        let mut group = Group::new(header.width, header.height, width, height, spaces, what);
        pump(
            header,
            key,
            layout,
            &mut decoder,
            what,
            &mut |_, row, texels| {
                group.push(row as u32, texels);
            },
        )?;
        Ok(group.finish())
    }
}

fn pump(
    header: &Header,
    key: &Key,
    layout: &Layout,
    decoder: &mut ZlibDecoder<Chained<'_>>,
    what: &str,
    each: &mut impl FnMut(&Pass, usize, &[[u8; 4]]),
) -> Result<(), String> {
    for pass in &layout.passes {
        let mut line = vec![0u8; pass.row_bytes];
        let mut previous = vec![0u8; pass.row_bytes];
        let mut texels = vec![[0u8; 4]; pass.width];
        for row in 0..pass.height {
            let mut filter = [0u8; 1];
            decoder.read_exact(&mut filter).map_err(|error| {
                format!("{what} lifts no filter byte of its row {row}: {error}")
            })?;
            decoder.read_exact(&mut line).map_err(|error| {
                format!("{what} inflates no row {row} of its scanlines: {error}")
            })?;
            unfilter_row(&mut line, Some(&previous), filter[0], layout.bpp, what)?;
            expand::row(header, key, &line, &mut texels, what)?;
            each(pass, row, &texels);
            std::mem::swap(&mut previous, &mut line);
        }
    }
    let mut beyond = [0u8; 1];
    if decoder
        .read(&mut beyond)
        .map_err(|error| format!("{what} inflates past its scanlines: {error}"))?
        > 0
    {
        return Err(format!(
            "{what} holds image data beyond its {} rows of scanlines",
            layout.passes.iter().map(|pass| pass.height).sum::<usize>(),
        ));
    }
    Ok(())
}

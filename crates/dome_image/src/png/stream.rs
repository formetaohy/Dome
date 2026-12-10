use crate::limit::DecodeLimit;
use crate::png::chain::Chained;
use crate::png::expand::{self, Key};
use crate::png::header::Header;
use crate::png::inflate;
use crate::png::pass::{Layout, unfilter_row};
use crate::reduce::Group;
use flate2::read::ZlibDecoder;
use std::io::Read;
use std::mem::size_of;

pub(crate) fn rows(
    header: &Header,
    key: &Key,
    layout: &Layout,
    data: &[&[u8]],
    group: &mut Group,
    limit: DecodeLimit,
    what: &str,
) -> Result<(), String> {
    let pass = layout
        .passes
        .first()
        .filter(|_| layout.passes.len() == 1)
        .expect("a streamed graphic holds one pass of scanlines");
    limit.line(
        pass.width as u32,
        (2 * layout.bpp + size_of::<[u8; 4]>()) as u64,
        what,
    )?;
    inflate::reachable(Chained::len(data), layout.raw_bytes(), what)?;
    let mut decoder = ZlibDecoder::new(Chained::of(data));
    let mut line = vec![0u8; pass.row_bytes];
    let mut previous = vec![0u8; pass.row_bytes];
    let mut filter = [0u8; 1];
    let mut texels = vec![[0u8; 4]; pass.width];
    for row in 0..pass.height {
        decoder
            .read_exact(&mut filter)
            .map_err(|error| format!("{what} lifts no filter byte of its row {row}: {error}"))?;
        decoder
            .read_exact(&mut line)
            .map_err(|error| format!("{what} inflates no row {row} of its scanlines: {error}"))?;
        unfilter_row(&mut line, Some(&previous), filter[0], layout.bpp, what)?;
        expand::row(header, key, &line, &mut texels, what)?;
        group.push(row as u32, &texels);
        std::mem::swap(&mut previous, &mut line);
    }
    let mut beyond = [0u8; 1];
    if decoder
        .read(&mut beyond)
        .map_err(|error| format!("{what} inflates past its scanlines: {error}"))?
        > 0
    {
        return Err(format!(
            "{what} holds image data beyond its {} rows of scanlines",
            pass.height,
        ));
    }
    Ok(())
}

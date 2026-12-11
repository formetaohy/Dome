use crate::png::header::Header;

pub(crate) struct Pass {
    pub(crate) x0: u32,
    pub(crate) y0: u32,
    pub(crate) dx: u32,
    pub(crate) dy: u32,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) row_bytes: usize,
}

pub(crate) struct Layout {
    pub(crate) passes: Vec<Pass>,
    pub(crate) bpp: usize,
    pub(crate) raw_bytes: u64,
}

const ADAM7: [(u32, u32, u32, u32); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

pub(crate) fn layout(header: &Header, what: &str) -> Result<Layout, String> {
    let channels = header.color.channels();
    let bpp = channels * usize::from(header.depth) / 8;
    let bpp = bpp.max(1);
    let pass = |x0, y0, dx, dy| -> Result<Pass, String> {
        let width = extent(header.width, x0, dx);
        let height = extent(header.height, y0, dy);
        let bits = u64::try_from(width)
            .map_err(|_| format!("{what} holds a scanline no row can span"))?
            * u64::try_from(channels)
                .map_err(|_| format!("{what} holds a scanline no row can span"))?
            * u64::from(header.depth);
        let row_bytes = usize::try_from(bits.div_ceil(8))
            .map_err(|_| format!("{what} holds a scanline no row can span"))?;
        Ok(Pass {
            x0,
            y0,
            dx,
            dy,
            width,
            height,
            row_bytes,
        })
    };
    let passes = if header.interlaced {
        let all = ADAM7
            .iter()
            .map(|(x0, y0, dx, dy)| pass(*x0, *y0, *dx, *dy))
            .collect::<Result<Vec<_>, _>>()?;
        all.into_iter()
            .filter(|pass| pass.width > 0 && pass.height > 0)
            .collect()
    } else {
        vec![pass(0, 0, 1, 1)?]
    };
    let mut raw_bytes: u64 = 0;
    for pass in &passes {
        let span = (pass.height as u64).checked_mul(pass.row_bytes as u64 + 1);
        let span = span.and_then(|span| raw_bytes.checked_add(span));
        let Some(span) = span else {
            return Err(format!(
                "{what} holds more scanline bytes than a picture can span"
            ));
        };
        raw_bytes = span;
    }
    Ok(Layout {
        passes,
        bpp,
        raw_bytes,
    })
}

fn extent(size: u32, start: u32, step: u32) -> usize {
    if size <= start {
        return 0;
    }
    ((size - start) as usize).div_ceil(step as usize)
}

pub(crate) fn unfilter_row(
    row: &mut [u8],
    previous: Option<&[u8]>,
    filter: u8,
    bpp: usize,
    what: &str,
) -> Result<(), String> {
    match filter {
        0 => {}
        1 => {
            for at in bpp..row.len() {
                row[at] = row[at].wrapping_add(row[at - bpp]);
            }
        }
        2 => {
            if let Some(previous) = previous {
                for at in 0..row.len() {
                    row[at] = row[at].wrapping_add(previous[at]);
                }
            }
        }
        3 => {
            for at in 0..row.len() {
                let left = if at >= bpp { row[at - bpp] } else { 0 };
                let above = previous.map_or(0, |previous| previous[at]);
                row[at] = row[at].wrapping_add(((u16::from(left) + u16::from(above)) / 2) as u8);
            }
        }
        4 => {
            for at in 0..row.len() {
                let left = if at >= bpp { row[at - bpp] } else { 0 };
                let above = previous.map_or(0, |previous| previous[at]);
                let corner = if at >= bpp {
                    previous.map_or(0, |previous| previous[at - bpp])
                } else {
                    0
                };
                row[at] = row[at].wrapping_add(paeth(left, above, corner));
            }
        }
        other => return Err(format!("{what} holds filter {other}")),
    }
    Ok(())
}

fn paeth(left: u8, above: u8, corner: u8) -> u8 {
    let estimate = i32::from(left) + i32::from(above) - i32::from(corner);
    let left_gap = (estimate - i32::from(left)).abs();
    let above_gap = (estimate - i32::from(above)).abs();
    let corner_gap = (estimate - i32::from(corner)).abs();
    if left_gap <= above_gap && left_gap <= corner_gap {
        left
    } else if above_gap <= corner_gap {
        above
    } else {
        corner
    }
}

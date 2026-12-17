use crate::image::{ImageInfo, Images, PNG_MAGIC};
use crate::limit::DecodeLimit;
use crate::png::chunk::{crc_finish, crc_start, crc_update, name, palette};
use crate::png::expand::{self, Key};
use crate::png::header::{Color, Header};
use crate::png::pass::{Layout, Pass, unfilter_row};
use crate::reduce::{Group, SCATTER_TEXEL_BYTES, Scatter};
use crate::space::Spaces;
use flate2::write::ZlibDecoder;
use std::io::{self, Read, Write};
use std::mem::size_of;

const RESIDENT_BYTES: u64 = 4;
const BLOCK_BYTES: usize = 64 << 10;
const META_LIMIT: usize = 1 << 20;

struct ChunkHeader {
    kind: [u8; 4],
    len: usize,
}

fn read_exact<R: Read>(
    reader: &mut R,
    out: &mut [u8],
    what: &str,
    part: &str,
) -> Result<(), String> {
    reader
        .read_exact(out)
        .map_err(|error| format!("{what} reads no {part}: {error}"))
}

fn read_chunk_header<R: Read>(reader: &mut R, what: &str) -> Result<ChunkHeader, String> {
    let mut head = [0u8; 8];
    read_exact(reader, &mut head, what, "chunk header")?;
    let len = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
    let kind: [u8; 4] = head[4..8].try_into().unwrap();
    if !kind.iter().all(u8::is_ascii_alphabetic) {
        return Err(format!("{what} holds chunk {} of no letters", name(kind)));
    }
    Ok(ChunkHeader { kind, len })
}

fn read_chunk_body<R: Read>(
    reader: &mut R,
    header: &ChunkHeader,
    what: &str,
) -> Result<Vec<u8>, String> {
    if header.len > META_LIMIT {
        return Err(format!(
            "{what} holds chunk {} of {} bytes",
            name(header.kind),
            header.len,
        ));
    }
    let mut data = vec![0u8; header.len];
    read_exact(reader, &mut data, what, "chunk data")?;
    let mut crc = crc_update(crc_start(), &header.kind);
    crc = crc_update(crc, &data);
    let mut tail = [0u8; 4];
    read_exact(reader, &mut tail, what, "chunk checksum")?;
    if crc_finish(crc) != u32::from_be_bytes(tail) {
        return Err(format!(
            "{what} holds chunk {} of mismatched checksum",
            name(header.kind),
        ));
    }
    Ok(data)
}

fn skip_chunk_body<R: Read>(
    reader: &mut R,
    header: &ChunkHeader,
    what: &str,
) -> Result<(), String> {
    let mut crc = crc_update(crc_start(), &header.kind);
    let mut remaining = header.len;
    let mut block = [0u8; BLOCK_BYTES];
    while remaining > 0 {
        let take = remaining.min(block.len());
        read_exact(reader, &mut block[..take], what, "chunk data")?;
        crc = crc_update(crc, &block[..take]);
        remaining -= take;
    }
    let mut tail = [0u8; 4];
    read_exact(reader, &mut tail, what, "chunk checksum")?;
    if crc_finish(crc) != u32::from_be_bytes(tail) {
        return Err(format!(
            "{what} holds chunk {} of mismatched checksum",
            name(header.kind),
        ));
    }
    Ok(())
}

fn ensure_eof<R: Read>(reader: &mut R, what: &str) -> Result<(), String> {
    let mut beyond = [0u8; 1];
    if reader
        .read(&mut beyond)
        .map_err(|error| format!("{what} reads past its end: {error}"))?
        > 0
    {
        return Err(format!("{what} holds bytes past its end chunk"));
    }
    Ok(())
}

pub(crate) fn probe_reader<R: Read>(
    mut reader: R,
    what: &str,
    limit: DecodeLimit,
) -> Result<ImageInfo, String> {
    let mut magic = [0u8; 8];
    read_exact(&mut reader, &mut magic, what, "magic")?;
    if magic != PNG_MAGIC {
        return Err(format!("{what} holds no portably networked graphic"));
    }
    loop {
        let header = read_chunk_header(&mut reader, what)?;
        if header.kind == *b"IHDR" {
            let data = read_chunk_body(&mut reader, &header, what)?;
            let header = crate::png::header::parse(&data, what)?;
            limit.span(header.width, header.height, what)?;
            return Ok(ImageInfo {
                width: header.width,
                height: header.height,
                levels: 1,
                format: None,
            });
        }
        if header.kind == *b"IEND" {
            return Err(format!("{what} holds no header"));
        }
        if header.kind[0].is_ascii_uppercase() && header.kind != *b"PLTE" && header.kind != *b"tRNS"
        {
            return Err(format!(
                "{what} holds the unknown critical chunk {}",
                name(header.kind),
            ));
        }
        skip_chunk_body(&mut reader, &header, what)?;
    }
}

pub(crate) fn decode_reader<R: Read>(
    mut reader: R,
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    let mut magic = [0u8; 8];
    read_exact(&mut reader, &mut magic, what, "magic")?;
    if magic != PNG_MAGIC {
        return Err(format!("{what} holds no portably networked graphic"));
    }
    let mut header = None;
    let mut colors = None;
    let mut transparency = None;
    let first = loop {
        let chunk = read_chunk_header(&mut reader, what)?;
        if chunk.kind == *b"IDAT" {
            if header.is_none() {
                return Err(format!("{what} holds image data before its header"));
            }
            break chunk;
        }
        let data = read_chunk_body(&mut reader, &chunk, what)?;
        match &chunk.kind {
            b"IHDR" => {
                if header.is_some() || colors.is_some() || transparency.is_some() {
                    return Err(format!("{what} holds a header after another chunk"));
                }
                header = Some(crate::png::header::parse(&data, what)?);
            }
            b"PLTE" => {
                let Some(header) = &header else {
                    return Err(format!("{what} holds a palette before its header"));
                };
                if colors.is_some() {
                    return Err(format!("{what} holds a palette after its image data"));
                }
                if !matches!(header.color, Color::Rgb | Color::Rgba | Color::Palette) {
                    return Err(format!(
                        "{what} holds a palette of colour type {:?}",
                        header.color,
                    ));
                }
                colors = Some(palette(&data, what)?);
            }
            b"tRNS" => {
                let Some(header) = &header else {
                    return Err(format!("{what} holds a transparency before its header"));
                };
                if transparency.is_some() {
                    return Err(format!("{what} holds a transparency after its image data"));
                }
                if header.color == Color::Palette && colors.is_none() {
                    return Err(format!("{what} holds a transparency before its palette"));
                }
                transparency = Some(data);
            }
            b"IEND" => {
                if !data.is_empty() {
                    return Err(format!("{what} holds a sized end chunk"));
                }
                ensure_eof(&mut reader, what)?;
                return Err(format!("{what} holds no image data"));
            }
            kind if kind[0].is_ascii_uppercase() => {
                return Err(format!(
                    "{what} holds the unknown critical chunk {}",
                    name(*kind),
                ));
            }
            _ => {}
        }
    };
    let header = header.ok_or_else(|| format!("{what} holds no header"))?;
    limit.span(header.width, header.height, what)?;
    let layout = crate::png::pass::layout(&header, what)?;
    let key = expand::key(&header, colors, transparency, what)?;
    limit.line(
        header.width,
        (2 * layout.bpp + size_of::<[u8; 4]>()) as u64,
        what,
    )?;
    let rows = Rows::new(&header, &key, &layout, limit, spaces, what)?;
    let mut decoder = ZlibDecoder::new(rows);
    let mut chunk = first;
    let mut seen_end = false;
    loop {
        let mut crc = crc_update(crc_start(), &chunk.kind);
        let mut remaining = chunk.len;
        let mut block = [0u8; BLOCK_BYTES];
        let mut fault = None;
        while remaining > 0 {
            let take = remaining.min(block.len());
            read_exact(&mut reader, &mut block[..take], what, "image data")?;
            crc = crc_update(crc, &block[..take]);
            if fault.is_none()
                && let Err(error) = decoder.write_all(&block[..take])
            {
                fault = Some(format!("{error}"));
            }
            remaining -= take;
        }
        let mut tail = [0u8; 4];
        read_exact(&mut reader, &mut tail, what, "chunk checksum")?;
        if crc_finish(crc) != u32::from_be_bytes(tail) {
            return Err(format!(
                "{what} holds chunk {} of mismatched checksum",
                name(chunk.kind),
            ));
        }
        if let Some(error) = fault {
            return Err(format!("{what} inflates no row of its scanlines: {error}"));
        }
        loop {
            let next = read_chunk_header(&mut reader, what)?;
            if next.kind == *b"IDAT" {
                chunk = next;
                break;
            }
            let data = read_chunk_body(&mut reader, &next, what)?;
            match &next.kind {
                b"IDAT" => {
                    return Err(format!(
                        "{what} holds an image data run that another chunk breaks"
                    ));
                }
                b"IEND" => {
                    if !data.is_empty() {
                        return Err(format!("{what} holds a sized end chunk"));
                    }
                    ensure_eof(&mut reader, what)?;
                    seen_end = true;
                    break;
                }
                kind if kind[0].is_ascii_uppercase() => {
                    return Err(format!(
                        "{what} holds the unknown critical chunk {}",
                        name(*kind),
                    ));
                }
                _ => {}
            }
        }
        if seen_end {
            break;
        }
    }
    let rows = decoder
        .finish()
        .map_err(|error| format!("{what} inflates no row of its scanlines: {error}"))?;
    rows.finish()
}

enum Collector {
    Group(Group),
    Scatter(Scatter),
}

struct Rows<'a> {
    header: &'a Header,
    key: &'a Key,
    layout: &'a Layout,
    what: &'a str,
    collector: Collector,
    pass_at: usize,
    row_at: usize,
    line: Vec<u8>,
    previous: Vec<u8>,
    texels: Vec<[u8; 4]>,
    filter: Option<u8>,
    filled: usize,
    rows_done: usize,
    total_rows: usize,
}

impl<'a> Rows<'a> {
    fn new(
        header: &'a Header,
        key: &'a Key,
        layout: &'a Layout,
        limit: DecodeLimit,
        spaces: Spaces,
        what: &'a str,
    ) -> Result<Self, String> {
        let collector = if header.interlaced {
            let resident =
                limit.resident(header.width, header.height, spaces.count(), RESIDENT_BYTES);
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
            Collector::Scatter(Scatter::new(
                header.width,
                header.height,
                width,
                height,
                spaces,
                what,
            ))
        } else {
            let (width, height) =
                limit.resident(header.width, header.height, spaces.count(), RESIDENT_BYTES);
            Collector::Group(Group::new(
                header.width,
                header.height,
                width,
                height,
                spaces,
                what,
            ))
        };
        let total_rows = layout.passes.iter().map(|pass| pass.height).sum();
        let mut rows = Self {
            header,
            key,
            layout,
            what,
            collector,
            pass_at: 0,
            row_at: 0,
            line: Vec::new(),
            previous: Vec::new(),
            texels: Vec::new(),
            filter: None,
            filled: 0,
            rows_done: 0,
            total_rows,
        };
        rows.start_pass();
        Ok(rows)
    }

    fn start_pass(&mut self) {
        let Some(pass) = self.layout.passes.get(self.pass_at) else {
            return;
        };
        self.line = vec![0u8; pass.row_bytes];
        self.previous = vec![0u8; pass.row_bytes];
        self.texels = vec![[0u8; 4]; pass.width];
        self.row_at = 0;
        self.filled = 0;
        self.filter = None;
    }

    fn finish(self) -> Result<Images, String> {
        if self.rows_done != self.total_rows || self.pass_at < self.layout.passes.len() {
            return Err(format!(
                "{} inflates {} of its {} rows of scanlines",
                self.what, self.rows_done, self.total_rows,
            ));
        }
        match self.collector {
            Collector::Group(group) => Ok(group.finish()),
            Collector::Scatter(scatter) => Ok(scatter.finish()),
        }
    }

    fn row(&mut self) -> Result<(), String> {
        let pass = &self.layout.passes[self.pass_at];
        let filter = self.filter.expect("a filled row holds its filter");
        unfilter_row(
            &mut self.line,
            Some(&self.previous),
            filter,
            self.layout.bpp,
            self.what,
        )?;
        expand::row(
            self.header,
            self.key,
            &self.line,
            &mut self.texels,
            self.what,
        )?;
        match &mut self.collector {
            Collector::Group(group) => group.push(self.row_at as u32, &self.texels),
            Collector::Scatter(scatter) => {
                let y = pass.y0 + self.row_at as u32 * pass.dy;
                for (column, texel) in self.texels.iter().enumerate() {
                    let x = pass.x0 + column as u32 * pass.dx;
                    scatter.texel(x, y, *texel);
                }
            }
        }
        std::mem::swap(&mut self.previous, &mut self.line);
        self.row_at += 1;
        self.rows_done += 1;
        self.filled = 0;
        self.filter = None;
        if self.row_at == pass.height {
            self.pass_at += 1;
            self.start_pass();
        }
        Ok(())
    }
}

impl Write for Rows<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut at = 0usize;
        while at < data.len() {
            if self.pass_at >= self.layout.passes.len() {
                return Err(io::Error::other(format!(
                    "{} holds image data beyond its {} rows of scanlines",
                    self.what, self.total_rows,
                )));
            }
            if self.filter.is_none() {
                self.filter = Some(data[at]);
                at += 1;
                continue;
            }
            let pass: &Pass = &self.layout.passes[self.pass_at];
            if self.filled >= pass.row_bytes {
                return Err(io::Error::other(format!(
                    "{} holds image data beyond its {} rows of scanlines",
                    self.what, self.total_rows,
                )));
            }
            let take = (pass.row_bytes - self.filled).min(data.len() - at);
            self.line[self.filled..self.filled + take].copy_from_slice(&data[at..at + take]);
            self.filled += take;
            at += take;
            if self.filled == pass.row_bytes {
                self.row().map_err(io::Error::other)?;
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

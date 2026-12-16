use std::io::{Read, Seek, SeekFrom};

const CAPTURE: &[u8; 4] = b"OggS";
const HEAD_BYTES: usize = 27;
const VERSION: u8 = 0;
const BOS: u8 = 0x02;
const CONTINUED: u8 = 0x01;
const LAST: u8 = 0x04;
const LACING: u8 = 255;
const MISSING: i64 = -1;
const HEADERS: u64 = 3;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Page {
    offset: u64,
    granule: i64,
    last: bool,
}

impl Page {
    fn new(offset: u64, granule: i64, last: bool) -> Self {
        Self {
            offset,
            granule,
            last,
        }
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    pub(crate) fn granule(&self) -> i64 {
        self.granule
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Landing {
    offset: u64,
    end: u64,
}

impl Landing {
    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    pub(crate) fn end(&self) -> u64 {
        self.end
    }
}

pub(crate) trait Origin {
    fn origin<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        link: &Link,
        what: &str,
    ) -> Result<i64, String>;
}

#[derive(Clone, Debug)]
pub(crate) struct Link {
    serial: u32,
    bos: u64,
    offset: u64,
    origin: i64,
    frames: u64,
    start: Page,
    pages: Vec<Page>,
}

impl Link {
    pub(crate) fn serial(&self) -> u32 {
        self.serial
    }

    pub(crate) fn bos(&self) -> u64 {
        self.bos
    }

    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    pub(crate) fn pages(&self) -> &[Page] {
        &self.pages
    }

    pub(crate) fn landing(&self, local: u64) -> Landing {
        let page = self
            .pages
            .iter()
            .rev()
            .find(|page| {
                !page.last
                    && u64::try_from(page.granule - self.origin).is_ok_and(|held| held <= local)
            })
            .unwrap_or(&self.start);
        let end = u64::try_from(page.granule - self.origin).unwrap_or(0);
        Landing {
            offset: page.offset,
            end,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Index {
    links: Vec<Link>,
    frames: u64,
}

impl Index {
    pub(crate) fn scan<R: Read + Seek>(
        reader: &mut R,
        what: &str,
        origin: &mut impl Origin,
    ) -> Result<Self, String> {
        let mut drafts: Vec<Draft> = Vec::new();
        let mut offset = 0u64;
        while let Some(page) = head(reader, offset, what)? {
            offset = page.end;
            reader
                .seek(SeekFrom::Start(offset))
                .map_err(|error| format!("{what} seeks no page at {offset}: {error}"))?;
            if page.bos {
                drafts.push(Draft {
                    serial: page.serial,
                    bos: page.offset,
                    audio: None,
                    packets: 0,
                    pages: Vec::new(),
                });
            }
            let Some(draft) = drafts.last_mut() else {
                return Err(format!(
                    "{what} holds a page of stream {} at {} before any stream begins",
                    page.serial, page.offset,
                ));
            };
            if draft.serial != page.serial {
                return Err(format!(
                    "{what} holds a page of stream {} at {} inside stream {}",
                    page.serial, page.offset, draft.serial,
                ));
            }
            let before = draft.packets;
            draft.packets += u64::from(page.ends);
            if before >= HEADERS && draft.audio.is_none() {
                draft.audio = Some(page.offset);
            }
            if draft.packets > HEADERS && page.granule != MISSING {
                draft
                    .pages
                    .push(Page::new(page.offset, page.granule, page.last));
            }
        }
        if drafts.is_empty() {
            return Err(format!("{what} holds no page"));
        }
        let mut links = Vec::with_capacity(drafts.len());
        let mut frames = 0u64;
        for draft in drafts {
            let audio = draft.audio.ok_or_else(|| {
                format!(
                    "{what} holds a stream {} at {} of fewer than {HEADERS} packets",
                    draft.serial, draft.bos,
                )
            })?;
            if draft.pages.is_empty() {
                return Err(format!(
                    "{what} holds no page of audio packets in stream {} at {}",
                    draft.serial, draft.bos,
                ));
            }
            let mut link = Link {
                serial: draft.serial,
                bos: draft.bos,
                offset: frames,
                origin: 0,
                frames: 0,
                start: Page::new(audio, 0, false),
                pages: draft.pages,
            };
            let origin = origin.origin(&mut *reader, &link, what)?;
            let mut previous: Option<i64> = None;
            for page in &link.pages {
                if page.granule < origin || previous.is_some_and(|held| page.granule < held) {
                    return Err(format!(
                        "{what} holds a page at {} before the {} its stream reaches",
                        page.offset,
                        previous.map_or(0, |held| held - origin).max(0),
                    ));
                }
                previous = Some(page.granule);
            }
            link.origin = origin;
            link.start = Page::new(audio, origin, false);
            let previous = previous.ok_or_else(|| {
                format!(
                    "{what} holds a stream {} at {} of no sample frame",
                    link.serial, link.bos,
                )
            })?;
            link.frames = u64::try_from(previous - origin).map_err(|error| {
                format!(
                    "{what} holds a stream {} at {} of no sample frame: {error}",
                    link.serial, link.bos,
                )
            })?;
            if link.frames == 0 {
                return Err(format!(
                    "{what} holds no sample frame in stream {} at {}",
                    link.serial, link.bos,
                ));
            }
            frames += link.frames;
            links.push(link);
        }
        Ok(Self { links, frames })
    }

    pub(crate) fn serial(&self) -> u32 {
        self.links[0].serial
    }

    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    pub(crate) fn landing(&self, start: u64) -> (usize, u64, Landing) {
        let at = self.link_at(start);
        let link = &self.links[at];
        (at, start - link.offset, link.landing(start - link.offset))
    }

    pub(crate) fn link_at(&self, frame: u64) -> usize {
        self.links
            .iter()
            .rposition(|link| link.offset <= frame)
            .unwrap_or(0)
    }

    pub(crate) fn page_link(&self, page: u64) -> usize {
        self.links
            .iter()
            .rposition(|link| link.bos <= page)
            .unwrap_or(0)
    }

    pub(crate) fn link(&self, at: usize) -> &Link {
        &self.links[at]
    }

    pub(crate) fn link_count(&self) -> usize {
        self.links.len()
    }
}

struct Draft {
    serial: u32,
    bos: u64,
    audio: Option<u64>,
    packets: u64,
    pages: Vec<Page>,
}

pub(crate) struct Packet {
    data: Vec<u8>,
    page: u64,
}

impl Packet {
    pub(crate) fn data(&self) -> &[u8] {
        &self.data
    }

    pub(crate) fn page(&self) -> u64 {
        self.page
    }
}

pub(crate) struct Packets<R> {
    reader: R,
    serial: u32,
    what: String,
    page: u64,
    next: u64,
    segments: Vec<u8>,
    segment: usize,
    body: Vec<u8>,
    at: usize,
}

impl<R: Read + Seek> Packets<R> {
    pub(crate) fn open(reader: R, offset: u64, serial: u32, what: &str) -> Result<Self, String> {
        let mut packets = Self {
            reader,
            serial,
            what: String::from(what),
            page: offset,
            next: offset,
            segments: Vec::new(),
            segment: 0,
            body: Vec::new(),
            at: 0,
        };
        packets.rewind(offset, serial)?;
        Ok(packets)
    }

    pub(crate) fn rewind(&mut self, offset: u64, serial: u32) -> Result<(), String> {
        self.serial = serial;
        self.reader
            .seek(SeekFrom::Start(offset))
            .map_err(|error| format!("{} seeks no page at {offset}: {error}", self.what))?;
        let page = head(&mut self.reader, offset, &self.what)?
            .ok_or_else(|| format!("{} holds no page at {offset}", self.what))?;
        if page.serial != serial {
            return Err(format!(
                "{} holds no page of stream {serial} at {offset}",
                self.what,
            ));
        }
        let continued = page.continued;
        self.body = body(&mut self.reader, &page, &self.what)?;
        self.page = page.offset;
        self.next = page.end;
        self.segments = page.segments;
        self.segment = 0;
        self.at = 0;
        if continued {
            self.raw()?
                .ok_or_else(|| format!("{} ends inside a packet at {offset}", self.what))?;
        }
        Ok(())
    }

    pub(crate) fn next(&mut self) -> Result<Option<Packet>, String> {
        self.raw()
    }

    fn raw(&mut self) -> Result<Option<Packet>, String> {
        let mut data = Vec::new();
        loop {
            while let Some((held, ended)) = self.chunk() {
                data.extend_from_slice(held);
                if ended {
                    return Ok(Some(Packet {
                        data,
                        page: self.page,
                    }));
                }
            }
            if !self.advance(!data.is_empty())? {
                if data.is_empty() {
                    return Ok(None);
                }
                return Err(format!("{} ends inside a packet", self.what));
            }
        }
    }

    fn chunk(&mut self) -> Option<(&[u8], bool)> {
        let lacing = *self.segments.get(self.segment)?;
        let at = self.at;
        let end = at + usize::from(lacing);
        self.at = end;
        self.segment += 1;
        Some((&self.body[at..end], lacing < LACING))
    }

    fn advance(&mut self, open: bool) -> Result<bool, String> {
        let Some(page) = head(&mut self.reader, self.next, &self.what)? else {
            return Ok(false);
        };
        self.next = page.end;
        if page.serial != self.serial {
            if !page.bos {
                return Err(format!(
                    "{} holds a page of stream {} at {} inside stream {}",
                    self.what, page.serial, page.offset, self.serial,
                ));
            }
            self.serial = page.serial;
        }
        if open && !page.continued {
            return Err(format!(
                "{} holds a page at {} that breaks the packet before it",
                self.what, page.offset,
            ));
        }
        if !open && page.continued {
            return Err(format!(
                "{} holds a page at {} that continues no packet",
                self.what, page.offset,
            ));
        }
        self.body = body(&mut self.reader, &page, &self.what)?;
        self.segments = page.segments;
        self.segment = 0;
        self.at = 0;
        self.page = page.offset;
        Ok(true)
    }
}

struct Head {
    offset: u64,
    end: u64,
    serial: u32,
    granule: i64,
    bos: bool,
    last: bool,
    continued: bool,
    segments: Vec<u8>,
    ends: u32,
    body: u64,
}

fn head(reader: &mut (impl Read + Seek), offset: u64, what: &str) -> Result<Option<Head>, String> {
    let mut header = [0u8; HEAD_BYTES];
    let held = fill(reader, &mut header, what)?;
    if held == 0 {
        return Ok(None);
    }
    if held < HEAD_BYTES {
        return Err(format!(
            "{what} holds {held} bytes of a page head at {offset}"
        ));
    }
    if &header[..4] != CAPTURE {
        return Err(format!("{what} holds no page at {offset}"));
    }
    if header[4] != VERSION {
        return Err(format!(
            "{what} holds a page of version {} at {offset}",
            header[4],
        ));
    }
    let count = usize::from(header[26]);
    let mut segments = vec![0u8; count];
    let held = fill(reader, &mut segments, what)?;
    if held < count {
        return Err(format!(
            "{what} holds {held} of {count} segments at {offset}"
        ));
    }
    let body = segments.iter().map(|held| u64::from(*held)).sum::<u64>();
    let ends = segments.iter().filter(|held| **held < LACING).count() as u32;
    Ok(Some(Head {
        offset,
        end: offset + HEAD_BYTES as u64 + count as u64 + body,
        serial: u32::from_le_bytes(header[14..18].try_into().unwrap()),
        granule: i64::from_le_bytes(header[6..14].try_into().unwrap()),
        bos: header[5] & BOS != 0,
        last: header[5] & LAST != 0,
        continued: header[5] & CONTINUED != 0,
        segments,
        ends,
        body,
    }))
}

fn body(reader: &mut impl Read, head: &Head, what: &str) -> Result<Vec<u8>, String> {
    let mut body = vec![0u8; head.body as usize];
    let held = fill(reader, &mut body, what)?;
    if held < body.len() {
        return Err(format!(
            "{what} holds {held} of {} bytes of the page body at {}",
            body.len(),
            head.offset,
        ));
    }
    Ok(body)
}

fn fill(reader: &mut impl Read, buffer: &mut [u8], what: &str) -> Result<usize, String> {
    let mut at = 0;
    while at < buffer.len() {
        let held = reader
            .read(&mut buffer[at..])
            .map_err(|error| format!("{what} reads no page: {error}"))?;
        if held == 0 {
            break;
        }
        at += held;
    }
    Ok(at)
}

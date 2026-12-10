use std::io::{self, Read};

pub(crate) struct Chained<'a> {
    parts: &'a [&'a [u8]],
    at: usize,
    offset: usize,
}

impl<'a> Chained<'a> {
    pub(crate) fn of(parts: &'a [&'a [u8]]) -> Self {
        Self {
            parts,
            at: 0,
            offset: 0,
        }
    }

    pub(crate) fn len(parts: &[&[u8]]) -> usize {
        parts.iter().map(|part| part.len()).sum()
    }
}

impl Read for Chained<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut written = 0;
        while written < out.len() {
            let Some(part) = self.parts.get(self.at) else {
                break;
            };
            if self.offset >= part.len() {
                self.at += 1;
                self.offset = 0;
                continue;
            }
            let held = (part.len() - self.offset).min(out.len() - written);
            out[written..written + held].copy_from_slice(&part[self.offset..self.offset + held]);
            self.offset += held;
            written += held;
        }
        Ok(written)
    }
}

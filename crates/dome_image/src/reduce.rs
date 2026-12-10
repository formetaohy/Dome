use crate::image::{Image, Images};
use crate::limit::DecodeLimit;
use crate::resample;
use crate::space::{ColorSpace, Spaces};
use crate::srgb;

#[derive(Clone, Copy, Default)]
struct Sum {
    plain: [f64; 4],
    weighted: [f64; 3],
}

pub(crate) struct Rows {
    level: u32,
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
    columns: Vec<(u32, u32)>,
    starts: Vec<u32>,
    seen: Vec<bool>,
    open: Option<u32>,
    filled: u32,
    rows: u32,
}

impl Rows {
    pub(crate) fn of(limit: DecodeLimit, source_width: u32, source_height: u32) -> Self {
        let level = limit.resident(source_width, source_height);
        let width = (source_width >> level).max(1);
        let height = (source_height >> level).max(1);
        let columns = spans(source_width, width);
        let mut starts = Vec::with_capacity(height as usize + 1);
        starts.extend(
            spans(source_height, height)
                .into_iter()
                .map(|(first, _)| first),
        );
        starts.push(source_height);
        Self {
            level,
            source_width,
            source_height,
            width,
            height,
            columns,
            starts,
            seen: vec![false; height as usize],
            open: None,
            filled: 0,
            rows: 0,
        }
    }

    pub(crate) fn reduced(&self) -> bool {
        self.level > 0
    }

    fn target(&self, source_row: u32, what: &str) -> u32 {
        assert!(
            source_row < self.source_height,
            "the row {source_row} of {what} escapes its {} rows",
            self.source_height,
        );
        self.starts.partition_point(|start| *start <= source_row) as u32 - 1
    }

    fn begin(&mut self, target: u32, what: &str) {
        assert!(
            !self.seen[target as usize],
            "{what} feeds the resident row {target} after it holds it",
        );
        self.seen[target as usize] = true;
        self.open = Some(target);
        self.rows = 0;
    }

    fn tally(&mut self) {
        self.rows += 1;
    }

    fn block(&self) -> u32 {
        self.rows
    }

    fn close(&mut self, what: &str) {
        if self.open.take().is_some() {
            self.filled += 1;
        }
        assert!(
            self.filled <= self.height,
            "{what} fills more than the {} resident rows of its {} by {} picture",
            self.height,
            self.source_width,
            self.source_height,
        );
    }

    fn finished(&self, what: &str) {
        assert!(
            self.filled == self.height,
            "{what} fills {} of the {} resident rows of its {} by {} picture",
            self.filled,
            self.height,
            self.source_width,
            self.source_height,
        );
    }
}

fn spans(source: u32, target: u32) -> Vec<(u32, u32)> {
    (0..target as usize)
        .map(|index| {
            let first = resample::first(index, source, target) as u32;
            let last = resample::first(index + 1, source, target).max(first as usize + 1) as u32;
            (first, last.min(source))
        })
        .collect()
}

pub(crate) struct Group {
    parts: Vec<Accumulator>,
}

impl Group {
    pub(crate) fn new(
        limit: DecodeLimit,
        width: u32,
        height: u32,
        spaces: Spaces,
        what: &str,
    ) -> Self {
        Self {
            parts: spaces
                .each()
                .map(|color| Accumulator::new(Rows::of(limit, width, height), color, what))
                .collect(),
        }
    }

    pub(crate) fn push(&mut self, source_row: u32, row: &[[u8; 4]]) {
        for part in &mut self.parts {
            part.push(source_row, row);
        }
    }

    pub(crate) fn finish(self) -> Images {
        let mut images = Images::new();
        for part in self.parts {
            let (color, image) = part.finish();
            images.insert(color, image);
        }
        images
    }
}

struct Accumulator {
    rows: Rows,
    color: ColorSpace,
    sums: Vec<Sum>,
    rgba: Vec<u8>,
    what: String,
}

impl Accumulator {
    fn new(rows: Rows, color: ColorSpace, what: &str) -> Self {
        let sums = vec![Sum::default(); rows.width as usize];
        let rgba = vec![0u8; rows.width as usize * rows.height as usize * 4];
        Self {
            rows,
            color,
            sums,
            rgba,
            what: String::from(what),
        }
    }

    fn push(&mut self, source_row: u32, row: &[[u8; 4]]) {
        assert_eq!(
            row.len() as u32,
            self.rows.source_width,
            "the row {source_row} of {} spans {} texels",
            self.what,
            row.len(),
        );
        let target = self.rows.target(source_row, &self.what);
        if self.rows.open != Some(target) {
            self.flush();
            self.rows.begin(target, &self.what);
        }
        let width = self.rows.width as usize;
        if !self.rows.reduced() {
            let at = target as usize * width * 4;
            self.rgba[at..at + width * 4].copy_from_slice(row.as_flattened());
            return;
        }
        self.rows.tally();
        let color = self.color;
        let mut column = 0;
        for (index, texel) in row.iter().enumerate() {
            while self.rows.columns[column].1 as usize <= index {
                column += 1;
            }
            let sum = &mut self.sums[column];
            match color {
                ColorSpace::Linear => {
                    for (plain, value) in sum.plain.iter_mut().zip(texel) {
                        *plain += f64::from(*value);
                    }
                }
                ColorSpace::Srgb => {
                    let alpha = f64::from(texel[3]);
                    let weighted = sum.plain.iter_mut().zip(sum.weighted.iter_mut());
                    for ((plain, weighted), value) in weighted.zip(&texel[..3]) {
                        let value = f64::from(srgb::decode(*value));
                        *plain += value;
                        *weighted += value * alpha;
                    }
                    sum.plain[3] += alpha;
                }
            }
        }
    }

    fn finish(mut self) -> (ColorSpace, Image) {
        self.flush();
        self.rows.finished(&self.what);
        let Self {
            rows, color, rgba, ..
        } = self;
        (color, Image::from_rgba(rows.width, rows.height, rgba))
    }

    fn flush(&mut self) {
        let Some(target) = self.rows.open else {
            return;
        };
        if !self.rows.reduced() {
            self.rows.close(&self.what);
            return;
        }
        self.rows.close(&self.what);
        let width = self.rows.width as usize;
        let at = target as usize * width * 4;
        let rows = f64::from(self.rows.block());
        for (index, (sum, span)) in self.sums.iter_mut().zip(&self.rows.columns).enumerate() {
            let count = f64::from(span.1 - span.0) * rows;
            let mut texel = [0u8; 4];
            let plain = sum.plain;
            match self.color {
                ColorSpace::Linear => {
                    for (out, held) in texel.iter_mut().zip(plain) {
                        *out = level(held / count);
                    }
                }
                ColorSpace::Srgb => {
                    texel[3] = level(plain[3] / count);
                    let weighted = sum.weighted.into_iter();
                    for ((out, weighted), held) in texel.iter_mut().zip(weighted).zip(plain) {
                        let average = if plain[3] > 0.0 {
                            weighted / plain[3]
                        } else {
                            held / count
                        };
                        *out = srgb::encode(average as f32);
                    }
                }
            }
            let held = at + index * 4;
            self.rgba[held..held + 4].copy_from_slice(&texel);
            *sum = Sum::default();
        }
    }
}

pub(crate) struct Rgb {
    rows: Rows,
    sums: Vec<[f64; 3]>,
    rgb: Vec<f32>,
    what: String,
}

impl Rgb {
    pub(crate) fn new(rows: Rows, what: &str) -> Self {
        let sums = vec![[0.0f64; 3]; rows.width as usize];
        let rgb = vec![0.0f32; rows.width as usize * rows.height as usize * 3];
        Self {
            rows,
            sums,
            rgb,
            what: String::from(what),
        }
    }

    pub(crate) fn push(&mut self, source_row: u32, row: &[[f32; 3]]) {
        assert_eq!(
            row.len() as u32,
            self.rows.source_width,
            "the row {source_row} of {} spans {} texels",
            self.what,
            row.len(),
        );
        let target = self.rows.target(source_row, &self.what);
        if self.rows.open != Some(target) {
            self.flush();
            self.rows.begin(target, &self.what);
        }
        let width = self.rows.width as usize;
        if !self.rows.reduced() {
            let at = target as usize * width * 3;
            self.rgb[at..at + width * 3].copy_from_slice(row.as_flattened());
            return;
        }
        self.rows.tally();
        let mut column = 0;
        for (index, texel) in row.iter().enumerate() {
            while self.rows.columns[column].1 as usize <= index {
                column += 1;
            }
            let sum = &mut self.sums[column];
            for channel in 0..3 {
                sum[channel] += f64::from(texel[channel]);
            }
        }
    }

    pub(crate) fn finish(mut self) -> (u32, u32, Vec<f32>) {
        self.flush();
        self.rows.finished(&self.what);
        let Self { rows, rgb, .. } = self;
        (rows.width, rows.height, rgb)
    }

    fn flush(&mut self) {
        let Some(target) = self.rows.open else {
            return;
        };
        if !self.rows.reduced() {
            self.rows.close(&self.what);
            return;
        }
        self.rows.close(&self.what);
        let width = self.rows.width as usize;
        let at = target as usize * width * 3;
        let rows = f64::from(self.rows.block());
        for (index, (sum, span)) in self.sums.iter_mut().zip(&self.rows.columns).enumerate() {
            let count = f64::from(span.1 - span.0) * rows;
            let held = at + index * 3;
            for (out, total) in self.rgb[held..held + 3].iter_mut().zip(sum.iter_mut()) {
                *out = (*total / count) as f32;
                *total = 0.0;
            }
        }
    }
}

fn level(value: f64) -> u8 {
    (value + 0.5).floor().clamp(0.0, 255.0) as u8
}

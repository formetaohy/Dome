use crate::image::{Image, Images};
use crate::resample;
use crate::space::{ColorSpace, Spaces};
use crate::srgb;
use std::mem::size_of;

#[derive(Clone, Copy, Default)]
struct Sum {
    plain: [f64; 4],
    weighted: [f64; 3],
}

pub(crate) const SCATTER_TEXEL_BYTES: u64 = size_of::<Sum>() as u64 + 4;

const _: () = assert!(
    SCATTER_TEXEL_BYTES == 60,
    "a scattered texel holds its sums beside its resident bytes",
);

pub(crate) struct Rows {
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
    pub(crate) fn of(source_width: u32, source_height: u32, width: u32, height: u32) -> Self {
        assert!(
            width <= source_width && height <= source_height,
            "a reduction target spans no more texels than its {source_width} by {source_height} source",
        );
        let columns = spans(source_width, width);
        let mut starts = Vec::with_capacity(height as usize + 1);
        starts.extend(
            spans(source_height, height)
                .into_iter()
                .map(|(first, _)| first),
        );
        starts.push(source_height);
        Self {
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
        self.width != self.source_width || self.height != self.source_height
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
        source_width: u32,
        source_height: u32,
        width: u32,
        height: u32,
        spaces: Spaces,
        what: &str,
    ) -> Self {
        Self {
            parts: spaces
                .each()
                .map(|color| {
                    Accumulator::new(
                        Rows::of(source_width, source_height, width, height),
                        color,
                        what,
                    )
                })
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
            self.sums[column].add(color, texel);
        }
    }

    fn finish(mut self) -> (ColorSpace, Image) {
        self.flush();
        self.rows.finished(&self.what);
        let Self {
            rows, color, rgba, ..
        } = self;
        (
            color,
            Image::from_rgba(rows.width, rows.height, color, rgba),
        )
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
            let texel = texel_out(self.color, sum, count);
            let held = at + index * 4;
            self.rgba[held..held + 4].copy_from_slice(&texel);
            *sum = Sum::default();
        }
    }
}

impl Sum {
    fn add(&mut self, color: ColorSpace, texel: &[u8; 4]) {
        match color {
            ColorSpace::Linear => {
                for (plain, value) in self.plain.iter_mut().zip(texel) {
                    *plain += f64::from(*value);
                }
            }
            ColorSpace::Srgb => {
                let alpha = f64::from(texel[3]);
                let weighted = self.plain.iter_mut().zip(self.weighted.iter_mut());
                for ((plain, weighted), value) in weighted.zip(&texel[..3]) {
                    let value = f64::from(srgb::decode(*value));
                    *plain += value;
                    *weighted += value * alpha;
                }
                self.plain[3] += alpha;
            }
        }
    }
}

fn texel_out(color: ColorSpace, sum: &Sum, count: f64) -> [u8; 4] {
    let mut texel = [0u8; 4];
    match color {
        ColorSpace::Linear => {
            for (out, held) in texel.iter_mut().zip(sum.plain) {
                *out = level(held / count);
            }
        }
        ColorSpace::Srgb => {
            texel[3] = level(sum.plain[3] / count);
            let weighted = texel[..3]
                .iter_mut()
                .zip(sum.weighted.iter())
                .zip(sum.plain.iter());
            for ((out, weighted), held) in weighted {
                let average = if sum.plain[3] > 0.0 {
                    *weighted / sum.plain[3]
                } else {
                    *held / count
                };
                *out = srgb::encode(average as f32);
            }
        }
    }
    texel
}

pub(crate) struct Scatter {
    parts: Vec<ScatterPart>,
}

impl Scatter {
    pub(crate) fn new(
        source_width: u32,
        source_height: u32,
        width: u32,
        height: u32,
        spaces: Spaces,
        what: &str,
    ) -> Self {
        assert!(
            width <= source_width && height <= source_height,
            "a reduction target spans no more texels than its {source_width} by {source_height} source",
        );
        Self {
            parts: spaces
                .each()
                .map(|color| {
                    ScatterPart::new(source_width, source_height, width, height, color, what)
                })
                .collect(),
        }
    }

    pub(crate) fn texel(&mut self, x: u32, y: u32, value: [u8; 4]) {
        for part in &mut self.parts {
            part.texel(x, y, value);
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

struct ScatterPart {
    color: ColorSpace,
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
    columns: Vec<(u32, u32)>,
    rows: Vec<(u32, u32)>,
    starts: Vec<u32>,
    rgba: Vec<u8>,
    sums: Vec<Sum>,
    reduced: bool,
    what: String,
}

impl ScatterPart {
    fn new(
        source_width: u32,
        source_height: u32,
        width: u32,
        height: u32,
        color: ColorSpace,
        what: &str,
    ) -> Self {
        let reduced = width != source_width || height != source_height;
        let rows = spans(source_height, height);
        let mut starts = Vec::with_capacity(height as usize + 1);
        starts.extend(rows.iter().map(|(first, _)| *first));
        starts.push(source_height);
        Self {
            color,
            source_width,
            source_height,
            width,
            height,
            columns: spans(source_width, width),
            rows,
            starts,
            rgba: vec![0u8; width as usize * height as usize * 4],
            sums: if reduced {
                vec![Sum::default(); width as usize * height as usize]
            } else {
                Vec::new()
            },
            reduced,
            what: String::from(what),
        }
    }

    fn texel(&mut self, x: u32, y: u32, value: [u8; 4]) {
        assert!(
            x < self.source_width && y < self.source_height,
            "the texel {x} by {y} of {} escapes its {} by {} picture",
            self.what,
            self.source_width,
            self.source_height,
        );
        if !self.reduced {
            let at = (y as usize * self.width as usize + x as usize) * 4;
            self.rgba[at..at + 4].copy_from_slice(&value);
            return;
        }
        let column = span_of(&self.columns, x);
        let row = self.row_of(y);
        let at = row as usize * self.width as usize + column as usize;
        self.sums[at].add(self.color, &value);
    }

    fn row_of(&self, y: u32) -> u32 {
        self.starts.partition_point(|start| *start <= y) as u32 - 1
    }

    fn finish(mut self) -> (ColorSpace, Image) {
        if self.reduced {
            for (row_at, row_span) in self.rows.iter().enumerate() {
                let row_count = f64::from(row_span.1 - row_span.0);
                for (column_at, column_span) in self.columns.iter().enumerate() {
                    let count = f64::from(column_span.1 - column_span.0) * row_count;
                    let at = row_at * self.width as usize + column_at;
                    let texel = texel_out(self.color, &self.sums[at], count);
                    let held = at * 4;
                    self.rgba[held..held + 4].copy_from_slice(&texel);
                }
            }
        }
        let Self {
            color,
            width,
            height,
            rgba,
            ..
        } = self;
        (color, Image::from_rgba(width, height, color, rgba))
    }
}

fn span_of(spans: &[(u32, u32)], at: u32) -> u32 {
    spans.partition_point(|&(_, last)| last <= at) as u32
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

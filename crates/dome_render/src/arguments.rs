use crate::abi::ARGUMENT_WORDS;
use dome_gpu::{GpuBuffer, Queue};
use std::ops::Range;

const WORDS: usize = ARGUMENT_WORDS as usize;
const ARGUMENT_BYTES: u64 = WORDS as u64 * 4;

pub(crate) fn write_runs(queue: &Queue, buffer: &GpuBuffer, base: u64, arguments: &Arguments) {
    if arguments.all() {
        buffer.write_at(queue, base, bytemuck::cast_slice(arguments.words()));
        return;
    }
    for run in arguments.runs() {
        buffer.write_at(
            queue,
            base + u64::from(run.start) * ARGUMENT_BYTES,
            bytemuck::cast_slice(arguments.words_of(run)),
        );
    }
}

#[derive(Default)]
pub(crate) struct Arguments {
    words: Vec<u32>,
    changed: Vec<u32>,
    runs: Vec<Range<u32>>,
    all: bool,
}

impl Arguments {
    pub(crate) fn begin(&mut self, ids: u32, fresh: &[u32]) {
        self.changed.clear();
        self.runs.clear();
        let held = ids as usize * WORDS;
        assert!(
            held >= self.words.len(),
            "a frame folds its {ids} batches into the {} it held",
            self.words.len() / WORDS,
        );
        self.all = held != self.words.len();
        self.words.resize(held, 0);
        for id in fresh {
            let at = *id as usize * WORDS;
            assert!(
                at + WORDS <= held,
                "a frame spawns the batch {id} beyond the {ids} it folds",
            );
            self.words[at..at + WORDS].fill(0);
        }
    }

    pub(crate) fn set(&mut self, id: u32, vertices: u32, first: u32) {
        let at = id as usize * WORDS;
        assert!(
            at + WORDS <= self.words.len(),
            "a frame writes the batch {id} beyond the {} it folds",
            self.words.len() / WORDS,
        );
        if self.words[at] != vertices || self.words[at + WORDS - 1] != first {
            self.words[at] = vertices;
            self.words[at + WORDS - 1] = first;
            self.changed.push(id);
        }
    }

    pub(crate) fn settle(&mut self) {
        self.changed.sort_unstable();
        self.changed.dedup();
        let changed = &self.changed;
        let runs = &mut self.runs;
        runs.clear();
        for id in changed {
            match runs.last_mut() {
                Some(last) if last.end == *id => last.end += 1,
                _ => runs.push(*id..*id + 1),
            }
        }
    }

    pub(crate) fn words(&self) -> &[u32] {
        &self.words
    }

    pub(crate) fn ids(&self) -> u32 {
        (self.words.len() / WORDS) as u32
    }

    pub(crate) fn all(&self) -> bool {
        self.all
    }

    pub(crate) fn runs(&self) -> &[Range<u32>] {
        &self.runs
    }

    pub(crate) fn words_of(&self, run: &Range<u32>) -> &[u32] {
        &self.words[run.start as usize * WORDS..run.end as usize * WORDS]
    }
}

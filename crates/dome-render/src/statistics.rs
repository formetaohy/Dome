use crate::stats::Workload;
use dome_gpu::{BufferBinding, BufferUsages, Committed, Device, GpuBuffer, Readbacks, Submission};
use std::collections::VecDeque;

pub(crate) const WORDS: usize = 4;
const WORD_BYTES: u64 = 4;
pub(crate) const REGION_BYTES: u64 = WORDS as u64 * WORD_BYTES;
const IN_FLIGHT: usize = 3;

pub(crate) type Region = [u32; WORDS];

pub(crate) struct Statistics {
    regions: GpuBuffer,
    count: u32,
    span: u64,
    readbacks: Readbacks,
    frames: VecDeque<u64>,
}

impl Statistics {
    pub(crate) fn new(device: &Device, regions: u32) -> Self {
        assert!(
            regions > 0,
            "a frame counts the draws of at least one culled view",
        );
        let span = REGION_BYTES.max(device.binding_alignment());
        Self {
            regions: GpuBuffer::new(
                device,
                "dome statistics",
                u64::from(regions) * span,
                BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            ),
            count: regions,
            span,
            readbacks: Readbacks::new(device),
            frames: VecDeque::new(),
        }
    }

    pub(crate) fn region(&self, index: u32) -> BufferBinding<'_> {
        assert!(
            index < self.count,
            "a counted view names region {index} of the {} a frame holds",
            self.count,
        );
        self.regions
            .binding(u64::from(index) * self.span, REGION_BYTES)
    }

    pub(crate) fn copy_word(
        &self,
        submission: &mut Submission,
        region: u32,
        word: usize,
        source: &dome_gpu::GpuBuffer,
        source_offset: u64,
    ) {
        assert!(
            word < WORDS && region < self.count,
            "a counted word names word {word} of region {region} where a frame holds {WORDS} of {}",
            self.count,
        );
        let at = u64::from(region) * self.span + word as u64 * WORD_BYTES;
        submission.copy(source, source_offset, &self.regions, at, WORD_BYTES);
    }

    pub(crate) fn copy_region(
        &self,
        submission: &mut Submission,
        region: u32,
        source: &dome_gpu::GpuBuffer,
    ) {
        assert!(
            region < self.count,
            "a counted view names region {region} of the {} a frame holds",
            self.count,
        );
        submission.copy(
            source,
            0,
            &self.regions,
            u64::from(region) * self.span,
            REGION_BYTES,
        );
    }

    pub(crate) fn reset(&self, submission: &mut Submission) {
        submission.clear(&self.regions, 0, self.regions.size());
    }

    pub(crate) fn sample(&mut self, submission: &mut Submission, frame: u64) -> bool {
        if self.frames.len() >= IN_FLIGHT {
            return false;
        }
        let size = self.regions.size();
        let mut readback = self.readbacks.acquire("dome statistics readback", size);
        readback.copy(submission, &self.regions, size);
        self.readbacks.submit(readback);
        self.frames.push_back(frame);
        true
    }

    pub(crate) fn committed(&mut self, committed: &Committed) {
        self.readbacks.committed(committed);
    }

    pub(crate) fn discard(&mut self) {
        self.readbacks.discard();
        self.frames.clear();
    }

    fn align(&mut self) {
        while self.frames.len() > self.readbacks.pending() {
            self.frames.pop_front();
        }
    }

    pub(crate) fn ready_frame(&mut self) -> Result<Option<u64>, dome_gpu::GpuFailure> {
        self.align();
        if !self.readbacks.front_ready()? {
            return Ok(None);
        }
        Ok(Some(self.frames.front().copied().expect(
            "a collected readback answers the frame that copied it",
        )))
    }

    pub(crate) fn take(&mut self) -> Result<Option<(u64, Vec<Region>)>, dome_gpu::GpuFailure> {
        self.align();
        let Some(bytes) = self.readbacks.take()? else {
            return Ok(None);
        };
        let frame = self
            .frames
            .pop_front()
            .expect("a collected readback answers the frame that copied it");
        let stride = self.span as usize;
        let counted = (0..self.count as usize)
            .map(|region| {
                let base = region * stride;
                std::array::from_fn(|at| {
                    u32::from_ne_bytes(
                        bytes[base + at * WORD_BYTES as usize
                            ..base + (at + 1) * WORD_BYTES as usize]
                            .try_into()
                            .expect("a counted word spans four bytes"),
                    )
                })
            })
            .collect();
        Ok(Some((frame, counted)))
    }
}

pub(crate) fn workload(words: &Region) -> Workload {
    Workload {
        draws: words[0],
        instances: words[1],
        triangles: u64::from(words[2]),
    }
}

use dome_gpu::{
    BufferBinding, BufferUsages, Device, GpuBuffer, Readbacks, Submission, SubmissionIndex,
};
use std::collections::VecDeque;

const WORDS: u64 = 4;
const WORD_BYTES: u64 = 4;
const REGION_BYTES: u64 = WORDS * WORD_BYTES;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub draws: u32,
    pub instances: u32,
    pub triangles: u32,
}

pub(crate) struct Statistics {
    regions: GpuBuffer,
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
            span,
            readbacks: Readbacks::new(device),
            frames: VecDeque::new(),
        }
    }

    pub(crate) fn region(&self, index: u32) -> BufferBinding<'_> {
        let offset = u64::from(index) * self.span;
        assert!(
            offset + REGION_BYTES <= self.regions.size(),
            "a counted view names region {index} of a buffer that holds its own",
        );
        self.regions.binding(offset, REGION_BYTES)
    }

    pub(crate) fn reset(&self, submission: &mut Submission) {
        submission.clear(&self.regions, 0, self.regions.size());
    }

    pub(crate) fn copy(&mut self, submission: &mut Submission, frame: u64) {
        let mut readback = self
            .readbacks
            .acquire("dome statistics readback", REGION_BYTES);
        readback.copy(submission, &self.regions, REGION_BYTES);
        self.readbacks.submit(readback);
        self.frames.push_back(frame);
    }

    pub(crate) fn submitted(&mut self, index: &SubmissionIndex) {
        self.readbacks.submitted(index);
    }

    pub(crate) fn ready_frame(&mut self) -> Option<u64> {
        if !self.readbacks.front_ready() {
            return None;
        }
        Some(
            self.frames
                .front()
                .copied()
                .expect("a collected readback answers the frame that copied it"),
        )
    }

    pub(crate) fn take(&mut self) -> Option<(u64, Counts)> {
        let bytes = self.readbacks.take()?;
        let frame = self
            .frames
            .pop_front()
            .expect("a collected readback answers the frame that copied it");
        let word = |at: usize| {
            u32::from_ne_bytes(
                bytes[at * WORD_BYTES as usize..(at + 1) * WORD_BYTES as usize]
                    .try_into()
                    .expect("a counted word spans four bytes"),
            )
        };
        Some((
            frame,
            Counts {
                draws: word(0),
                instances: word(1),
                triangles: word(2),
            },
        ))
    }
}

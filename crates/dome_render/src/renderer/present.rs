use super::*;

pub(super) struct Queued {
    pub(super) frame: u64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) batches: u32,
}

fn stats_of(
    passes: Vec<dome_gpu::PassTime>,
    queued: Queued,
    counted: &[Workload],
    capture_start: u32,
) -> FrameStats {
    let at = |index: u32| counted[index as usize];
    let sum = |start: u32, end: u32| {
        counted[start as usize..end as usize]
            .iter()
            .copied()
            .fold(Workload::default(), Workload::joined)
    };
    FrameStats {
        frame: queued.frame,
        width: queued.width,
        height: queued.height,
        passes,
        batches: queued.batches,
        main: at(STATISTICS_DRAW),
        depth: at(STATISTICS_DEPTH),
        shadow: sum(STATISTICS_CASCADE, capture_start),
        capture: sum(capture_start, counted.len() as u32),
    }
}

impl Renderer {
    pub fn profiling(&self) -> bool {
        self.profiling
    }

    pub fn profile(&mut self, profiling: bool) {
        if self.profiling == profiling {
            return;
        }
        self.profiling = profiling;
        if let Some(held) = &self.timestamps {
            held.discard();
        }
    }

    pub fn take_stats(&mut self) -> Option<FrameStats> {
        let frame = self.statistics.ready_frame()?;
        let passes = self.passes_of(frame)?;
        let (counted, counts) = self
            .statistics
            .take()
            .expect("a readied sample collects the counts it copied");
        assert_eq!(
            counted, frame,
            "a sample reads back the counts of the frame it queued",
        );
        let queued = self
            .queued
            .pop_front()
            .expect("a sampled frame holds the passes its counts belong to");
        assert_eq!(
            queued.frame, frame,
            "a sample reads back the passes of the frame it queued",
        );
        Some(stats_of(passes, queued, &counts, self.capture_statistics))
    }

    pub(super) fn passes_of(&self, frame: u64) -> Option<Vec<dome_gpu::PassTime>> {
        let Some(timings) = self.timestamps.as_ref() else {
            return Some(Vec::new());
        };
        if !self.profiling {
            return Some(Vec::new());
        }
        timings
            .take_frame(&self.queue, frame)
            .unwrap_or_else(|failure| panic!("{failure}"))
    }

    pub(super) fn commit(
        &mut self,
        mut submission: Submission,
        timings: Option<&Timestamps>,
        surface: Option<SurfaceFrame>,
        queued: Queued,
        drawn: u64,
    ) {
        if let Some(frame) = surface {
            submission.present(frame);
        }
        if let Some(held) = timings {
            held.resolve(&mut submission, drawn);
        }
        let index = submission
            .submit(&self.queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
        self.transparency.submitted(&index);
        if let Some(held) = timings {
            held.submitted(&index);
        }
        self.queued.push_back(queued);
        self.frame = drawn;
        self.issue(index);
    }

    pub(super) fn collect_counts(&mut self) {
        let mut submission = Submission::new(&self.device, "dome statistics");
        self.statistics.copy(&mut submission, self.frame);
        let index = submission
            .submit(&self.queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
        self.statistics.submitted(&index);
    }

    pub(super) fn issue(&mut self, index: SubmissionIndex) {
        match self.frames.back_mut() {
            Some(held) if held.0 == self.frame => held.1 = index,
            _ => self.frames.push_back((self.frame, index)),
        }
    }
}

use super::*;
use crate::statistics::Region;

pub(super) const MAX_IN_FLIGHT_FRAMES: usize = 8;
pub(super) const FRAME_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

pub(super) struct InFlight<T> {
    limit: usize,
    frames: VecDeque<(u64, T)>,
}

impl<T> InFlight<T> {
    pub(super) fn new(limit: usize) -> Self {
        assert!(
            limit > 0,
            "an in flight queue bounds a positive frame count"
        );
        Self {
            limit,
            frames: VecDeque::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.frames.len()
    }

    pub(super) fn back(&self) -> Option<&(u64, T)> {
        self.frames.back()
    }

    pub(super) fn front(&self) -> Option<&(u64, T)> {
        self.frames.front()
    }

    pub(super) fn pop_front(&mut self) -> Option<(u64, T)> {
        self.frames.pop_front()
    }
}

impl<T: Clone> InFlight<T> {
    fn issue(&mut self, frame: u64, index: T) -> Option<(T, std::time::Duration)> {
        match self.frames.back_mut() {
            Some(held) if held.0 == frame => held.1 = index,
            _ => self.frames.push_back((frame, index)),
        }
        if self.frames.len() > self.limit {
            let (_, oldest) = self
                .frames
                .front()
                .expect("a bounded queue holds its oldest frame");
            Some((oldest.clone(), FRAME_WAIT_TIMEOUT))
        } else {
            None
        }
    }
}

pub(super) struct Queued {
    pub(super) frame: u64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) batches: u32,
    pub(super) spot_gap: Option<f32>,
    pub(super) spot_cone_tolerance: f32,
    pub(super) reflection_generations: u32,
    pub(super) reflection_gain: Option<f32>,
    pub(super) cascade_grace: u32,
    pub(super) point_grace: u32,
    pub(super) ssao_step: f32,
    pub(super) temporal_samples: u32,
    pub(super) irradiance_texels: u64,
    pub(super) irradiance_windows: u32,
    pub(super) prefilter_levels: u32,
    pub(super) bake_jobs: u32,
}

pub(super) fn spot_cone_gap(angles: &[(f32, f32)]) -> Option<f32> {
    angles
        .iter()
        .map(|(inner, outer)| (outer - inner).max(0.0))
        .reduce(f32::min)
}

#[derive(Clone, Copy)]
pub(super) struct Regions {
    pub(super) capture: u32,
    pub(super) cluster: u32,
    pub(super) capture_cluster: u32,
    pub(super) transparency: u32,
    pub(super) capture_overflow: u32,
    pub(super) lod: u32,
}

fn stats_of(
    passes: Vec<dome_gpu::PassTime>,
    queued: Queued,
    counted: &[Region],
    regions: Regions,
    memory: Memory,
) -> FrameStats {
    let at = |index: u32| crate::statistics::workload(&counted[index as usize]);
    let sum = |start: u32, end: u32| {
        counted[start as usize..end as usize]
            .iter()
            .map(crate::statistics::workload)
            .fold(Workload::default(), Workload::joined)
    };
    let lights = |index: u32| {
        let cluster = counted[index as usize];
        LightWorkload {
            clusters: cluster[CLUSTER_TILES as usize],
            lights: cluster[CLUSTER_ADDS_LIGHTS as usize],
            dropped: cluster[CLUSTER_DROPPED_LIGHTS as usize],
        }
    };
    FrameStats {
        frame: queued.frame,
        width: queued.width,
        height: queued.height,
        passes,
        batches: queued.batches,
        main: at(STATISTICS_DRAW),
        depth: at(STATISTICS_DEPTH),
        shadow: sum(STATISTICS_CASCADE, regions.capture),
        capture: sum(regions.capture, regions.cluster),
        lights: lights(regions.cluster).joined(lights(regions.capture_cluster)),
        transparency: counted[regions.transparency as usize][0],
        capture_overflow: counted[regions.capture_overflow as usize][0],
        spot_cone_gap: queued.spot_gap,
        spot_cone_tolerance: queued.spot_cone_tolerance,
        reflection_generations: queued.reflection_generations,
        reflection_gain: queued.reflection_gain,
        cascade_grace: queued.cascade_grace,
        point_grace: queued.point_grace,
        ssao_step: queued.ssao_step,
        temporal_samples: queued.temporal_samples,
        irradiance_texels: queued.irradiance_texels,
        irradiance_windows: queued.irradiance_windows,
        prefilter_levels: queued.prefilter_levels,
        lod_counts: counted[regions.lod as usize],
        bake_jobs: queued.bake_jobs,
        memory,
    }
}

impl Renderer {
    pub(super) fn sample_clusters(&self, submission: &mut Submission) {
        self.statistics
            .copy_region(submission, self.cluster_statistics, &self.cluster_tally);
    }

    pub(super) fn sample_transparency(&self, submission: &mut Submission) {
        let Some((source, offset)) = self.transparency.overflow() else {
            return;
        };
        self.statistics.copy_word(
            submission,
            self.transparency_statistics,
            STATISTICS_OVERFLOW_WORD,
            source,
            offset,
        );
    }

    pub(super) fn sample_capture_overflow(&self, submission: &mut Submission) {
        let (source, offset) = self.captures.overflow();
        self.statistics.copy_word(
            submission,
            self.capture_overflow_statistics,
            STATISTICS_OVERFLOW_WORD,
            source,
            offset,
        );
    }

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
        self.statistics.discard();
        self.queued.clear();
    }

    pub fn wait(&mut self) -> Result<(), RenderFailure> {
        self.healthy()?;
        let Some((_, index)) = self.frames.back() else {
            return Ok(());
        };
        let result = self
            .queue
            .wait(index.clone(), FRAME_WAIT_TIMEOUT)
            .map_err(|failure| {
                crate::failure::gpu_failure(&self.device, SubmitPoint::Frame, failure)
            });
        self.finish(result)
    }

    pub fn take_stats(&mut self) -> Result<Option<FrameStats>, RenderFailure> {
        self.healthy()?;
        let result = self.take_stats_inner();
        self.finish(result)
    }

    fn take_stats_inner(&mut self) -> Result<Option<FrameStats>, RenderFailure> {
        let frame = match self.statistics.ready_frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => return Ok(None),
            Err(failure) => {
                return Err(crate::failure::gpu_failure(
                    &self.device,
                    SubmitPoint::Readback,
                    failure,
                ));
            }
        };
        let passes = match self.passes_of(frame) {
            Ok(Some(passes)) => passes,
            Ok(None) => return Ok(None),
            Err(failure) => {
                return Err(crate::failure::gpu_failure(
                    &self.device,
                    SubmitPoint::Readback,
                    failure,
                ));
            }
        };
        let (counted, counts) = match self.statistics.take() {
            Ok(Some(held)) => held,
            Ok(None) => return Ok(None),
            Err(failure) => {
                return Err(crate::failure::gpu_failure(
                    &self.device,
                    SubmitPoint::Readback,
                    failure,
                ));
            }
        };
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
        Ok(Some(stats_of(
            passes,
            queued,
            &counts,
            Regions {
                capture: self.capture_statistics,
                cluster: self.cluster_statistics,
                capture_cluster: self.capture_cluster_statistics,
                transparency: self.transparency_statistics,
                capture_overflow: self.capture_overflow_statistics,
                lod: self.lod_statistics,
            },
            self.memory,
        )))
    }

    pub(super) fn passes_of(
        &self,
        frame: u64,
    ) -> Result<Option<Vec<dome_gpu::PassTime>>, dome_gpu::GpuFailure> {
        let Some(timings) = self.timestamps.as_ref() else {
            return Ok(Some(Vec::new()));
        };
        if !self.profiling {
            return Ok(Some(Vec::new()));
        }
        timings.take_frame(&self.queue, frame)
    }

    pub(super) fn commit(
        &mut self,
        mut submission: Submission,
        timings: Option<&Timestamps>,
        surface: Option<SurfaceFrame>,
        queued: Queued,
        drawn: u64,
    ) -> Result<(), RenderFailure> {
        if let Some(frame) = surface {
            submission.present(frame);
        }
        let sampled = self.profiling && self.statistics.sample(&mut submission, drawn);
        if sampled && let Some(held) = timings {
            held.resolve(&mut submission, drawn);
        }
        let committed = submission.submit(&self.queue).map_err(|failure| {
            crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
        })?;
        self.transparency.committed(&committed);
        for state in self.view_states.iter_mut().flatten() {
            state.transparency.committed(&committed);
        }
        self.captures.committed(&committed);
        if self.reflection_gain.staged() {
            self.reflection_gain.commit(&committed);
        }
        if let Some(held) = timings {
            held.committed(&committed);
        }
        if sampled {
            self.statistics.committed(&committed);
            self.queued.push_back(queued);
        }
        self.frame = drawn;
        self.issue(committed.submission())?;
        Ok(())
    }

    pub(super) fn issue(&mut self, index: SubmissionIndex) -> Result<(), RenderFailure> {
        if let Some((oldest, timeout)) = self.frames.issue(self.frame, index) {
            self.queue.wait(oldest, timeout).map_err(|failure| {
                crate::failure::gpu_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cone_gap_telemetry_error_stays_calibrated() {
        let inners = [
            0.0001f64, 0.0003, 0.001, 0.003, 0.01, 0.03, 0.1, 0.3, 0.7, 1.2,
        ];
        let gaps = [0.0f64, 0.00001, 0.0001, 0.001, 0.01, 0.1, 0.5];
        for inner in inners {
            let mut worst = 0.0f64;
            for gap in gaps {
                let outer = inner + gap;
                if outer > std::f64::consts::FRAC_PI_2 {
                    continue;
                }
                let inner32 = inner as f32;
                let outer32 = outer as f32;
                let shown = spot_cone_gap(&[(inner32, outer32)]).unwrap();
                let truth = f64::from(outer32) - f64::from(inner32);
                worst = worst.max((f64::from(shown) - truth.max(0.0)).abs());
            }
            assert!(
                worst < 0.000_001,
                "inner {inner:e} telemetry error {worst:e} past 1e-6",
            );
        }
        assert_eq!(spot_cone_gap(&[(0.5, 0.4)]), Some(0.0));
    }

    #[test]
    fn in_flight_queue_waits_for_the_oldest_frame_past_the_limit() {
        let mut queue = InFlight::new(MAX_IN_FLIGHT_FRAMES);
        for frame in 0..MAX_IN_FLIGHT_FRAMES as u64 {
            assert_eq!(queue.issue(frame, frame * 10), None);
        }
        assert_eq!(queue.len(), MAX_IN_FLIGHT_FRAMES);
        assert_eq!(
            queue.issue(MAX_IN_FLIGHT_FRAMES as u64, 80),
            Some((0, std::time::Duration::from_secs(5))),
        );
        assert_eq!(queue.len(), MAX_IN_FLIGHT_FRAMES + 1);
        assert_eq!(queue.front().map(|(frame, _)| *frame), Some(0));
        assert_eq!(queue.pop_front().map(|(frame, _)| frame), Some(0),);
        assert_eq!(
            queue.issue(MAX_IN_FLIGHT_FRAMES as u64, 81),
            None,
            "the queue returns under its limit",
        );

        let mut single = InFlight::new(1);
        assert_eq!(single.issue(7, 70), None);
        assert_eq!(single.issue(7, 71), None);
        assert_eq!(single.len(), 1);
        assert_eq!(single.back().map(|(_, index)| *index), Some(71));
        assert_eq!(single.issue(8, 80), Some((71, FRAME_WAIT_TIMEOUT)));
    }

    #[test]
    fn frame_wait_timeout_stays_at_five_seconds() {
        assert_eq!(FRAME_WAIT_TIMEOUT, std::time::Duration::from_secs(5));
    }

    #[test]
    fn spot_cone_gap_takes_the_minimum_over_spots() {
        assert_eq!(spot_cone_gap(&[]), None);
        let gap = spot_cone_gap(&[(0.1, 0.9), (0.3, 0.8)]).expect("spots");
        assert!((gap - 0.5).abs() < 1e-6, "{gap}");
        let single = spot_cone_gap(&[(0.25, 0.75)]).expect("one spot");
        assert!((single - 0.5).abs() < 1e-6, "{single}");
    }
}

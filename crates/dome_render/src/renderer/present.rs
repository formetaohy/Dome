use super::*;
use crate::statistics::Region;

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

pub(super) fn spot_cone_gap(lights: &[PointLightRecord]) -> Option<f32> {
    lights
        .iter()
        .filter(|record| record.spot.w >= 0.0)
        .map(|record| {
            (record.spot.w.clamp(-1.0, 1.0).acos() - record.radiance.w.clamp(-1.0, 1.0).acos())
                .max(0.0)
        })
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

    pub fn wait(&self) {
        let Some((_, index)) = self.frames.back() else {
            return;
        };
        self.queue
            .wait(index.clone(), std::time::Duration::from_secs(5))
            .unwrap_or_else(|failure| panic!("{failure}"));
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
        Some(stats_of(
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
        ))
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
        let sampled = self.profiling && self.statistics.sample(&mut submission, drawn);
        if sampled && let Some(held) = timings {
            held.resolve(&mut submission, drawn);
        }
        let committed = submission
            .submit(&self.queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
        self.transparency.committed(&committed);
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
        self.issue(committed.submission());
    }

    pub(super) fn issue(&mut self, index: SubmissionIndex) {
        match self.frames.back_mut() {
            Some(held) if held.0 == self.frame => held.1 = index,
            _ => self.frames.push_back((self.frame, index)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{Fvec4, PointLightRecord};

    fn record(inner: f32, outer: f32, spot: bool) -> PointLightRecord {
        PointLightRecord {
            position: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 10.0,
            },
            radiance: Fvec4 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
                w: inner.cos(),
            },
            shadow: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            spot: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
                w: if spot { outer.cos() } else { -1.0 },
            },
            spot_right: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            spot_up: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
        }
    }

    #[test]
    fn cone_gap_telemetry_error_stays_calibrated() {
        let inners = [
            0.0001f64, 0.0003, 0.001, 0.003, 0.01, 0.03, 0.1, 0.3, 0.7, 1.2,
        ];
        let gaps = [0.0f64, 0.00001, 0.0001, 0.001, 0.01, 0.1, 0.5];
        for inner in inners {
            let mut worst = 0.0f32;
            for gap in gaps {
                let outer = inner + gap;
                if outer > std::f64::consts::FRAC_PI_2 {
                    continue;
                }
                let ci = (inner as f32).cos();
                let co = (outer as f32).cos();
                let shown = (co.acos() - ci.acos()).max(0.0);
                worst = worst.max((shown - gap as f32).abs());
            }
            let bound = if inner >= 0.1 {
                0.000_001
            } else if inner >= 0.01 {
                0.000_005
            } else {
                0.000_2
            };
            assert!(
                worst < bound,
                "inner {inner:e} telemetry error {worst:e} past {bound:e}",
            );
        }
        assert_eq!(spot_cone_gap(&[record(0.5, 0.4, true)]), Some(0.0));
    }

    #[test]
    fn spot_cone_gap_takes_the_minimum_over_spots() {
        assert_eq!(spot_cone_gap(&[]), None);
        assert_eq!(spot_cone_gap(&[record(0.1, 0.9, false)]), None);
        let gap = spot_cone_gap(&[record(0.1, 0.9, true), record(0.3, 0.8, true)]).expect("spots");
        assert!((gap - 0.5).abs() < 1e-6, "{gap}");
        let single = spot_cone_gap(&[record(0.25, 0.75, true)]).expect("one spot");
        assert!((single - 0.5).abs() < 1e-6, "{single}");
    }
}

use super::*;
use crate::renderer::scene::Uploads;

impl Renderer {
    pub(super) fn ensure_hzb(&mut self, width: u32, height: u32, vertical: f32) {
        if self
            .hzb
            .as_ref()
            .is_some_and(|hzb| hzb.holds(width, height))
        {
            return;
        }
        self.hzb = Some(Hzb::new(
            &self.device,
            &self.queue,
            self.hzb_pipelines(),
            &self.hzb_sampler,
            width,
            height,
            vertical,
        ));
        self.history = None;
    }

    fn hzb_pipelines(&self) -> HzbPipelines<'_> {
        HzbPipelines {
            base: &self.hzb_base,
            reduce: &self.hzb_reduce,
        }
    }

    pub(super) fn upload(
        &mut self,
        uploads: &Uploads<'_>,
        records: &[BatchRecord],
        record_runs: &[std::ops::Range<u32>],
        slots: u32,
    ) -> Result<bool, RenderFailure> {
        let mut at = 0;
        for run in uploads.runs {
            let count = (run.end - run.start) as usize;
            self.instance_buffer.buffer().write_at(
                &self.queue,
                u64::from(run.start) * INSTANCE_BYTES,
                bytemuck::cast_slice(&uploads.records[at..at + count]),
            );
            at += count;
        }
        let argument_bytes = (records.len().max(1) as u64) * ARGUMENT_BYTES;
        self.depth_visible
            .fit(&self.device, &self.queue, u64::from(slots) * INDEX_BYTES)
            .map_err(|failure| {
                crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        self.depth_arguments
            .fit(&self.device, &self.queue, argument_bytes)
            .map_err(|failure| {
                crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        self.main_visible
            .fit(&self.device, &self.queue, u64::from(slots) * INDEX_BYTES)
            .map_err(|failure| {
                crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        self.main_arguments
            .fit(&self.device, &self.queue, argument_bytes)
            .map_err(|failure| {
                crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        self.batch_bases
            .fit(
                &self.device,
                &self.queue,
                records.len() as u64 * BATCH_BYTES,
            )
            .map_err(|failure| {
                crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        for run in record_runs {
            self.batch_bases.buffer().write_at(
                &self.queue,
                u64::from(run.start) * BATCH_BYTES,
                bytemuck::cast_slice(&records[run.start as usize..run.end as usize]),
            );
        }
        let alignment = self.device.binding_alignment().max(WORD_BYTES);
        let visible_span = (u64::from(slots.max(1)) * INDEX_BYTES).next_multiple_of(alignment);
        self.shadow_visible_span = visible_span;
        let visible = self
            .shadow_visible
            .fit(
                &self.device,
                &self.queue,
                visible_span * crate::renderer::vsm::SHADOW_BATCH as u64,
            )
            .map_err(|failure| {
                crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        let span = argument_bytes.next_multiple_of(alignment);
        let relaid = self.shadow_span != 0 && self.shadow_span != span;
        self.shadow_span = span;
        let arguments = self
            .shadow_arguments
            .fit(
                &self.device,
                &self.queue,
                span * crate::renderer::vsm::SHADOW_BATCH as u64,
            )
            .map_err(|failure| {
                crate::failure::submission_failure(&self.device, SubmitPoint::Frame, failure)
            })?;
        Ok(visible || arguments || relaid)
    }
}

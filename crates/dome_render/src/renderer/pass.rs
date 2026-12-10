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

    pub(super) fn cascade_hzb_levels(
        &mut self,
        cascades: &[Cascade; CASCADE_COUNT as usize],
        vertical: f32,
    ) -> [u32; CASCADE_COUNT as usize] {
        if self
            .cascade_hzb
            .as_ref()
            .is_none_or(|held| !held.holds(cascades, vertical))
        {
            self.cascade_hzb = Some(CascadeHzb::new(
                &self.device,
                &self.queue,
                self.hzb_pipelines(),
                &self.hzb_sampler,
                cascades,
                vertical,
            ));
        }
        let held = self
            .cascade_hzb
            .as_ref()
            .expect("a cascade pyramid set answers the shape it holds");
        std::array::from_fn(|cascade| held.levels(cascade as u32))
    }

    pub(super) fn upload(
        &mut self,
        uploads: &Uploads<'_>,
        records: &[BatchRecord],
        record_runs: &[std::ops::Range<u32>],
        slots: u32,
    ) -> bool {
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
            .fit(&self.device, &self.queue, u64::from(slots) * INDEX_BYTES);
        self.depth_arguments
            .fit(&self.device, &self.queue, argument_bytes);
        self.main_visible
            .fit(&self.device, &self.queue, u64::from(slots) * INDEX_BYTES);
        self.main_arguments
            .fit(&self.device, &self.queue, argument_bytes);
        self.batch_bases.fit(
            &self.device,
            &self.queue,
            records.len() as u64 * BATCH_BYTES,
        );
        for run in record_runs {
            self.batch_bases.buffer().write_at(
                &self.queue,
                u64::from(run.start) * BATCH_BYTES,
                bytemuck::cast_slice(&records[run.start as usize..run.end as usize]),
            );
        }
        let cascade_visible = u64::from(CASCADE_COUNT) * u64::from(slots) * INDEX_BYTES;
        let visible = self
            .shadow_visible
            .fit(&self.device, &self.queue, cascade_visible);
        let rest_visible = self
            .shadow_rest_visible
            .fit(&self.device, &self.queue, cascade_visible);
        let alignment = self.device.binding_alignment().max(WORD_BYTES);
        let span = argument_bytes.next_multiple_of(alignment);
        let relaid = self.shadow_span != 0 && self.shadow_span != span;
        self.shadow_span = span;
        let cascade_arguments = u64::from(CASCADE_COUNT) * span;
        let arguments = self
            .shadow_arguments
            .fit(&self.device, &self.queue, cascade_arguments);
        let rest_arguments =
            self.shadow_rest_arguments
                .fit(&self.device, &self.queue, cascade_arguments);
        visible || rest_visible || arguments || rest_arguments || relaid
    }
}

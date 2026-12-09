use super::*;
use crate::arguments::{Arguments, write_runs};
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
            &self.hzb_reduce,
            &self.hzb_sampler,
            width,
            height,
            vertical,
        ));
    }

    pub(super) fn upload(
        &mut self,
        uploads: &Uploads<'_>,
        arguments: &Arguments,
        bases: &[u32],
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
        let words: &[u8] = bytemuck::cast_slice(arguments.words());
        self.depth_visible
            .fit(&self.device, &self.queue, u64::from(slots) * INDEX_BYTES);
        self.depth_arguments
            .fit(&self.device, &self.queue, words.len() as u64);
        self.depth_arguments.buffer().write(&self.queue, words);
        self.main_visible
            .fit(&self.device, &self.queue, u64::from(slots) * INDEX_BYTES);
        self.main_arguments
            .fit(&self.device, &self.queue, words.len() as u64);
        self.main_arguments.buffer().write(&self.queue, words);
        self.batch_bases
            .fit(&self.device, &self.queue, bases.len() as u64 * INDEX_BYTES);
        self.batch_bases
            .buffer()
            .write(&self.queue, bytemuck::cast_slice(bases));
        let visible = self.shadow_visible.fit(
            &self.device,
            &self.queue,
            u64::from(CASCADE_COUNT) * u64::from(slots) * INDEX_BYTES,
        );
        let alignment = self.device.binding_alignment().max(WORD_BYTES);
        let span = (words.len() as u64).next_multiple_of(alignment);
        let relaid = self.shadow_span != 0 && self.shadow_span != span;
        self.shadow_span = span;
        let arguments =
            self.shadow_arguments
                .fit(&self.device, &self.queue, u64::from(CASCADE_COUNT) * span);
        visible || arguments || relaid
    }

    pub(super) fn patch_shadow_arguments(&self, arguments: &Arguments) {
        for cascade in 0..CASCADE_COUNT {
            write_runs(
                &self.queue,
                self.shadow_arguments.buffer(),
                u64::from(cascade) * self.shadow_span,
                arguments,
            );
        }
    }

    pub(super) fn write_shadow_arguments(&self, arguments: &Arguments, cascade: u32) {
        self.shadow_arguments.buffer().write_at(
            &self.queue,
            u64::from(cascade) * self.shadow_span,
            bytemuck::cast_slice(arguments.words()),
        );
    }
}

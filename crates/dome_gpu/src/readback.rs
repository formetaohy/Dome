use crate::buffer::GpuBuffer;
use crate::context::Device;
use crate::failure::GpuFailure;
use crate::texture::Texture;
use std::sync::{Arc, Mutex};

enum Stage {
    Free,
    Staged,
    Mapped,
}

pub struct Readback {
    device: Device,
    buffer: GpuBuffer,
    stage: Stage,
    mapped: Arc<Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>,
}

impl Readback {
    pub fn new(device: &Device, label: &str, bytes: u64) -> Self {
        let buffer = GpuBuffer::new(
            device,
            label,
            bytes.max(4),
            crate::BufferUsages::COPY_DST | crate::BufferUsages::MAP_READ,
        );
        Self {
            device: device.clone(),
            buffer,
            stage: Stage::Free,
            mapped: Arc::new(Mutex::new(None)),
        }
    }

    pub fn fit(&mut self, bytes: u64) {
        if bytes <= self.buffer.size() {
            return;
        }
        assert!(
            matches!(self.stage, Stage::Free),
            "a readback grows between its copy and its collection",
        );
        self.buffer = GpuBuffer::new(
            &self.device,
            "dome readback",
            bytes,
            crate::BufferUsages::COPY_DST | crate::BufferUsages::MAP_READ,
        );
    }

    pub fn copy(&mut self, submission: &mut crate::Submission, source: &GpuBuffer, bytes: u64) {
        assert!(
            matches!(self.stage, Stage::Free),
            "a readback stages one copy before it is collected",
        );
        assert!(
            bytes > 0 && bytes <= self.buffer.size(),
            "a readback of {} bytes copies {bytes}",
            self.buffer.size(),
        );
        submission.copy(source, 0, &self.buffer, 0, bytes);
        self.stage = Stage::Staged;
    }

    pub fn copy_texture(&mut self, submission: &mut crate::Submission, source: &Texture) {
        assert!(
            matches!(self.stage, Stage::Free),
            "a readback stages one copy before it is collected",
        );
        assert!(
            source.readback_bytes() <= self.buffer.size(),
            "a readback of {} bytes copies a texture of {}",
            self.buffer.size(),
            source.readback_bytes(),
        );
        submission.copy_texture(source, &self.buffer, 0);
        self.stage = Stage::Staged;
    }

    pub fn begin(&mut self) {
        assert!(
            matches!(self.stage, Stage::Staged),
            "a readback maps the submission its copy belongs to",
        );
        self.mapped
            .lock()
            .expect("a readback mapping is never poisoned")
            .take();
        let mapped = Arc::clone(&self.mapped);
        self.buffer
            .native()
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                *mapped.lock().expect("a readback mapping is never poisoned") = Some(result);
            });
        self.stage = Stage::Mapped;
    }

    pub fn take(&mut self) -> Result<Option<Vec<u8>>, GpuFailure> {
        if !matches!(self.stage, Stage::Mapped) {
            return Ok(None);
        }
        self.device
            .native()
            .poll(wgpu::PollType::Poll)
            .map_err(|error| self.device.raise(format!("a readback polls: {error}")))?;
        let done = self
            .mapped
            .lock()
            .expect("a readback mapping is never poisoned")
            .is_some();
        if !done {
            return Ok(None);
        }
        let result = self
            .mapped
            .lock()
            .expect("a readback mapping is never poisoned")
            .take()
            .expect("a mapped readback answers its mapping");
        result.map_err(|error| self.device.raise(format!("a readback maps: {error}")))?;
        let bytes = self
            .buffer
            .native()
            .slice(..)
            .get_mapped_range()
            .map_err(|error| {
                self.device
                    .raise(format!("a mapped readback yields its bytes: {error}"))
            })?
            .to_vec();
        self.buffer.native().unmap();
        self.stage = Stage::Free;
        Ok(Some(bytes))
    }
}

use crate::buffer::GpuBuffer;
use crate::context::{Device, Queue};
use crate::failure::GpuFailure;
use crate::texture::Texture;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

enum Stage {
    Free,
    Staged,
    Mapped { submission: wgpu::SubmissionIndex },
}

pub struct Readback {
    device: Device,
    buffer: GpuBuffer,
    copied: u64,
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
            copied: 0,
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
        self.copied = bytes;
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
        self.copied = source.readback_bytes();
        self.stage = Stage::Staged;
    }

    pub fn begin(&mut self, submission: wgpu::SubmissionIndex) {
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
        self.stage = Stage::Mapped { submission };
    }

    pub fn submission(&self) -> Option<&wgpu::SubmissionIndex> {
        match &self.stage {
            Stage::Mapped { submission } => Some(submission),
            _ => None,
        }
    }

    pub fn free(&self) -> bool {
        matches!(self.stage, Stage::Free)
    }

    pub fn staged(&self) -> bool {
        matches!(self.stage, Stage::Staged)
    }

    pub fn ready(&mut self) -> Result<bool, GpuFailure> {
        if !matches!(self.stage, Stage::Mapped { .. }) {
            return Ok(false);
        }
        self.device
            .native()
            .poll(wgpu::PollType::Poll)
            .map_err(|error| self.device.raise(format!("a readback polls: {error}")))?;
        Ok(self
            .mapped
            .lock()
            .expect("a readback mapping is never poisoned")
            .is_some())
    }

    pub fn take(&mut self) -> Result<Option<Vec<u8>>, GpuFailure> {
        if !self.ready()? {
            return Ok(None);
        }
        let result = self
            .mapped
            .lock()
            .expect("a readback mapping is never poisoned")
            .take()
            .expect("a mapped readback answers its mapping");
        result.map_err(|error| self.device.raise(format!("a readback maps: {error}")))?;
        assert!(
            self.copied > 0,
            "a collected readback answers the copy it staged",
        );
        let bytes = self
            .buffer
            .native()
            .slice(..self.copied)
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

pub struct Readbacks {
    device: Device,
    free: Vec<Readback>,
    queue: VecDeque<Readback>,
}

impl Readbacks {
    pub fn new(device: &Device) -> Self {
        Self {
            device: device.clone(),
            free: Vec::new(),
            queue: std::collections::VecDeque::new(),
        }
    }

    pub fn acquire(&mut self, label: &str, bytes: u64) -> Readback {
        let readback = match self.free.pop() {
            Some(mut held) => {
                held.fit(bytes);
                held
            }
            None => Readback::new(&self.device, label, bytes),
        };
        assert!(
            readback.free(),
            "the pool lends a readback it has not collected",
        );
        readback
    }

    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    pub fn submit(&mut self, readback: Readback) {
        assert!(
            readback.staged(),
            "the pool submits a readback its copy has been recorded",
        );
        self.queue.push_back(readback);
    }

    pub fn submitted(&mut self, submission: &wgpu::SubmissionIndex) {
        let mut pending = Vec::new();
        for mut readback in self.queue.drain(..) {
            if readback.submission().is_none() {
                readback.begin(submission.clone());
            }
            pending.push(readback);
        }
        self.queue.extend(pending);
    }

    pub fn drain(&mut self) -> usize {
        let mut drained = 0;
        while self
            .queue
            .front_mut()
            .is_some_and(|held| held.ready().unwrap_or_else(|failure| panic!("{failure}")))
        {
            let mut readback = self
                .queue
                .pop_front()
                .expect("a drained readback stands at the front of its queue");
            match readback.take() {
                Ok(Some(_)) => {
                    drained += 1;
                    self.free.push(readback);
                }
                Ok(None) => {
                    self.queue.push_front(readback);
                    break;
                }
                Err(failure) => panic!("{failure}"),
            }
        }
        drained
    }

    pub fn take(&mut self) -> Option<Vec<u8>> {
        let mut readback = self.queue.pop_front()?;
        match readback.take() {
            Ok(Some(bytes)) => {
                self.free.push(readback);
                Some(bytes)
            }
            Ok(None) => {
                self.queue.push_front(readback);
                None
            }
            Err(failure) => panic!("{failure}"),
        }
    }

    pub fn wait_next(&mut self, queue: &Queue) -> Vec<u8> {
        let mut readback = self
            .queue
            .pop_front()
            .expect("a waited readback was submitted to the pool");
        let submission = readback
            .submission()
            .cloned()
            .expect("a waited readback was mapped by its submission");
        queue
            .wait(submission, crate::READBACK_TIMEOUT)
            .unwrap_or_else(|failure| panic!("{failure}"));
        match readback.take() {
            Ok(Some(bytes)) => {
                self.free.push(readback);
                bytes
            }
            Ok(None) => panic!("a readback whose submission completed stays unmapped"),
            Err(failure) => panic!("{failure}"),
        }
    }

    pub fn front_ready(&mut self) -> bool {
        match self.queue.front_mut() {
            Some(readback) => readback
                .ready()
                .unwrap_or_else(|failure| panic!("{failure}")),
            None => false,
        }
    }

    pub fn discard(&mut self) {
        self.queue.clear();
    }
}

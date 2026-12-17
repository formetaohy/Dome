use crate::buffer::GpuBuffer;
use crate::command::Submission;
use crate::commit::{Committed, SubmissionId};
use crate::context::{Device, Queue};
use crate::failure::GpuFailure;
use crate::texture::Texture;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

enum Stage {
    Free,
    Staged { owner: SubmissionId },
    Mapped { commit: Committed },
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

    pub fn copy(&mut self, submission: &mut Submission, source: &GpuBuffer, bytes: u64) {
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
        self.stage = Stage::Staged {
            owner: submission.id(),
        };
    }

    pub fn copy_texture(&mut self, submission: &mut Submission, source: &Texture) {
        self.copy_textures(submission, &[source]);
    }

    pub fn copy_textures(&mut self, submission: &mut Submission, sources: &[&Texture]) {
        assert!(
            matches!(self.stage, Stage::Free),
            "a readback stages one copy before it is collected",
        );
        assert!(
            !sources.is_empty(),
            "a readback copies at least one texture",
        );
        let slot = |texture: &Texture| {
            texture
                .readback_bytes()
                .next_multiple_of(Texture::READBACK_ALIGNMENT)
        };
        let total = sources
            .iter()
            .map(|source| slot(source))
            .fold(0u64, u64::saturating_add);
        self.fit(total);
        let mut offset = 0u64;
        for source in sources {
            assert!(
                source.readback_bytes() <= self.buffer.size() - offset,
                "a readback of {} bytes copies a texture of {}",
                self.buffer.size(),
                source.readback_bytes(),
            );
            submission.copy_texture(source, &self.buffer, offset);
            offset += slot(source);
        }
        self.copied = total;
        self.stage = Stage::Staged {
            owner: submission.id(),
        };
    }

    pub fn commit(&mut self, committed: &Committed) {
        let Stage::Staged { owner } = self.stage else {
            panic!("a readback commits the copy it staged");
        };
        assert!(
            owner == committed.id(),
            "a readback staged for submission {} commits against {}",
            owner.get(),
            committed.id().get(),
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
        self.stage = Stage::Mapped {
            commit: committed.clone(),
        };
    }

    pub fn owner(&self) -> Option<SubmissionId> {
        match &self.stage {
            Stage::Staged { owner } => Some(*owner),
            Stage::Mapped { commit } => Some(commit.id()),
            Stage::Free => None,
        }
    }

    pub fn submission(&self) -> Option<&wgpu::SubmissionIndex> {
        match &self.stage {
            Stage::Mapped { commit } => Some(commit.index()),
            _ => None,
        }
    }

    pub fn free(&self) -> bool {
        matches!(self.stage, Stage::Free)
    }

    pub fn staged(&self) -> bool {
        matches!(self.stage, Stage::Staged { .. })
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
            queue: VecDeque::new(),
        }
    }

    pub fn acquire(&mut self, label: &str, bytes: u64) -> Readback {
        self.prune();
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

    pub fn committed(&mut self, committed: &Committed) {
        let mut held = Vec::with_capacity(self.queue.len());
        while let Some(mut readback) = self.queue.pop_front() {
            if readback.staged() && readback.owner() == Some(committed.id()) {
                readback.commit(committed);
            }
            if !self.orphaned(&readback) {
                held.push(readback);
            }
        }
        self.queue.extend(held);
    }

    pub fn abandon(&mut self) {
        self.queue
            .pop_front()
            .expect("a pool abandons the readback standing at the front of its queue");
    }

    pub fn take(&mut self) -> Result<Option<Vec<u8>>, GpuFailure> {
        self.prune();
        let Some(mut readback) = self.queue.pop_front() else {
            return Ok(None);
        };
        match readback.take() {
            Ok(Some(bytes)) => {
                self.free.push(readback);
                Ok(Some(bytes))
            }
            Ok(None) => {
                self.queue.push_front(readback);
                Ok(None)
            }
            Err(failure) => Err(failure),
        }
    }

    pub fn wait_next(&mut self, queue: &Queue) -> Result<Vec<u8>, GpuFailure> {
        self.prune();
        let mut readback = self
            .queue
            .pop_front()
            .expect("a waited readback was submitted to the pool");
        let submission = readback
            .submission()
            .cloned()
            .expect("a waited readback was mapped by its submission");
        queue.wait(submission, crate::READBACK_TIMEOUT)?;
        match readback.take() {
            Ok(Some(bytes)) => {
                self.free.push(readback);
                Ok(bytes)
            }
            Ok(None) => Err(queue
                .device()
                .raise("a readback whose submission completed stays unmapped")),
            Err(failure) => Err(failure),
        }
    }

    pub fn front_ready(&mut self) -> Result<bool, GpuFailure> {
        self.prune();
        match self.queue.front_mut() {
            Some(readback) => readback.ready(),
            None => Ok(false),
        }
    }

    pub fn discard(&mut self) {
        self.queue.clear();
    }

    fn prune(&mut self) {
        let mut held = Vec::with_capacity(self.queue.len());
        while let Some(readback) = self.queue.pop_front() {
            if !self.orphaned(&readback) {
                held.push(readback);
            }
        }
        self.queue.extend(held);
    }

    fn orphaned(&self, readback: &Readback) -> bool {
        match readback.owner() {
            Some(owner) => readback.staged() && !self.device.submission_open(owner),
            None => false,
        }
    }
}

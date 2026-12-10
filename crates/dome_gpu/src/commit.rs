use crate::context::Device;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct SubmissionId(u64);

impl SubmissionId {
    pub(crate) fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone)]
pub struct Committed {
    id: SubmissionId,
    index: wgpu::SubmissionIndex,
}

impl Committed {
    pub(crate) fn new(id: SubmissionId, index: wgpu::SubmissionIndex) -> Self {
        Self { id, index }
    }

    pub fn id(&self) -> SubmissionId {
        self.id
    }

    pub fn index(&self) -> &wgpu::SubmissionIndex {
        &self.index
    }

    pub fn submission(&self) -> wgpu::SubmissionIndex {
        self.index.clone()
    }
}

pub(crate) struct Ticket {
    device: Device,
    id: SubmissionId,
    armed: bool,
}

impl Ticket {
    pub(crate) fn open(device: &Device) -> Self {
        Self {
            id: device.open_submission(),
            device: device.clone(),
            armed: true,
        }
    }

    pub(crate) fn id(&self) -> SubmissionId {
        self.id
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
        self.device.close_submission(self.id);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.armed {
            self.device.close_submission(self.id);
        }
    }
}

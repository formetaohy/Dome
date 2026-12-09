use dome_gpu::{BufferUsages, Device, GpuBuffer, Queue, Submission};

const INITIAL_BYTES: u64 = 256;
const BLOCK_BYTES: u64 = 4096;

pub(crate) struct Growing {
    buffer: GpuBuffer,
    bytes: u64,
    label: &'static str,
    usage: BufferUsages,
}

impl Growing {
    pub(crate) fn new(device: &Device, label: &'static str, usage: BufferUsages) -> Self {
        Self::sized(device, label, usage, INITIAL_BYTES)
    }

    pub(crate) fn sized(
        device: &Device,
        label: &'static str,
        usage: BufferUsages,
        initial: u64,
    ) -> Self {
        let usage = usage | BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
        let bytes = initial.max(INITIAL_BYTES);
        Self {
            buffer: GpuBuffer::new(device, label, bytes, usage),
            bytes,
            label,
            usage,
        }
    }

    pub(crate) fn buffer(&self) -> &GpuBuffer {
        &self.buffer
    }

    pub(crate) fn fit(&mut self, device: &Device, queue: &Queue, bytes: u64) -> bool {
        if bytes <= self.bytes {
            return false;
        }
        let grown = bytes
            .next_multiple_of(BLOCK_BYTES)
            .max(self.bytes.saturating_mul(2));
        let buffer = GpuBuffer::new(device, self.label, grown, self.usage);
        let mut migration = Submission::new(device, "dome growing migration");
        migration.copy(&self.buffer, 0, &buffer, 0, self.bytes);
        migration
            .submit(queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
        self.buffer = buffer;
        self.bytes = grown;
        true
    }
}

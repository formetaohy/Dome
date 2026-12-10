use dome_gpu::{BufferUsages, Device, GpuBuffer, Queue, Submission};

const INITIAL_BYTES: u64 = 256;
const BLOCK_BYTES: u64 = 4096;
const IDLE_FRAMES: u32 = 240;
const SPARE: u64 = 4;

pub(crate) struct Growing {
    buffer: GpuBuffer,
    bytes: u64,
    label: &'static str,
    usage: BufferUsages,
    idle: u32,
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
            idle: 0,
        }
    }

    pub(crate) fn buffer(&self) -> &GpuBuffer {
        &self.buffer
    }

    pub(crate) fn fit(&mut self, device: &Device, queue: &Queue, bytes: u64) -> bool {
        if bytes > self.bytes {
            self.idle = 0;
            let grown = bytes
                .next_multiple_of(BLOCK_BYTES)
                .max(self.bytes.saturating_mul(2));
            return self.resize(device, queue, grown);
        }
        if self.bytes <= bytes.saturating_mul(SPARE) {
            self.idle = 0;
            return false;
        }
        self.idle += 1;
        if self.idle < IDLE_FRAMES {
            return false;
        }
        self.idle = 0;
        let held = bytes.next_multiple_of(BLOCK_BYTES).max(INITIAL_BYTES);
        if held >= self.bytes {
            return false;
        }
        self.resize(device, queue, held)
    }

    fn resize(&mut self, device: &Device, queue: &Queue, bytes: u64) -> bool {
        let carried = self.bytes.min(bytes);
        let buffer = GpuBuffer::new(device, self.label, bytes, self.usage);
        if carried > 0 {
            let mut migration = Submission::new(device, "dome growing migration");
            migration.copy(&self.buffer, 0, &buffer, 0, carried);
            migration
                .submit(queue)
                .unwrap_or_else(|failure| panic!("{failure}"));
        }
        self.buffer = buffer;
        self.bytes = bytes;
        true
    }
}

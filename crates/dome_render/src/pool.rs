use crate::abi::{
    OIT_CONTROL_WORDS, OIT_GROWTH, OIT_NODES_MAX, OIT_NODES_MIN, OIT_POOL_PIXELS,
    OIT_SHRINK_DIVISOR, OIT_SHRINK_FRAMES, OitNodeRecord,
};
use dome_gpu::{BufferBinding, BufferUsages, Device, GpuBuffer, Queue, Readback, Submission};
use std::mem::size_of;

pub(crate) const NODE_BYTES: u64 = size_of::<OitNodeRecord>() as u64;
pub(crate) const CONTROL_BYTES: u64 = OIT_CONTROL_WORDS as u64 * WORD_BYTES;
const WORD_BYTES: u64 = 4;
const CAPACITY_OFFSET: u64 = 2 * WORD_BYTES;
const FEEDBACK_BYTES: u64 = 2 * WORD_BYTES;

pub(crate) struct Pool {
    nodes: GpuBuffer,
    control: GpuBuffer,
    readback: Readback,
    capacity: u32,
    quiet: u32,
    inflight: bool,
    staged: bool,
}

impl Pool {
    pub(crate) fn new(device: &Device) -> Self {
        let usage = BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC;
        Self {
            nodes: GpuBuffer::new(device, "dome oit nodes", NODE_BYTES, usage),
            control: GpuBuffer::new(device, "dome oit control", CONTROL_BYTES, usage),
            readback: Readback::new(device, "dome oit feedback", FEEDBACK_BYTES),
            capacity: 0,
            quiet: 0,
            inflight: false,
            staged: false,
        }
    }

    pub(crate) fn ensure(&mut self, device: &Device, queue: &Queue, pixels: u32) {
        if self.capacity > 0 {
            return;
        }
        self.rebuild(device, queue, floor_of(device, pixels));
    }

    pub(crate) fn nodes(&self) -> BufferBinding<'_> {
        self.nodes.binding(0, self.nodes.size())
    }

    pub(crate) fn control(&self) -> BufferBinding<'_> {
        self.control.binding(0, CONTROL_BYTES)
    }

    pub(crate) fn control_buffer(&self) -> &GpuBuffer {
        &self.control
    }

    pub(crate) fn capacity(&self) -> u32 {
        self.capacity
    }

    pub(crate) fn reset(&self, submission: &mut Submission) {
        submission.clear(&self.control, 0, FEEDBACK_BYTES);
    }

    pub(crate) fn feedback(&mut self, submission: &mut Submission) {
        if self.inflight {
            return;
        }
        self.readback
            .copy(submission, &self.control, FEEDBACK_BYTES);
        self.inflight = true;
        self.staged = true;
    }

    pub(crate) fn submitted(&mut self) {
        if self.staged {
            self.readback.begin();
            self.staged = false;
        }
    }

    pub(crate) fn adapt(&mut self, device: &Device, queue: &Queue, pixels: u32) {
        if !self.inflight {
            return;
        }
        let Some(bytes) = self
            .readback
            .take()
            .unwrap_or_else(|failure| panic!("{failure}"))
        else {
            return;
        };
        self.inflight = false;
        let usage = u32::from_ne_bytes(bytes[..WORD_BYTES as usize].try_into().unwrap());
        let overflow = u32::from_ne_bytes(
            bytes[WORD_BYTES as usize..FEEDBACK_BYTES as usize]
                .try_into()
                .unwrap(),
        );
        if overflow > 0 {
            let ceiling = ceiling_of(device);
            let grown = self
                .capacity
                .saturating_mul(OIT_GROWTH)
                .min(ceiling)
                .max(floor_of(device, pixels));
            if grown > self.capacity {
                self.rebuild(device, queue, grown);
            }
            self.quiet = 0;
            return;
        }
        if usage.saturating_mul(OIT_SHRINK_DIVISOR) < self.capacity {
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
        }
        if self.quiet >= OIT_SHRINK_FRAMES {
            self.quiet = 0;
            let shrunk = (self.capacity / OIT_GROWTH).max(floor_of(device, pixels));
            if shrunk < self.capacity {
                self.rebuild(device, queue, shrunk);
            }
        }
    }

    fn rebuild(&mut self, device: &Device, queue: &Queue, capacity: u32) {
        let ceiling = ceiling_of(device);
        let capacity = capacity.clamp(1, ceiling);
        let usage = self.nodes.usage();
        self.nodes = GpuBuffer::new(
            device,
            "dome oit nodes",
            u64::from(capacity) * NODE_BYTES,
            usage,
        );
        self.capacity = capacity;
        let mut words = [0u8; (CAPACITY_OFFSET + WORD_BYTES) as usize];
        words[CAPACITY_OFFSET as usize..].copy_from_slice(&capacity.to_ne_bytes());
        self.control.write_at(queue, 0, &words);
    }
}

fn ceiling_of(device: &Device) -> u32 {
    let held = device.limits().max_storage_buffer_binding_size / NODE_BYTES;
    u32::try_from(held).unwrap_or(u32::MAX).min(OIT_NODES_MAX)
}

fn floor_of(device: &Device, pixels: u32) -> u32 {
    pixels
        .saturating_mul(OIT_POOL_PIXELS)
        .clamp(OIT_NODES_MIN, OIT_NODES_MAX)
        .min(ceiling_of(device))
        .max(1)
}

const _: () = assert!(
    NODE_BYTES == 16,
    "an oit node packs its four words beside the next one",
);
const _: () = assert!(
    CAPACITY_OFFSET + WORD_BYTES <= CONTROL_BYTES,
    "the control buffer holds the capacity beside its counters",
);

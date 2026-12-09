use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const CHANNELS: usize = 2;
const POOL_LIMIT: usize = 8;

struct Shared {
    samples: Box<[UnsafeCell<f32>]>,
    capacity: usize,
    read: AtomicUsize,
    write: AtomicUsize,
    closed: AtomicBool,
    handles: AtomicUsize,
}

unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Shared {
    fn new(capacity: usize) -> Self {
        let samples = (0..capacity * CHANNELS)
            .map(|_| UnsafeCell::new(0.0f32))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            samples,
            capacity,
            read: AtomicUsize::new(0),
            write: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            handles: AtomicUsize::new(2),
        }
    }

    fn reopen(&self) {
        self.read.store(0, Ordering::Relaxed);
        self.write.store(0, Ordering::Relaxed);
        self.closed.store(false, Ordering::Relaxed);
        self.handles.store(2, Ordering::Relaxed);
    }
}

static POOL: Mutex<Vec<Arc<Shared>>> = Mutex::new(Vec::new());

pub(crate) struct Producer {
    shared: Arc<Shared>,
}

pub(crate) struct Consumer {
    shared: Arc<Shared>,
}

pub(crate) fn channel(capacity: usize) -> (Producer, Consumer) {
    assert!(
        capacity > 0 && capacity.is_power_of_two(),
        "a frame queue of {capacity} frames holds no power of two",
    );
    let shared = {
        let mut pool = POOL.lock().unwrap_or_else(|poison| poison.into_inner());
        let held = pool
            .iter()
            .position(|held| held.capacity == capacity)
            .map(|at| pool.swap_remove(at));
        drop(pool);
        match held {
            Some(held) => {
                held.reopen();
                held
            }
            None => Arc::new(Shared::new(capacity)),
        }
    };
    (
        Producer {
            shared: Arc::clone(&shared),
        },
        Consumer { shared },
    )
}

fn recycle(shared: Arc<Shared>) {
    let mut pool = POOL.lock().unwrap_or_else(|poison| poison.into_inner());
    if pool.len() < POOL_LIMIT {
        pool.push(shared);
    }
}

fn release(shared: &Arc<Shared>) {
    if shared.handles.fetch_sub(1, Ordering::AcqRel) == 1 {
        recycle(Arc::clone(shared));
    }
}

impl Producer {
    pub(crate) fn write(&mut self, frames: &[[f32; 2]]) -> usize {
        let read = self.shared.read.load(Ordering::Acquire);
        let write = self.shared.write.load(Ordering::Relaxed);
        let free = self.shared.capacity - write.wrapping_sub(read);
        let count = free.min(frames.len());
        let mask = self.shared.capacity - 1;
        for (offset, frame) in frames[..count].iter().enumerate() {
            let at = (write.wrapping_add(offset) & mask) * CHANNELS;
            unsafe {
                *self.shared.samples[at].get() = frame[0];
                *self.shared.samples[at + 1].get() = frame[1];
            }
        }
        self.shared
            .write
            .store(write.wrapping_add(count), Ordering::Release);
        count
    }

    pub(crate) fn closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }
}

impl Drop for Producer {
    fn drop(&mut self) {
        release(&self.shared);
    }
}

impl Consumer {
    pub(crate) fn available(&self) -> u64 {
        let write = self.shared.write.load(Ordering::Acquire);
        let read = self.shared.read.load(Ordering::Relaxed);
        write.wrapping_sub(read) as u64
    }

    pub(crate) fn take(&mut self) -> Option<[f32; 2]> {
        let write = self.shared.write.load(Ordering::Acquire);
        let read = self.shared.read.load(Ordering::Relaxed);
        if read == write {
            return None;
        }
        let mask = self.shared.capacity - 1;
        let at = (read & mask) * CHANNELS;
        let frame = unsafe {
            [
                *self.shared.samples[at].get(),
                *self.shared.samples[at + 1].get(),
            ]
        };
        self.shared
            .read
            .store(read.wrapping_add(1), Ordering::Release);
        Some(frame)
    }
}

impl Drop for Consumer {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        release(&self.shared);
    }
}

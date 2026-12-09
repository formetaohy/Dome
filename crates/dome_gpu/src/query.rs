use crate::buffer::{BufferUsages, GpuBuffer};
use crate::command::Submission;
use crate::context::{Device, Queue};
use crate::failure::GpuFailure;
use crate::readback::Readback;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

const CAPACITY: u32 = 128;
const TICK_BYTES: u64 = std::mem::size_of::<u64>() as u64;
const NANOS_PER_SECOND: f64 = 1_000_000_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PassTime {
    pub label: &'static str,
    pub seconds: f64,
}

#[derive(Clone, Copy)]
pub struct PassTimestamps<'a> {
    set: &'a wgpu::QuerySet,
    start: Option<u32>,
    end: Option<u32>,
}

impl PassTimestamps<'_> {
    pub(crate) fn render_writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: self.set,
            beginning_of_pass_write_index: self.start,
            end_of_pass_write_index: self.end,
        }
    }

    pub(crate) fn compute_writes(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites {
            query_set: self.set,
            beginning_of_pass_write_index: self.start,
            end_of_pass_write_index: self.end,
        }
    }
}

pub struct Timing<'a> {
    timestamps: &'a Timestamps,
    at: usize,
}

impl<'a> Timing<'a> {
    pub fn begin(&self) -> PassTimestamps<'a> {
        let start = self.timestamps.spans.borrow()[self.at].start.get();
        PassTimestamps {
            set: &self.timestamps.set,
            start: Some(start),
            end: None,
        }
    }

    pub fn end(&self) -> PassTimestamps<'a> {
        let end = self.timestamps.claim();
        self.timestamps.spans.borrow()[self.at].end.set(Some(end));
        PassTimestamps {
            set: &self.timestamps.set,
            start: None,
            end: Some(end),
        }
    }

    pub fn whole(&self) -> PassTimestamps<'a> {
        let start = self.timestamps.spans.borrow()[self.at].start.get();
        let end = self.timestamps.claim();
        self.timestamps.spans.borrow()[self.at].end.set(Some(end));
        PassTimestamps {
            set: &self.timestamps.set,
            start: Some(start),
            end: Some(end),
        }
    }
}

struct Span {
    label: &'static str,
    start: Cell<u32>,
    end: Cell<Option<u32>>,
}

struct Held {
    label: &'static str,
    start: u32,
    end: u32,
}

struct HeldReadback {
    readback: Readback,
    spans: Vec<Held>,
    frame: u64,
    begun: bool,
}

pub struct Timestamps {
    device: Device,
    set: wgpu::QuerySet,
    resolve: GpuBuffer,
    readbacks: RefCell<VecDeque<HeldReadback>>,
    free: RefCell<Vec<Readback>>,
    retiring: RefCell<Vec<Readback>>,
    used: Cell<u32>,
    spans: RefCell<Vec<Span>>,
}

impl Timestamps {
    pub fn new(device: &Device) -> Self {
        assert!(
            device.features().contains(wgpu::Features::TIMESTAMP_QUERY),
            "a profiled device holds the timestamp queries it reads",
        );
        let set = device.native().create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("dome timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: CAPACITY,
        });
        let bytes = u64::from(CAPACITY) * TICK_BYTES;
        let resolve = GpuBuffer::new(
            device,
            "dome timestamp resolve",
            bytes,
            BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
        );
        Self {
            device: device.clone(),
            set,
            resolve,
            readbacks: RefCell::new(VecDeque::new()),
            free: RefCell::new(Vec::new()),
            retiring: RefCell::new(Vec::new()),
            used: Cell::new(0),
            spans: RefCell::new(Vec::new()),
        }
    }

    pub fn begin(&self) {
        self.used.set(0);
        self.spans.borrow_mut().clear();
        self.drain();
    }

    fn drain(&self) {
        let mut retiring = self.retiring.borrow_mut();
        if retiring.is_empty() {
            return;
        }
        let mut free = self.free.borrow_mut();
        let mut held = Vec::new();
        for mut readback in retiring.drain(..) {
            match readback.take() {
                Ok(Some(_)) => free.push(readback),
                _ => held.push(readback),
            }
        }
        *retiring = held;
    }

    pub fn pass(&self, label: &'static str) -> PassTimestamps<'_> {
        let start = self.claim();
        let end = self.claim();
        self.spans.borrow_mut().push(Span {
            label,
            start: Cell::new(start),
            end: Cell::new(Some(end)),
        });
        PassTimestamps {
            set: &self.set,
            start: Some(start),
            end: Some(end),
        }
    }

    pub fn open(&self, label: &'static str) -> Timing<'_> {
        let start = self.claim();
        let at = self.spans.borrow().len();
        self.spans.borrow_mut().push(Span {
            label,
            start: Cell::new(start),
            end: Cell::new(None),
        });
        Timing {
            timestamps: self,
            at,
        }
    }

    pub fn resolve(&self, submission: &mut Submission, frame: u64) {
        let used = self.used.get();
        if used == 0 {
            return;
        }
        let bytes = u64::from(used) * TICK_BYTES;
        let mut readback = self.free.borrow_mut().pop().unwrap_or_else(|| {
            Readback::new(
                &self.device,
                "dome timestamp readback",
                u64::from(CAPACITY) * TICK_BYTES,
            )
        });
        submission.resolve(&self.set, 0..used, &self.resolve);
        readback.copy(submission, &self.resolve, bytes);
        let spans = self
            .spans
            .borrow()
            .iter()
            .filter_map(|span| {
                span.end.get().map(|end| Held {
                    label: span.label,
                    start: span.start.get(),
                    end,
                })
            })
            .collect();
        self.readbacks.borrow_mut().push_back(HeldReadback {
            readback,
            spans,
            frame,
            begun: false,
        });
    }

    pub fn submitted(&self) {
        for held in self.readbacks.borrow_mut().iter_mut() {
            if !held.begun {
                held.readback.begin();
                held.begun = true;
                break;
            }
        }
    }

    pub fn discard(&self) {
        self.drain();
        let mut retiring = self.retiring.borrow_mut();
        for held in self.readbacks.borrow_mut().drain(..) {
            if held.begun {
                retiring.push(held.readback);
            } else {
                self.free.borrow_mut().push(held.readback);
            }
        }
        drop(retiring);
        self.begin();
    }

    pub fn take(&self, queue: &Queue) -> Result<Option<(u64, Vec<PassTime>)>, GpuFailure> {
        assert!(
            self.device.same(queue.device()),
            "a queue reads the timestamps of another device"
        );
        let Some(mut held) = self.readbacks.borrow_mut().pop_front() else {
            return Ok(None);
        };
        if !held.begun {
            self.readbacks.borrow_mut().push_front(held);
            return Ok(None);
        }
        let Some(ticks) = held.readback.take()? else {
            self.readbacks.borrow_mut().push_front(held);
            return Ok(None);
        };
        let period = f64::from(queue.native().get_timestamp_period());
        let mut times = Vec::with_capacity(held.spans.len());
        for span in &held.spans {
            let first = tick(&ticks, span.start);
            let last = tick(&ticks, span.end);
            assert!(
                last >= first,
                "a profiled span {} counts {last} ticks past the {first} it starts on",
                span.label,
            );
            times.push(PassTime {
                label: span.label,
                seconds: (last - first) as f64 * period / NANOS_PER_SECOND,
            });
        }
        let frame = held.frame;
        self.free.borrow_mut().push(held.readback);
        Ok(Some((frame, times)))
    }

    fn claim(&self) -> u32 {
        let index = self.used.get();
        assert!(
            index < CAPACITY,
            "a profiled frame writes at most {CAPACITY} timestamps",
        );
        self.used.set(index + 1);
        index
    }
}

fn tick(ticks: &[u8], index: u32) -> u64 {
    let at = index as usize * TICK_BYTES as usize;
    u64::from_ne_bytes(
        ticks[at..at + TICK_BYTES as usize]
            .try_into()
            .expect("a timestamp spans the eight bytes it reads"),
    )
}

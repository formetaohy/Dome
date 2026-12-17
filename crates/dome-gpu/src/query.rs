use crate::buffer::{BufferUsages, GpuBuffer};
use crate::command::Submission;
use crate::commit::Committed;
use crate::context::{Device, Queue};
use crate::failure::GpuFailure;
use crate::readback::Readbacks;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

const CAPACITY: u32 = 128;
const PENDING: usize = 8;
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
    spans: Vec<Held>,
    frame: u64,
}

pub struct Timestamps {
    device: Device,
    set: wgpu::QuerySet,
    resolve: GpuBuffer,
    readbacks: RefCell<Readbacks>,
    frames: RefCell<VecDeque<HeldReadback>>,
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
            readbacks: RefCell::new(Readbacks::new(device)),
            frames: RefCell::new(VecDeque::new()),
            used: Cell::new(0),
            spans: RefCell::new(Vec::new()),
        }
    }

    pub fn begin(&self) {
        self.used.set(0);
        self.spans.borrow_mut().clear();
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
        self.align();
        while self.frames.borrow().len() >= PENDING {
            self.frames.borrow_mut().pop_front();
            self.readbacks.borrow_mut().abandon();
        }
        let bytes = u64::from(used) * TICK_BYTES;
        let mut readback = self
            .readbacks
            .borrow_mut()
            .acquire("dome timestamp readback", u64::from(CAPACITY) * TICK_BYTES);
        submission.resolve(&self.set, 0..used, &self.resolve);
        readback.copy(submission, &self.resolve, bytes);
        self.readbacks.borrow_mut().submit(readback);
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
        self.frames
            .borrow_mut()
            .push_back(HeldReadback { spans, frame });
    }

    pub fn committed(&self, committed: &Committed) {
        self.readbacks.borrow_mut().committed(committed);
    }

    pub fn discard(&self) {
        self.readbacks.borrow_mut().discard();
        self.frames.borrow_mut().clear();
        self.begin();
    }

    pub fn take_frame(
        &self,
        queue: &Queue,
        frame: u64,
    ) -> Result<Option<Vec<PassTime>>, GpuFailure> {
        assert!(
            self.device.same(queue.device()),
            "a queue reads the timestamps of another device"
        );
        self.align();
        loop {
            let Some(front) = self.frames.borrow().front().map(|held| held.frame) else {
                return Ok(Some(Vec::new()));
            };
            if front == frame {
                break;
            }
            if front > frame {
                return Ok(Some(Vec::new()));
            }
            if self.readbacks.borrow_mut().take()?.is_none() {
                return Ok(None);
            }
            self.frames.borrow_mut().pop_front();
        }
        let Some(ticks) = self.readbacks.borrow_mut().take()? else {
            return Ok(None);
        };
        let held = self
            .frames
            .borrow_mut()
            .pop_front()
            .expect("a collected timestamp frame was queued");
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
        Ok(Some(times))
    }

    fn align(&self) {
        while self.frames.borrow().len() > self.readbacks.borrow().pending() {
            self.frames.borrow_mut().pop_front();
        }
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

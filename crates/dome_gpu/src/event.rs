use std::collections::VecDeque;
use std::fmt::{self, Display, Formatter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuEvent {
    DeviceLost {
        reason: wgpu::DeviceLostReason,
        message: String,
    },
    SurfaceOutdated,
    SurfaceLost,
    Fault(String),
    Dropped {
        count: u64,
    },
}

impl GpuEvent {
    pub fn device_lost(&self) -> bool {
        matches!(self, Self::DeviceLost { .. })
    }

    pub fn fault(&self) -> Option<&str> {
        match self {
            Self::Fault(message) => Some(message),
            _ => None,
        }
    }
}

impl Display for GpuEvent {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceLost { reason, message } => {
                write!(out, "the graphics device is lost: {reason:?}: {message}")
            }
            Self::SurfaceOutdated => write!(out, "the present surface is outdated"),
            Self::SurfaceLost => write!(out, "the present surface is lost"),
            Self::Fault(message) => write!(out, "the graphics device fails: {message}"),
            Self::Dropped { count } => write!(
                out,
                "the graphics event log drops {count} events before a cursor reads them"
            ),
        }
    }
}

const LOG_CAPACITY: usize = 64;

#[derive(Default)]
struct Ledger {
    dropped: u64,
    notices: VecDeque<GpuEvent>,
    fault: Option<String>,
}

impl Ledger {
    fn cursor(&self) -> u64 {
        self.dropped + self.notices.len() as u64
    }

    fn hold(&mut self, event: GpuEvent) {
        if let Some(message) = event.fault() {
            if self.fault.is_none() {
                self.fault = Some(String::from(message));
            }
            return;
        }
        self.notices.push_back(event);
        if self.notices.len() > LOG_CAPACITY {
            let over = self.notices.len() - LOG_CAPACITY;
            self.notices.drain(..over);
            self.dropped += over as u64;
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct EventLog {
    log: Arc<Mutex<Ledger>>,
    lost: Arc<AtomicBool>,
}

impl EventLog {
    pub(crate) fn emit(&self, event: GpuEvent) {
        if event.device_lost() {
            self.lost.store(true, Ordering::SeqCst);
        }
        let mut log = self
            .log
            .lock()
            .expect("a graphics event log is never poisoned");
        if event.device_lost() && log.notices.iter().any(GpuEvent::device_lost) {
            return;
        }
        log.hold(event);
    }

    pub(crate) fn cursor(&self) -> GpuEventCursor {
        let next = {
            let log = self
                .log
                .lock()
                .expect("a graphics event log is never poisoned");
            log.cursor()
        };
        GpuEventCursor {
            log: self.clone(),
            next,
            fault: false,
            lost: false,
        }
    }

    pub(crate) fn device_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuCondition {
    Healthy,
    Lost,
    Fault(String),
}

pub struct GpuEventCursor {
    log: EventLog,
    next: u64,
    fault: bool,
    lost: bool,
}

impl GpuEventCursor {
    pub fn unhealthy(&self) -> bool {
        let log = self
            .log
            .log
            .lock()
            .expect("a graphics event log is never poisoned");
        self.log.device_lost() || (!self.fault && log.fault.is_some())
    }

    pub fn condition(&mut self) -> GpuCondition {
        let mut fault = None;
        for event in self.poll() {
            if event.device_lost() {
                return GpuCondition::Lost;
            }
            if let Some(message) = event.fault() {
                fault = Some(String::from(message));
            }
        }
        match fault {
            Some(message) => GpuCondition::Fault(message),
            None => GpuCondition::Healthy,
        }
    }

    pub fn poll(&mut self) -> Vec<GpuEvent> {
        let log = self
            .log
            .log
            .lock()
            .expect("a graphics event log is never poisoned");
        let start = self
            .next
            .saturating_sub(log.dropped)
            .min(log.notices.len() as u64);
        let mut unread = Vec::with_capacity(log.notices.len() - start as usize + 2);
        if log.dropped > self.next {
            unread.push(GpuEvent::Dropped {
                count: log.dropped - self.next,
            });
        }
        unread.extend(log.notices.range(start as usize..).cloned());
        self.next = log.cursor();
        if !self.fault
            && let Some(message) = &log.fault
        {
            self.fault = true;
            unread.push(GpuEvent::Fault(message.clone()));
        }
        if !self.lost && self.log.device_lost() {
            self.lost = true;
            if !unread.iter().any(GpuEvent::device_lost) {
                unread.push(
                    log.notices
                        .iter()
                        .find(|event| event.device_lost())
                        .cloned()
                        .unwrap_or_else(|| GpuEvent::DeviceLost {
                            reason: wgpu::DeviceLostReason::Unknown,
                            message: String::from("the device loss outlived the event log"),
                        }),
                );
            }
        }
        unread
    }
}

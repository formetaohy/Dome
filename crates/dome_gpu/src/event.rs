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
        }
    }
}

const LOG_CAPACITY: usize = 64;

#[derive(Default)]
struct Ledger {
    base: u64,
    events: Vec<GpuEvent>,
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
        if event.device_lost() && log.events.iter().any(GpuEvent::device_lost) {
            return;
        }
        log.events.push(event);
        if log.events.len() > LOG_CAPACITY {
            let dropped = log.events.len() - LOG_CAPACITY;
            log.events.drain(..dropped);
            log.base += dropped as u64;
        }
    }

    pub(crate) fn cursor(&self) -> GpuEventCursor {
        let next = {
            let log = self
                .log
                .lock()
                .expect("a graphics event log is never poisoned");
            log.base + log.events.len() as u64
        };
        GpuEventCursor {
            log: self.clone(),
            next,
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
    lost: bool,
}

impl GpuEventCursor {
    pub fn unhealthy(&self) -> bool {
        let log = self
            .log
            .log
            .lock()
            .expect("a graphics event log is never poisoned");
        self.log.device_lost()
            || self.next < log.base
            || log
                .events
                .iter()
                .skip(self.next.saturating_sub(log.base) as usize)
                .any(|event| event.fault().is_some())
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
        let dropped = log.base.saturating_sub(self.next);
        let start = self
            .next
            .saturating_sub(log.base)
            .min(log.events.len() as u64);
        let mut unread = log.events[start as usize..].to_vec();
        if dropped > 0 {
            unread.insert(
                0,
                GpuEvent::Fault(format!(
                    "the graphics event log drops {dropped} events before a cursor reads them",
                )),
            );
        }
        self.next = log.base + log.events.len() as u64;
        if !self.lost && self.log.device_lost() {
            self.lost = true;
            if !unread.iter().any(GpuEvent::device_lost) {
                unread.push(
                    log.events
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

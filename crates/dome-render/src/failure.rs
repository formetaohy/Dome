use dome_gpu::{Device, GpuFailure, SubmissionFailure};
use std::fmt::{self, Display, Formatter};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubmitPoint {
    Frame,
    Capture,
    Probe,
    Mip,
    Mesh,
    Palette,
    Pick,
    Environment,
    Atmosphere,
    Readback,
}

impl SubmitPoint {
    pub const ALL: [Self; 10] = [
        Self::Frame,
        Self::Capture,
        Self::Probe,
        Self::Mip,
        Self::Mesh,
        Self::Palette,
        Self::Pick,
        Self::Environment,
        Self::Atmosphere,
        Self::Readback,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Capture => "capture",
            Self::Probe => "probe",
            Self::Mip => "mip",
            Self::Mesh => "mesh",
            Self::Palette => "palette",
            Self::Pick => "pick",
            Self::Environment => "environment",
            Self::Atmosphere => "atmosphere",
            Self::Readback => "readback",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Frame => 0,
            Self::Capture => 1,
            Self::Probe => 2,
            Self::Mip => 3,
            Self::Mesh => 4,
            Self::Palette => 5,
            Self::Pick => 6,
            Self::Environment => 7,
            Self::Atmosphere => 8,
            Self::Readback => 9,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FailureStats {
    total: u64,
    points: [u64; SubmitPoint::ALL.len()],
    last_point: Option<SubmitPoint>,
    last_message: Option<String>,
}

impl FailureStats {
    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn count(&self, point: SubmitPoint) -> u64 {
        self.points[point.index()]
    }

    pub fn last_point(&self) -> Option<SubmitPoint> {
        self.last_point
    }

    pub fn last_message(&self) -> Option<&str> {
        self.last_message.as_deref()
    }

    pub(crate) fn record(&mut self, point: SubmitPoint, message: String) {
        self.total = self.total.saturating_add(1);
        let at = point.index();
        self.points[at] = self.points[at].saturating_add(1);
        self.last_point = Some(point);
        self.last_message = Some(message);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderFailure {
    point: SubmitPoint,
    failure: GpuFailure,
}

impl RenderFailure {
    pub(crate) fn new(point: SubmitPoint, failure: GpuFailure) -> Self {
        Self { point, failure }
    }

    pub fn point(&self) -> SubmitPoint {
        self.point
    }

    pub fn failure(&self) -> &GpuFailure {
        &self.failure
    }

    pub fn device_lost(&self) -> bool {
        self.failure.device_lost()
    }

    pub fn message(&self) -> String {
        self.failure.to_string()
    }

    pub fn into_gpu(self) -> GpuFailure {
        self.failure
    }
}

impl Display for RenderFailure {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        write!(out, "{}: {}", self.point.name(), self.failure)
    }
}

impl std::error::Error for RenderFailure {}

impl From<RenderFailure> for GpuFailure {
    fn from(value: RenderFailure) -> Self {
        match value.failure {
            GpuFailure::DeviceLost(message) => {
                GpuFailure::DeviceLost(format!("{message} ({})", value.point.name()))
            }
            GpuFailure::Fault(message) => {
                GpuFailure::Fault(format!("{message} ({})", value.point.name()))
            }
            other => other,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RenderState {
    #[default]
    Healthy,
    Failed(RenderFailure),
}

pub(crate) fn submission_failure(
    device: &Device,
    point: SubmitPoint,
    failure: SubmissionFailure,
) -> RenderFailure {
    let message = failure.to_string();
    if device.lost() {
        RenderFailure::new(point, GpuFailure::DeviceLost(message))
    } else {
        RenderFailure::new(point, GpuFailure::Fault(message))
    }
}

pub(crate) fn gpu_failure(
    device: &Device,
    point: SubmitPoint,
    failure: GpuFailure,
) -> RenderFailure {
    if device.lost() && !failure.device_lost() {
        RenderFailure::new(point, GpuFailure::DeviceLost(failure.to_string()))
    } else {
        RenderFailure::new(point, failure)
    }
}

pub(crate) fn message_failure(
    device: &Device,
    point: SubmitPoint,
    message: impl Into<String>,
) -> RenderFailure {
    let message = message.into();
    if device.lost() {
        RenderFailure::new(point, GpuFailure::DeviceLost(message))
    } else {
        RenderFailure::new(point, GpuFailure::Fault(message))
    }
}

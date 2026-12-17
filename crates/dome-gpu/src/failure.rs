use std::fmt::{self, Display, Formatter};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuFailure {
    SurfaceOutdated,
    SurfaceLost,
    SurfaceFormat,
    DeviceLost(String),
    Fault(String),
}

impl GpuFailure {
    pub fn device_lost(&self) -> bool {
        matches!(self, Self::DeviceLost(_))
    }
}

impl Display for GpuFailure {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::SurfaceOutdated => write!(
                out,
                "the present surface stays outdated after reconfiguring it"
            ),
            Self::SurfaceLost => write!(out, "the present surface stays lost after recreating it"),
            Self::SurfaceFormat => write!(out, "the present surface changes its format"),
            Self::DeviceLost(message) => {
                write!(out, "the graphics device is lost: {message}")
            }
            Self::Fault(message) => write!(out, "the graphics device fails: {message}"),
        }
    }
}

impl std::error::Error for GpuFailure {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmissionFailure {
    submission: String,
    pass: Option<String>,
    message: String,
}

impl SubmissionFailure {
    pub(crate) fn of(submission: &str, pass: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            submission: String::from(submission),
            pass: pass.map(String::from),
            message: message.into(),
        }
    }

    pub fn submission(&self) -> &str {
        &self.submission
    }

    pub fn pass(&self) -> Option<&str> {
        self.pass.as_deref()
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for SubmissionFailure {
    fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
        match &self.pass {
            Some(pass) => write!(
                out,
                "the {pass} pass of {} fails validation: {}",
                self.submission, self.message,
            ),
            None => write!(
                out,
                "{} fails validation: {}",
                self.submission, self.message,
            ),
        }
    }
}

impl std::error::Error for SubmissionFailure {}

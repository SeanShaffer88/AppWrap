//! Cooperative completion/cancellation state for one bounded Studio inspection.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanCancelReason {
    Requested,
    Deadline,
}

pub struct ScanControl {
    canceled: AtomicBool,
    started: Instant,
    timeout: Duration,
}

impl ScanControl {
    pub fn new(timeout: Duration) -> Self {
        Self {
            canceled: AtomicBool::new(false),
            started: Instant::now(),
            timeout,
        }
    }

    pub fn cancel(&self) {
        self.canceled.store(true, Ordering::Release);
    }

    pub fn reason(&self) -> Option<ScanCancelReason> {
        if self.canceled.load(Ordering::Acquire) {
            Some(ScanCancelReason::Requested)
        } else if self.started.elapsed() >= self.timeout {
            Some(ScanCancelReason::Deadline)
        } else {
            None
        }
    }

    pub(crate) fn check(&self) -> Result<(), ScanError> {
        self.reason()
            .map_or(Ok(()), |reason| Err(ScanError::Canceled(reason)))
    }
}

#[derive(Debug)]
pub(crate) enum ScanError {
    Canceled(ScanCancelReason),
    Failed(String),
}

impl From<String> for ScanError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<appwrap_core::Error> for ScanError {
    fn from(error: appwrap_core::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

//! One cooperative cancellation lifetime per build. A successful request and
//! the start of final publication are mutually exclusive.
use std::sync::atomic::{AtomicU8, Ordering};

use appwrap_core::{Error, Result};

const PREPARING: u8 = 0;
const CANCELED: u8 = 1;
const PUBLISHING: u8 = 2;

/// Share this control only with one build and its controller.
#[derive(Debug, Default)]
pub struct BuildControl(AtomicU8);

#[derive(Debug, PartialEq, Eq)]
pub enum CancelBuild {
    Requested,
    TooLate,
}

impl BuildControl {
    /// An accepted request prevents final publication, even if the build must
    /// finish a blocking read or a bounded vendor compiler invocation first.
    pub fn request_cancel(&self) -> CancelBuild {
        match self
            .0
            .compare_exchange(PREPARING, CANCELED, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) | Err(CANCELED) => CancelBuild::Requested,
            Err(_) => CancelBuild::TooLate,
        }
    }

    pub(crate) fn checkpoint(&self) -> Result<()> {
        match self.0.load(Ordering::Acquire) {
            PREPARING => Ok(()),
            CANCELED => Err(Error::Cancelled),
            _ => Err(Error::message(
                "build control has already been used for publication",
            )),
        }
    }

    pub(crate) fn enter_publication(&self) -> Result<()> {
        self.0
            .compare_exchange(PREPARING, PUBLISHING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|observed| {
                if observed == CANCELED {
                    Error::Cancelled
                } else {
                    Error::message("build control has already been used for publication")
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_racing_transition_wins() {
        for _ in 0..100 {
            let gate = BuildControl::default();
            let (published, cancel) = std::thread::scope(|scope| {
                let cancel = scope.spawn(|| gate.request_cancel());
                (gate.enter_publication(), cancel.join().unwrap())
            });
            match cancel {
                CancelBuild::Requested => assert!(matches!(published, Err(Error::Cancelled))),
                CancelBuild::TooLate => assert!(published.is_ok()),
            }
        }
    }
}

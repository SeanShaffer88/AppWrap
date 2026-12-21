//! Per-webview Studio request ownership with bounded active and early-cancel state.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use appwrap_service::source_inspection::ScanControl;
use serde::Serialize;

const MAX_ACTIVE: usize = 4;
const MAX_PENDING: usize = 32;
const EARLY_CANCEL_TTL: Duration = Duration::from_secs(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(30);

type Key = (String, String);

#[derive(Clone, Default)]
pub(crate) struct StudioSourceScans(Arc<Mutex<Registry>>);

#[derive(Default)]
struct Registry {
    active: HashMap<Key, Arc<ScanControl>>,
    pending: HashMap<Key, Instant>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CancelReply {
    Requested,
    Pending,
}

pub(crate) struct ScanLease {
    registry: StudioSourceScans,
    key: Key,
    pub(crate) control: Arc<ScanControl>,
}

fn key(owner: &str, scan_id: &str) -> Result<Key, String> {
    if scan_id.is_empty()
        || scan_id.len() > 64
        || !scan_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(
            "Use a new scan ID with 1–64 ASCII letters, digits, hyphens, or underscores.".into(),
        );
    }
    Ok((owner.into(), scan_id.into()))
}

impl StudioSourceScans {
    fn lock(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub(crate) fn begin(&self, owner: &str, scan_id: &str) -> Result<ScanLease, String> {
        let key = key(owner, scan_id)?;
        let now = Instant::now();
        let mut registry = self.lock();
        registry
            .pending
            .retain(|_, seen| now.saturating_duration_since(*seen) < EARLY_CANCEL_TTL);
        if registry.active.contains_key(&key) {
            return Err("That scan ID is already active. Use a new ID.".into());
        }
        if registry.active.len() >= MAX_ACTIVE {
            return Err("Several source scans are still active. Cancel them or wait, then try again with a new scan ID.".into());
        }
        let control = Arc::new(ScanControl::new(SCAN_TIMEOUT));
        if registry.pending.remove(&key).is_some() {
            control.cancel();
        }
        registry.active.insert(key.clone(), Arc::clone(&control));
        Ok(ScanLease {
            registry: self.clone(),
            key,
            control,
        })
    }

    pub(crate) fn cancel(&self, owner: &str, scan_id: &str) -> Result<CancelReply, String> {
        let key = key(owner, scan_id)?;
        let now = Instant::now();
        let mut registry = self.lock();
        registry
            .pending
            .retain(|_, seen| now.saturating_duration_since(*seen) < EARLY_CANCEL_TTL);
        if let Some(control) = registry.active.get(&key) {
            control.cancel();
            return Ok(CancelReply::Requested);
        }
        // An async inspect request can register after the cancel IPC. Remember
        // a short-lived signal, but never let an unbounded set grow.
        if registry.pending.contains_key(&key) {
            return Ok(CancelReply::Pending);
        }
        if registry.pending.len() >= MAX_PENDING {
            return Err(
                "Too many source cancellation requests are pending. Try again shortly.".into(),
            );
        }
        registry.pending.insert(key, now);
        Ok(CancelReply::Pending)
    }
}

impl Drop for ScanLease {
    fn drop(&mut self) {
        self.registry.lock().active.remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appwrap_service::source_inspection::ScanCancelReason;

    #[test]
    fn early_cancel_and_owner_scope() {
        let scans = StudioSourceScans::default();
        assert_eq!(scans.cancel("other", "one").unwrap(), CancelReply::Pending);
        let main = scans.begin("main", "one").unwrap();
        assert_eq!(main.control.reason(), None);
        let other = scans.begin("other", "one").unwrap();
        assert_eq!(other.control.reason(), Some(ScanCancelReason::Requested));
        assert_eq!(scans.cancel("main", "one").unwrap(), CancelReply::Requested);
        assert_eq!(main.control.reason(), Some(ScanCancelReason::Requested));
        assert!(scans.begin("main", "one").is_err());
        drop(main);
        assert_eq!(scans.begin("main", "one").unwrap().control.reason(), None);
    }

    #[test]
    fn registry_limits_ids_lifetimes_and_total_slots() {
        let scans = StudioSourceScans::default();
        for id in ["", "a b", "..", "ø"] {
            assert!(scans.cancel("main", id).is_err());
            assert!(scans.begin("main", id).is_err());
        }
        let mut leases: Vec<_> = (0..MAX_ACTIVE)
            .map(|i| scans.begin("main", &format!("active{i}")).unwrap())
            .collect();
        assert!(scans.begin("main", "overflow").is_err());
        leases.pop();
        for i in 0..MAX_PENDING {
            assert_eq!(
                scans.cancel("main", &format!("early{i}")).unwrap(),
                CancelReply::Pending
            );
        }
        assert!(scans.cancel("main", "overflow").is_err());
        let key = ("main".into(), "early0".into());
        scans
            .lock()
            .pending
            .insert(key, Instant::now() - EARLY_CANCEL_TTL);
        assert_eq!(
            scans.begin("main", "early0").unwrap().control.reason(),
            None
        );
        assert_eq!(scans.cancel("main", "new").unwrap(), CancelReply::Pending);
    }
}

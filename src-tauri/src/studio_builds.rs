//! Ownership and lifecycle for an interactive Studio build. Headless jobs are
//! not registered here, and output paths are never part of cancellation IPC.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use appwrap_compiler::{BuildControl, CancelBuild};
use serde::Serialize;
use tauri::Emitter;

type Active = Arc<Mutex<BTreeMap<String, (String, Arc<BuildControl>)>>>;

#[derive(Default)]
pub(crate) struct StudioBuilds(Active);

pub(crate) struct BuildLease {
    pub(crate) control: Arc<BuildControl>,
    registration: Option<(Active, String, String)>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Cancellation {
    Requested,
    TooLate,
    NotActive,
}

impl StudioBuilds {
    fn begin(&self, owner: &str, id: Option<&str>) -> Result<BuildLease, String> {
        let control = Arc::new(BuildControl::default());
        let registration = if let Some(id) = id {
            if !(1..=64).contains(&id.len())
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return Err("Invalid build identifier.".into());
            }
            let mut active = self.0.lock().map_err(|_| "Build registry unavailable.")?;
            if active.len() >= 4 || active.contains_key(owner) {
                return Err(
                    "This window already has a build, or all build slots are in use.".into(),
                );
            }
            active.insert(owner.into(), (id.into(), control.clone()));
            Some((self.0.clone(), owner.into(), id.into()))
        } else {
            None
        };
        Ok(BuildLease {
            control,
            registration,
        })
    }

    pub(crate) fn begin_for_window(
        &self,
        window: &tauri::WebviewWindow,
        id: Option<&str>,
    ) -> Result<BuildLease, String> {
        let lease = self.begin(window.label(), id)?;
        if let Some(id) = id {
            let _ = window.emit_to(
                tauri::EventTarget::webview_window(window.label()),
                "build://cancel-ready",
                id,
            );
        }
        Ok(lease)
    }

    pub(crate) fn cancel(&self, owner: &str, id: &str) -> Cancellation {
        let Some(control) = self.0.lock().ok().and_then(|active| {
            active
                .get(owner)
                .filter(|(registered, _)| registered == id)
                .map(|(_, control)| control.clone())
        }) else {
            return Cancellation::NotActive;
        };
        match control.request_cancel() {
            CancelBuild::Requested => Cancellation::Requested,
            CancelBuild::TooLate => Cancellation::TooLate,
        }
    }
}

impl Drop for BuildLease {
    fn drop(&mut self) {
        if let Some((active, owner, id)) = &self.registration {
            if let Ok(mut active) = active.lock() {
                if active
                    .get(owner)
                    .is_some_and(|(registered, _)| registered == id)
                {
                    active.remove(owner);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_is_owner_and_run_scoped() {
        let builds = StudioBuilds::default();
        let first = builds.begin("window-a", Some("sample-1")).unwrap();
        assert!(builds.begin("window-a", Some("sample-2")).is_err());
        assert_eq!(
            builds.cancel("window-b", "sample-1"),
            Cancellation::NotActive
        );
        assert_eq!(
            builds.cancel("window-a", "sample-2"),
            Cancellation::NotActive
        );
        assert_eq!(
            builds.cancel("window-a", "sample-1"),
            Cancellation::Requested
        );
        drop(first);
        let _second = builds.begin("window-a", Some("sample-2")).unwrap();
        assert_eq!(
            builds.cancel("window-a", "sample-1"),
            Cancellation::NotActive
        );
    }
}

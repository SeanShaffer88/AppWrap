//! Keep the desktop window native-hidden until its own renderer has selected
//! and laid out the correct mode. The transaction must not begin on a hidden
//! or partially initialized progress screen.
use appwrap_core::logging::{redact_diagnostic, RunLog};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, State, WebviewWindow};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Studio,
    Installer,
}

impl Mode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Studio => "compiler",
            Self::Installer => "installer",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Route {
    Studio,
    Welcome,
    Progress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Pending(Option<Route>),
    Prepared(Route),
    Presented(Route),
    Failed,
}

pub(crate) struct StartupWindow {
    pub(crate) mode: Mode,
    phase: Mutex<Phase>,
}

impl StartupWindow {
    pub(crate) fn new(mode: Mode) -> Self {
        Self {
            mode,
            phase: Mutex::new(Phase::Pending(
                (mode == Mode::Studio).then_some(Route::Studio),
            )),
        }
    }

    fn accepts(&self, route: Route, has_progress_offer: bool) -> bool {
        matches!(
            (self.mode, route, has_progress_offer),
            (Mode::Studio, Route::Studio, false)
                | (Mode::Installer, Route::Welcome, false)
                | (Mode::Installer, Route::Progress, true)
        )
    }

    pub(crate) fn record_package_route(&self, has_offer: bool) -> Result<(), String> {
        let mut phase = self.phase.lock().map_err(|_| "Startup state unavailable")?;
        if self.mode != Mode::Installer || *phase != Phase::Pending(None) {
            return Err("The package startup route has already been selected.".into());
        }
        *phase = Phase::Pending(Some(if has_offer {
            Route::Progress
        } else {
            Route::Welcome
        }));
        Ok(())
    }

    pub(crate) fn progress_presented(&self) -> bool {
        self.phase
            .lock()
            .is_ok_and(|phase| *phase == Phase::Presented(Route::Progress))
    }

    fn claim_failure(&self) -> bool {
        self.phase.lock().is_ok_and(|mut phase| {
            if matches!(*phase, Phase::Pending(_) | Phase::Prepared(_)) {
                *phase = Phase::Failed;
                true
            } else {
                false
            }
        })
    }
}

fn require_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("This is not the AppWrap startup window.".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn prepare_startup_window(
    route: Route,
    window: WebviewWindow,
    startup: State<'_, StartupWindow>,
    ui: State<'_, crate::UiState>,
) -> Result<(), String> {
    require_main(&window)?;
    let mut phase = startup
        .phase
        .lock()
        .map_err(|_| "Startup state unavailable")?;
    let has_offer = ui
        .progress_offer
        .lock()
        .map_err(|_| "Upgrade review unavailable")?
        .is_some();
    if *phase != Phase::Pending(Some(route)) || !startup.accepts(route, has_offer) {
        return Err("The startup view does not match this executable or upgrade review.".into());
    }
    if route == Route::Progress {
        // Set native compact bounds while still hidden. In particular, never
        // reveal at the Studio size and then shrink in front of the user.
        window
            .set_min_size(Some(tauri::LogicalSize::new(420.0, 230.0)))
            .map_err(|e| e.to_string())?;
        window
            .set_size(tauri::LogicalSize::new(500.0, 280.0))
            .map_err(|e| e.to_string())?;
        window.center().map_err(|e| e.to_string())?;
    }
    *phase = Phase::Prepared(route);
    Ok(())
}

#[tauri::command]
pub(crate) fn reveal_startup_window(
    route: Route,
    window: WebviewWindow,
    startup: State<'_, StartupWindow>,
) -> Result<(), String> {
    require_main(&window)?;
    let mut phase = startup
        .phase
        .lock()
        .map_err(|_| "Startup state unavailable")?;
    if *phase != Phase::Prepared(route) {
        return Err("The startup view was not prepared or is already presented.".into());
    }
    window.show().map_err(|e| e.to_string())?;
    *phase = Phase::Presented(route);
    Ok(())
}

fn report_failure(app: AppHandle, mode: Mode, reason: &str) {
    let _ = RunLog::default().write("startup", &redact_diagnostic(reason));
    let message = match mode {
        Mode::Studio => "AppWrap Studio could not initialize its workspace. Reopen Studio or repair Microsoft Edge WebView2 Runtime. See AppWrap's local log for details.",
        Mode::Installer => "Setup could not initialize this package. No installation was started. Re-download the installer from its publisher, or repair Microsoft Edge WebView2 Runtime. See AppWrap's local log for details.",
    };
    if !["APPWRAP_HEADLESS", "CI", "CONTINUOUS_INTEGRATION"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
        && appwrap_runtime::platform::is_interactive_desktop()
    {
        appwrap_runtime::webview::show_native_error(message);
    } else {
        eprintln!("{message}");
    }
    app.exit(1);
}

#[tauri::command]
pub(crate) fn startup_failed(
    window: WebviewWindow,
    app: AppHandle,
    startup: State<'_, StartupWindow>,
    reason: String,
) -> Result<(), String> {
    require_main(&window)?;
    if startup.claim_failure() {
        let mode = startup.mode;
        let reason: String = reason.chars().take(2048).collect();
        std::thread::spawn(move || report_failure(app, mode, &reason));
    }
    Ok(())
}

pub(crate) fn arm_watchdog(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(STARTUP_TIMEOUT);
        let mode = {
            let startup = app.state::<StartupWindow>();
            startup.claim_failure().then_some(startup.mode)
        };
        if let Some(mode) = mode {
            report_failure(
                app,
                mode,
                "Timed out waiting for the renderer to prepare and present the startup view.",
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_admission_is_mode_and_offer_scoped() {
        let studio = StartupWindow::new(Mode::Studio);
        let setup = StartupWindow::new(Mode::Installer);
        assert!(studio.accepts(Route::Studio, false));
        assert!(!studio.accepts(Route::Welcome, false));
        assert!(!studio.accepts(Route::Progress, true));
        assert!(setup.accepts(Route::Welcome, false));
        assert!(!setup.accepts(Route::Welcome, true));
        assert!(setup.accepts(Route::Progress, true));
        assert!(!setup.accepts(Route::Progress, false));
        assert!(!setup.accepts(Route::Studio, false));
        assert_eq!(*setup.phase.lock().unwrap(), Phase::Pending(None));
        assert!(setup.record_package_route(true).is_ok());
        assert_eq!(
            *setup.phase.lock().unwrap(),
            Phase::Pending(Some(Route::Progress))
        );
        assert!(setup.record_package_route(false).is_err());
        assert!(studio.record_package_route(false).is_err());
    }

    #[test]
    fn failure_is_one_shot_and_never_replaces_a_presented_window() {
        let pending = StartupWindow::new(Mode::Installer);
        assert!(pending.claim_failure());
        assert!(!pending.claim_failure());
        let prepared = StartupWindow::new(Mode::Installer);
        *prepared.phase.lock().unwrap() = Phase::Prepared(Route::Progress);
        assert!(!prepared.progress_presented());
        assert!(prepared.claim_failure());
        let presented = StartupWindow::new(Mode::Installer);
        *presented.phase.lock().unwrap() = Phase::Presented(Route::Progress);
        assert!(presented.progress_presented());
        assert!(!presented.claim_failure());
    }
}

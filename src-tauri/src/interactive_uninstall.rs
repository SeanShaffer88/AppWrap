//! Opt-in uninstall window. The existing CLI, Settings and MCP do not use it.

use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

use appwrap_core::logging::{redact_diagnostic, RunLog};
use appwrap_runtime::installer::{
    registered_user_uninstall_target, uninstall_with_progress, InteractiveUninstallTarget,
    UninstallProgress, UninstallSummary,
};
use appwrap_runtime::model::{EventSink, InstallEvent};
use appwrap_runtime::{platform, webview};
use tauri::{
    ipc::Channel, Manager, RunEvent, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};

const WINDOW: &str = "appwrap-uninstall";
const FLAG: &str = "--uninstall-ui";
const READY: u8 = 0;
const RUNNING: u8 = 1;
const DONE: u8 = 2;
const FAILED: u8 = 3;
const CANCELED: u8 = 4;

#[derive(Default)]
struct RemovalGate(AtomicU8);

impl RemovalGate {
    fn approve_once(&self) -> bool {
        self.0
            .compare_exchange(READY, RUNNING, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    #[cfg(test)]
    fn busy(&self) -> bool {
        self.0.load(Ordering::Acquire) == RUNNING
    }

    fn try_close(&self) -> bool {
        match self
            .0
            .compare_exchange(READY, CANCELED, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => true,
            Err(phase) => phase != RUNNING,
        }
    }

    fn finish(&self, success: bool) {
        self.0
            .store(if success { DONE } else { FAILED }, Ordering::Release);
    }

    fn failed(&self) -> bool {
        self.0.load(Ordering::Acquire) == FAILED
    }
}

struct Removal {
    target: InteractiveUninstallTarget,
    gate: RemovalGate,
}

struct UninstallLog(RunLog);

impl EventSink for UninstallLog {
    fn emit(&self, event: InstallEvent) {
        // Keep runtime messages in the existing local diagnostics. This
        // sink does not affect CLI log formatting, verbosity, or exit codes.
        if let InstallEvent::Log { level, message } = event {
            let _ = self.0.write(&level, &message);
        }
    }
}

pub(super) fn requested(arguments: &[String]) -> bool {
    arguments.iter().any(|argument| argument == FLAG)
}

fn valid_arguments(arguments: &[String]) -> bool {
    matches!(arguments, [argument] if argument == FLAG)
}

fn contains_headless_marker() -> bool {
    ["APPWRAP_HEADLESS", "CI", "CONTINUOUS_INTEGRATION"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
}

#[tauri::command]
fn uninstall_window_target(
    window: WebviewWindow,
    state: State<'_, Arc<Removal>>,
) -> Result<InteractiveUninstallTarget, String> {
    if window.label() != WINDOW {
        return Err("This is not the uninstall window.".into());
    }
    Ok(state.target.clone())
}

#[tauri::command]
async fn confirm_uninstall(
    window: WebviewWindow,
    state: State<'_, Arc<Removal>>,
    on_progress: Channel<UninstallProgress>,
) -> Result<UninstallSummary, String> {
    if window.label() != WINDOW || !state.gate.approve_once() {
        return Err("This removal request is not available.".into());
    }
    let app_id = state.target.app_id.clone();
    let work = tauri::async_runtime::spawn_blocking(move || {
        let sink = UninstallLog(RunLog::default());
        let _ = sink.0.write("info", "Interactive uninstall confirmed");
        match uninstall_with_progress(&app_id, &sink, &|progress| {
            // A disconnected display is not permission to stop removal or
            // alter the result. Progress never drives the controller.
            let _ = on_progress.send(progress);
        }) {
            Ok(summary) => Ok(summary),
            Err(error) => {
                let message = redact_diagnostic(&error.to_string());
                let _ = sink.0.write("error", &message);
                Err(message)
            }
        }
    });
    let result = work
        .await
        .map_err(|error| {
            let message = redact_diagnostic(&error.to_string());
            let _ =
                RunLog::default().write("error", &format!("Uninstall worker stopped: {message}"));
            "The uninstall worker stopped. Read the AppWrap log for details.".to_owned()
        })
        .and_then(|result| result);
    state.gate.finish(result.is_ok());
    result
}

#[tauri::command]
fn close_uninstall_window(
    window: WebviewWindow,
    state: State<'_, Arc<Removal>>,
) -> Result<(), String> {
    if window.label() != WINDOW || !state.gate.try_close() {
        return Err("Wait for removal to finish before closing this window.".into());
    }
    window.close().map_err(|error| error.to_string())
}

fn embedded_uninstall_page(url: &tauri::Url) -> bool {
    let local = matches!(
        (url.scheme(), url.host_str()),
        ("http" | "https", Some("tauri.localhost")) | ("tauri", Some("localhost"))
    );
    local && url.port().is_none() && url.path() == "/uninstall.html" && url.query().is_none()
}

fn fail(message: &str, show: bool) -> i32 {
    let message = redact_diagnostic(message);
    let _ = RunLog::default().write("error", &message);
    if show {
        webview::show_native_error(&message);
    }
    1
}

pub(super) fn run(arguments: &[String]) -> i32 {
    if contains_headless_marker() || !platform::is_interactive_desktop() {
        return fail("Interactive removal needs a Windows desktop. Use Installed Apps or the uninstall command.", false);
    }
    if !valid_arguments(arguments) || tauri::is_dev() {
        return fail("Open interactive removal from the installed AppWrap uninstaller, without other options.", true);
    }
    let target = match registered_user_uninstall_target() {
        Ok(target) => target,
        Err(error) => return fail(&error.to_string(), true),
    };
    if !platform::webview2_available() {
        return fail("The uninstall window needs WebView2. Remove the application from Windows Settings instead.", true);
    }

    let state = Arc::new(Removal {
        target,
        gate: RemovalGate::default(),
    });
    let mut context = crate::desktop_context();
    // Do not open Setup or a development-server page, even when desktop
    // application config includes them. No installer or Studio commands
    // are registered in this process.
    context.config_mut().app.windows.clear();
    context.config_mut().build.dev_url = None;
    let app = tauri::Builder::default()
        .manage(Arc::clone(&state))
        .invoke_handler(tauri::generate_handler![
            uninstall_window_target,
            confirm_uninstall,
            close_uninstall_window
        ])
        .setup(|app| {
            WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("uninstall.html".into()))
                .title("Uninstall")
                .inner_size(520.0, 400.0)
                .min_inner_size(400.0, 320.0)
                .center()
                .on_navigation(embedded_uninstall_page)
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if !window.state::<Arc<Removal>>().gate.try_close() {
                    api.prevent_close();
                }
            }
        })
        .build(context);
    match app {
        Ok(app) => {
            let exit = app.run_return(|handle, event| {
                if let RunEvent::ExitRequested { api, .. } = event {
                    if !handle.state::<Arc<Removal>>().gate.try_close() {
                        api.prevent_exit();
                    }
                }
            });
            if state.gate.failed() {
                1
            } else {
                exit
            }
        }
        Err(error) => fail(
            &format!("Could not open the uninstall window. Use Windows Settings. {error}"),
            true,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_new_exact_switch_enters_the_interactive_flow() {
        for args in [
            vec!["--cli", "uninstall", "--app-id", "fixture", "--silent"],
            vec!["--cli", "uninstall", "--app-id", "fixture"],
            vec!["--mcp"],
            vec!["--silent"],
            vec![],
        ] {
            let args: Vec<_> = args.into_iter().map(str::to_owned).collect();
            assert!(!requested(&args));
            assert!(!valid_arguments(&args));
        }
        let exact = [FLAG.to_owned()];
        assert!(requested(&exact));
        assert!(valid_arguments(&exact));
        assert!(!valid_arguments(&[FLAG.to_owned(), "other".into()]));
    }

    #[test]
    fn confirmation_is_single_use_and_a_running_removal_cannot_close() {
        let gate = RemovalGate::default();
        assert!(gate.try_close());
        assert!(!gate.approve_once()); // Closing won the race.
        let gate = RemovalGate::default();
        assert!(gate.approve_once());
        assert!(gate.busy());
        assert!(!gate.try_close());
        assert!(!gate.approve_once());
        gate.finish(false);
        assert!(!gate.busy());
        assert!(gate.failed());
        assert!(!gate.approve_once());
        assert!(gate.try_close());

        let gate = RemovalGate::default();
        assert!(gate.approve_once());
        gate.finish(true);
        assert!(!gate.busy());
        assert!(!gate.failed());
        assert!(!gate.approve_once());
    }

    #[test]
    fn navigation_cannot_open_setup_or_an_external_page() {
        for url in [
            "http://tauri.localhost/uninstall.html",
            "tauri://localhost/uninstall.html",
        ] {
            assert!(embedded_uninstall_page(&url.parse().unwrap()));
        }
        for url in [
            "http://localhost:1420/uninstall.html",
            "https://example.test/uninstall.html",
            "http://tauri.localhost/index.html",
            "http://tauri.localhost/uninstall.html?app_id=other",
            "http://tauri.localhost:99/uninstall.html",
        ] {
            assert!(!embedded_uninstall_page(&url.parse().unwrap()));
        }
    }
}

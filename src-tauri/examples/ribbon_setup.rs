//! Optional interactive front end for one pinned AppWrap Studio MSI.
//! No Studio, overlay, command-line install or arbitrary-package entry points.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "ribbon_setup/engine.rs"]
mod engine;

#[cfg(windows)]
fn main() {
    std::process::exit(setup::run());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("AppWrap Studio Setup requires Windows 11 x64.");
    std::process::exit(1633);
}

#[cfg(windows)]
mod setup {
    use super::engine;
    use appwrap_core::integrity::sha256_hex;
    use appwrap_runtime::{platform, webview};
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Arc,
    };
    use tauri::{
        ipc::Channel, Manager, RunEvent, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
        WindowEvent,
    };

    const WINDOW: &str = "studio-msi";
    const READY: i32 = -1;
    const RUNNING: i32 = -2;
    const CANCELLED: i32 = 1602;
    const FAILED: i32 = 1603;
    #[cfg(appwrap_setup_msi)]
    const PAYLOAD: (&[u8], &str) = (
        include_bytes!(env!("APPWRAP_SETUP_MSI")),
        env!("APPWRAP_SETUP_SHA256"),
    );
    #[cfg(not(appwrap_setup_msi))]
    const PAYLOAD: (&[u8], &str) = (&[], "");

    const PRODUCT: Option<&str> = option_env!("APPWRAP_SETUP_PRODUCT");

    struct Session {
        outcome: AtomicI32,
        cancel: AtomicBool,
    }

    impl Session {
        fn new() -> Self {
            Self {
                outcome: AtomicI32::new(READY),
                cancel: AtomicBool::new(false),
            }
        }

        fn transition(&self, next: i32) -> Result<i32, i32> {
            self.outcome
                .compare_exchange(READY, next, Ordering::AcqRel, Ordering::Acquire)
        }

        fn can_close(&self) -> bool {
            self.transition(CANCELLED) != Err(RUNNING)
        }

        fn identity_result(
            &self,
            result: Result<bool, String>,
        ) -> Result<(&'static str, bool), String> {
            // Only a pending choice can fail preflight. A close or a transaction
            // that won the race already owns the process exit status.
            let installed = result.inspect_err(|_| {
                let _ = self.transition(FAILED);
            })?;
            if self.outcome.load(Ordering::Acquire) != READY {
                return Err("The setup request is no longer available.".into());
            }
            Ok((env!("CARGO_PKG_VERSION"), installed))
        }
    }

    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Outcome {
        code: u32,
        cleanup_warning: Option<String>,
    }

    fn lock(path: &Path, directory: bool) -> Result<File, String> {
        const OPEN_REPARSE_POINT: u32 = 0x00200000;
        const BACKUP_SEMANTICS: u32 = 0x02000000;
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(if directory { 3 } else { 1 }) // deny rename; deny file writes too
            .custom_flags(OPEN_REPARSE_POINT | if directory { BACKUP_SEMANTICS } else { 0 })
            .open(path)
            .map_err(|e| format!("Cannot lock the temporary setup location. {e}"))?;
        let info = handle.metadata().map_err(|e| e.to_string())?;
        if info.file_attributes() & 0x400 != 0 || info.is_dir() != directory {
            return Err("The temporary setup location changed or is linked.".into());
        }
        Ok(handle)
    }

    fn install_locked(
        path: &Path,
        mut writer: File,
        desktop: bool,
        session: &Session,
        progress: Channel<u32>,
    ) -> Result<u32, String> {
        let (bytes, digest) = PAYLOAD;
        writer
            .write_all(bytes)
            .and_then(|_| writer.sync_all())
            .map_err(|e| e.to_string())?;
        drop(writer);
        let mut reader = lock(path, false)?;
        let mut copy = Vec::with_capacity(bytes.len());
        (&mut reader)
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut copy)
            .map_err(|e| e.to_string())?;
        if copy != bytes || !sha256_hex(&copy).eq_ignore_ascii_case(digest) {
            return Err("The staged installer does not match the approved MSI.".into());
        }
        drop(copy);
        if session.cancel.load(Ordering::Acquire) {
            return Ok(CANCELLED as u32);
        }
        let result = engine::install(path, desktop, &session.cancel, |value| {
            let _ = progress.send(value.min(99));
        });
        drop(reader);
        result
    }

    fn execute(
        session: &Session,
        desktop: bool,
        remove: bool,
        progress: Channel<u32>,
    ) -> Result<Outcome, String> {
        let (bytes, digest) = PAYLOAD;
        if !bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1")
            || !sha256_hex(bytes).eq_ignore_ascii_case(digest)
        {
            return Err(
                "Embedded MSI integrity check failed. Obtain a verified copy of Setup.".into(),
            );
        }
        let product = PRODUCT.ok_or("No approved product.")?;
        if engine::is_installed(product)? != remove {
            return Err("The installed version changed. Close and reopen Setup.".into());
        }
        if remove {
            let code = engine::uninstall(product, &session.cancel, |value| {
                let _ = progress.send(value.min(99));
            })?;
            return Ok(Outcome {
                code,
                cleanup_warning: None,
            });
        }
        let root = PathBuf::from(
            std::env::var_os("LOCALAPPDATA")
                .ok_or("Your local application data folder is unavailable.")?,
        )
        .join("Temp");
        engine::validate_root(&root)?;
        let _root_guard = lock(&root, true)?;
        let scratch = tempfile::Builder::new()
            .prefix("AppWrap-")
            .rand_bytes(16)
            .tempdir_in(&root)
            .map_err(|e| format!("Could not create a private setup folder. {e}"))?;
        // Never recursively clean a directory another process could have modified.
        let folder = scratch.keep();
        let result = lock(&folder, true).and_then(|_guard| {
            engine::validate_root(&root)?;
            let path = folder.join("AppWrap.msi");
            let writer = File::create_new(&path).map_err(|e| e.to_string())?;
            let result = install_locked(&path, writer, desktop, session, progress);
            // Delete only the file we created. Any retained entry prevents the
            // non-recursive directory removal below and triggers a warning.
            let _ = fs::remove_file(&path);
            result
        });
        let cleanup_warning = if fs::remove_dir(&folder).is_err() {
            Some(format!(
                "Temporary files may remain in {}.",
                folder.display()
            ))
        } else {
            None
        };
        match result {
            Ok(code) => Ok(Outcome {
                code,
                cleanup_warning,
            }),
            Err(error) => Err(match cleanup_warning {
                Some(note) => format!("{error} {note}"),
                None => error,
            }),
        }
    }

    #[tauri::command]
    async fn setup_identity(
        window: WebviewWindow,
        session: State<'_, Arc<Session>>,
    ) -> Result<(&'static str, bool), String> {
        if window.label() != WINDOW {
            return Err("Unexpected window.".into());
        }
        if session.outcome.load(Ordering::Acquire) != READY {
            return Err("The setup request is no longer available.".into());
        }
        let installed = tauri::async_runtime::spawn_blocking(|| {
            engine::is_installed(PRODUCT.ok_or("No approved product.")?)
        })
        .await
        .unwrap_or_else(|_| Err("Could not check the existing installation.".into()));
        session.identity_result(installed)
    }

    #[tauri::command]
    async fn confirm_setup(
        window: WebviewWindow,
        session: State<'_, Arc<Session>>,
        desktop: bool,
        remove: bool,
        on_progress: Channel<u32>,
    ) -> Result<Outcome, String> {
        if window.label() != WINDOW || session.transition(RUNNING).is_err() {
            return Err("The setup request is no longer available.".into());
        }
        let worker = Arc::clone(session.inner());
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            execute(&worker, desktop, remove, on_progress)
        })
        .await
        .map_err(|_| {
            "Setup stopped unexpectedly. Check Installed apps before retrying.".to_string()
        })
        .and_then(|result| result);
        let code = outcome
            .as_ref()
            .ok()
            .and_then(|item| i32::try_from(item.code).ok())
            .unwrap_or(FAILED);
        session.outcome.store(code, Ordering::Release);
        outcome
    }

    #[tauri::command]
    fn cancel_setup(window: WebviewWindow, session: State<'_, Arc<Session>>) -> Result<(), String> {
        if window.label() != WINDOW || session.outcome.load(Ordering::Acquire) != RUNNING {
            return Err("Setup is no longer running.".into());
        }
        session.cancel.store(true, Ordering::Release);
        Ok(())
    }

    #[tauri::command]
    fn close_setup(window: WebviewWindow, session: State<'_, Arc<Session>>) -> Result<(), String> {
        if window.label() != WINDOW || !session.can_close() {
            return Err("Wait for Windows Installer to finish.".into());
        }
        window.close().map_err(|e| e.to_string())
    }

    fn embedded_page(url: &tauri::Url) -> bool {
        matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        ) && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/msi-setup.html"
            && url.query().is_none()
            && matches!(url.fragment(), None | Some("main-content"))
    }

    pub fn run() -> i32 {
        if std::env::args_os().nth(1).is_some() {
            return 1639;
        }
        if PAYLOAD.0.is_empty()
            || tauri::is_dev()
            || !platform::is_interactive_desktop()
            || std::env::var_os("APPWRAP_HEADLESS").is_some()
        {
            return 1620;
        }
        if platform::is_elevated() {
            webview::show_native_error(
                "Open AppWrap Setup as the current user, without Run as administrator.",
            );
            return 5;
        }
        if !platform::webview2_available() {
            webview::show_native_error(
                "Setup needs Microsoft WebView2. Use the verified AppWrap MSI directly.",
            );
            return FAILED;
        }
        let session = Arc::new(Session::new());
        let mut context = tauri::generate_context!();
        context.config_mut().app.windows.clear();
        context.config_mut().build.dev_url = None;
        let app = tauri::Builder::default()
            .manage(Arc::clone(&session))
            .invoke_handler(tauri::generate_handler![
                setup_identity,
                confirm_setup,
                cancel_setup,
                close_setup
            ])
            .setup(|app| {
                WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("msi-setup.html".into()))
                    .title("AppWrap Studio Setup")
                    .inner_size(560.0, 390.0)
                    .min_inner_size(500.0, 365.0)
                    .center()
                    .on_navigation(embedded_page)
                    .build()?;
                Ok(())
            })
            .on_window_event(|window, event| {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    if !window.state::<Arc<Session>>().can_close() {
                        api.prevent_close();
                    }
                }
            })
            .build(context);
        let Ok(app) = app else {
            webview::show_native_error(
                "Setup could not open. Use the verified AppWrap MSI directly.",
            );
            return FAILED;
        };
        app.run_return(|app, event| {
            if let RunEvent::ExitRequested { api, .. } = event {
                if !app.state::<Arc<Session>>().can_close() {
                    api.prevent_exit();
                }
            }
        });
        match session.outcome.load(Ordering::Acquire) {
            READY => CANCELLED,
            RUNNING => FAILED,
            code => code,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn identity_error_survives_close_but_never_overwrites_an_earlier_decision() {
            for (initial, expected) in [(READY, FAILED), (CANCELLED, CANCELLED), (RUNNING, RUNNING)]
            {
                let session = Session::new();
                assert_eq!(
                    session.identity_result(Ok(false)),
                    Ok((env!("CARGO_PKG_VERSION"), false))
                );
                if initial != READY {
                    session.transition(initial).unwrap();
                }
                assert_eq!(
                    session.identity_result(Err("identity".into())),
                    Err("identity".into())
                );
                assert_eq!(session.can_close(), initial != RUNNING);
                assert_eq!(session.outcome.load(Ordering::Acquire), expected);
                assert!(session.transition(RUNNING).is_err());
            }
        }

        #[test]
        fn close_and_consent_cannot_both_win() {
            let session = Session::new();
            assert!(session.can_close());
            assert!(session.transition(RUNNING).is_err());
            let session = Session::new();
            assert!(session.transition(RUNNING).is_ok());
            assert!(session.transition(RUNNING).is_err());
            assert!(!session.can_close());
            session.outcome.store(3010, Ordering::Release);
            assert!(session.can_close());
            assert_eq!(session.outcome.load(Ordering::Acquire), 3010);
        }

        #[test]
        fn navigation_is_fixed_to_packaged_setup() {
            assert!(embedded_page(
                &"http://tauri.localhost/msi-setup.html".parse().unwrap()
            ));
            for url in [
                "https://example.org/msi-setup.html",
                "http://tauri.localhost/index.html",
                "http://tauri.localhost/msi-setup.html?msi=unsafe",
                "http://localhost:1420/msi-setup.html",
            ] {
                assert!(!embedded_page(&url.parse().unwrap()));
            }
        }
    }
}

#![cfg(windows)]

//! Tauri command boundary. The front end is deliberately framework-free; all
//! compiler and installer behavior is implemented in the Rust workspace crates.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use appwrap_core::archive::{asset_archive_path, has_overlay, read_overlay, ArchiveReader};
use appwrap_core::logging::RunLog;
use appwrap_core::manifest::{ManifestFormat, PackageManifest};
use appwrap_core::recommend::{load_feedback, recommend, RecommendationFeedback};
use appwrap_core::telemetry::TelemetryStore;
use appwrap_core::EvaluationContext;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use appwrap_runtime::installer::{
    apply_update, check_update, desktop_install, install, list_rollback_versions, load_installer,
    load_installer_with_reader, progress_upgrade, review_progress_upgrade, rollback_to,
    run_finish_action, UpgradeOffer,
};
use appwrap_runtime::model::{EventSink, InstallEvent, InstallRequest, InstallSummary};
use base64::Engine;

mod interactive_uninstall;
mod startup_image;
mod startup_window;
mod studio;
mod studio_build_diagnostic;
mod studio_builds;
mod studio_source_scans;
mod studio_window;

#[derive(Default)]
struct UiState {
    last_summary: Mutex<Option<InstallSummary>>,
    install_transaction: Mutex<()>,
    progress_offer: Mutex<Option<UpgradeOffer>>,
    /// Verified overlay reader cached for the process lifetime so repeated
    /// asset reads (branding, license) do not re-authenticate the archive.
    assets: Mutex<Option<ArchiveReader>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileRequest {
    #[serde(alias = "manifest_text")]
    pub manifest_text: String,
    pub format: String,
    #[serde(alias = "source_root")]
    pub source_root: String,
    pub output: String,
    #[serde(alias = "runtime_template")]
    pub runtime_template: Option<String>,
    #[serde(alias = "signing_key")]
    pub signing_key: String,
    #[serde(alias = "key_id")]
    pub key_id: String,
    #[serde(alias = "hardware_id")]
    pub hardware_id: Option<String>,
    pub overwrite: bool,
    #[serde(default)]
    pub detect_wizard_icon: bool,
}

impl CompileRequest {
    fn runtime_override(&self) -> Option<&str> {
        self.runtime_template
            .as_deref()
            .filter(|value| !value.trim().is_empty())
    }
}

#[cfg(test)]
mod studio_compile_request_tests {
    use super::CompileRequest;

    #[test]
    fn studio_preflight_and_compile_accept_the_same_ipc_request() {
        let canonical = serde_json::json!({
            "manifestText": "fixture manifest",
            "format": "json",
            "sourceRoot": "C:/Fixture",
            "output": "C:/Outputs/Fixture-Setup.exe",
            "runtimeTemplate": "",
            "signingKey": "C:/Keys/fixture.key",
            "keyId": "fixture",
            "hardwareId": null,
            "overwrite": false
        });
        let review: appwrap_service::StudioAnalysisRequest =
            serde_json::from_value(canonical.clone()).unwrap();
        let compile: CompileRequest = serde_json::from_value(canonical).unwrap();
        assert_eq!(compile.manifest_text, review.manifest_text);
        assert_eq!(compile.source_root, review.source_root);
        assert_eq!(compile.output, review.output);
        assert_eq!(
            compile.runtime_template.as_deref(),
            Some(review.runtime_template.as_str())
        );
        assert_eq!(compile.signing_key, review.signing_key);
        assert_eq!(compile.hardware_id, review.hardware_id);
        assert_eq!(compile.overwrite, review.overwrite);
        assert_eq!(compile.key_id, "fixture");
        assert_eq!(compile.runtime_override(), None);
    }

    #[test]
    fn studio_compile_still_accepts_legacy_snake_case_requests() {
        let compile: CompileRequest = serde_json::from_value(serde_json::json!({
            "manifest_text": "fixture manifest",
            "format": "json",
            "source_root": "C:/Fixture",
            "output": "C:/Outputs/Fixture-Setup.exe",
            "runtime_template": null,
            "signing_key": "C:/Keys/fixture.key",
            "key_id": "fixture",
            "hardware_id": "sample-id",
            "overwrite": false
        }))
        .unwrap();
        assert!(compile.runtime_template.is_none());
        assert_eq!(compile.hardware_id.as_deref(), Some("sample-id"));
        assert!(!compile.overwrite);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetResponse {
    pub name: String,
    pub mime: String,
    pub data_base64: String,
}

struct TauriSink<R: Runtime> {
    app: AppHandle<R>,
    log: RunLog,
}

impl<R: Runtime> TauriSink<R> {
    fn new(app: AppHandle<R>) -> Self {
        Self {
            app,
            log: RunLog::default(),
        }
    }
}

impl<R: Runtime> EventSink for TauriSink<R> {
    fn emit(&self, event: InstallEvent) {
        match &event {
            InstallEvent::Log { level, message } => {
                let _ = self.log.write(level, message);
            }
            InstallEvent::Progress {
                stage,
                completed,
                total,
            } => {
                let _ = self
                    .log
                    .write("info", &format!("{stage}: {completed}/{total}"));
            }
            InstallEvent::Health { snapshot } => {
                let _ = self
                    .log
                    .write("info", &format!("installer health {:?}", snapshot.level));
            }
            InstallEvent::Prerequisite {
                id,
                status,
                message,
            } => {
                let _ = self
                    .log
                    .write("info", &format!("prerequisite {id}: {status}: {message}"));
            }
            InstallEvent::Trust {
                trusted,
                key_id,
                public_key,
            } => {
                let _ = self.log.write(
                    "info",
                    &format!("payload signer {key_id} ({public_key}): trusted={trusted}"),
                );
            }
            InstallEvent::StepStarted { label, .. } => {
                let _ = self.log.write("info", &format!("step: {label}"));
            }
            InstallEvent::ItemSimulated {
                step,
                operation,
                target,
                bytes,
            } => {
                let message = match bytes {
                    Some(bytes) => {
                        format!("[dry-run] {step}: {operation} {target} ({bytes} bytes)")
                    }
                    None => format!("[dry-run] {step}: {operation} {target}"),
                };
                let _ = self.log.write("info", &message);
            }
            InstallEvent::StepCompleted { step } => {
                let _ = self.log.write("info", &format!("step complete: {step}"));
            }
            InstallEvent::Complete { summary } => {
                let _ = self.log.write(
                    "info",
                    &if summary.is_dry_run {
                        format!(
                            "[dry-run] simulated install of {} {} — no changes were made",
                            summary.name, summary.version
                        )
                    } else {
                        format!(
                            "installed {} {} to {}",
                            summary.name,
                            summary.version,
                            summary.install_root.display()
                        )
                    },
                );
            }
            InstallEvent::Failed { message } => {
                let _ = self.log.write("error", message);
            }
        }
        let _ = self.app.emit("install://event", event);
    }
}

fn install_crash_logging() {
    // A panic hook records locally first. Opening an editor is restricted to an
    // interactive desktop; CI, MCP, CLI, and detached loops must never pop UI.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        let log = RunLog::default();
        let location = info
            .location()
            .map(|location| location.to_string())
            .unwrap_or_default();
        let payload = info.payload();
        let message = if let Some(message) = payload.downcast_ref::<String>() {
            message.clone()
        } else if let Some(message) = payload.downcast_ref::<&str>() {
            (*message).to_string()
        } else {
            "panic without a text payload".to_string()
        };
        let _ = log.write("panic", &format!("{location}: {message}"));
        let headless = ["APPWRAP_HEADLESS", "CI", "CONTINUOUS_INTEGRATION"]
            .iter()
            .any(|name| std::env::var_os(name).is_some());
        if !headless && appwrap_runtime::platform::is_interactive_desktop() {
            let _ = appwrap_runtime::platform::open_path(log.path());
        }
    }));
}

#[tauri::command(rename_all = "camelCase")]
fn app_mode(startup: State<'_, startup_window::StartupWindow>) -> &'static str {
    startup.mode.name()
}

#[tauri::command(rename_all = "camelCase")]
async fn system_appearance() -> serde_json::Value {
    tauri::async_runtime::spawn_blocking(|| {
        let (theme, accent) = appwrap_runtime::platform::system_appearance();
        serde_json::json!({ "theme": theme, "accent": accent, "webview2": appwrap_runtime::platform::webview2_available(), "elevated": appwrap_runtime::platform::is_elevated() })
    })
    .await
    .unwrap_or_else(|_| serde_json::json!({}))
}

#[tauri::command(rename_all = "camelCase")]
fn validate_manifest(
    manifest_text: String,
    format: String,
) -> std::result::Result<PackageManifest, String> {
    let format = parse_format(&format)?;
    PackageManifest::parse(&manifest_text, format).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
async fn compile_package(
    app: AppHandle,
    window: tauri::WebviewWindow,
    builds: State<'_, studio_builds::StudioBuilds>,
    request: CompileRequest,
    build_id: Option<String>,
) -> std::result::Result<appwrap_compiler::CompileResult, studio_build_diagnostic::BuildDiagnostic>
{
    use studio_build_diagnostic::{BuildComponent, BuildDiagnostic, BuildSetting};
    let component = BuildComponent::WindowsInstaller;
    let lease = builds
        .begin_for_window(&window, build_id.as_deref())
        .map_err(|error| {
            BuildDiagnostic::from_error(component, appwrap_core::Error::message(error))
        })?;
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = if let Some(path) = request.runtime_override() {
            PathBuf::from(path)
        } else {
            std::env::current_exe().map_err(|error| BuildDiagnostic::at(
                component,
                error.into(),
                BuildSetting::RuntimeTemplate,
                "AppWrap could not locate the running installer runtime.",
                "Select a known AppWrap runtime template, or restart AppWrap.",
            ))?
        };
        let format = parse_format(&request.format).map_err(|message| BuildDiagnostic::at(
            component,
            appwrap_core::Error::Validation(message),
            BuildSetting::Format,
            "Unsupported manifest format.",
            "Select TOML or JSON.",
        ))?;
        let manifest_path =
            PathBuf::from(format!("{}.manifest.{}", request.output, request.format));
        // If Studio stops while building, report the last recorded step.
        // Another Studio window can still be building; do not modify its files.
        let recovery_error = |error: appwrap_core::Error| {
            BuildDiagnostic::at(
                component,
                error,
                BuildSetting::Output,
                "AppWrap could not save the build record. No output files were changed.",
                "Check that the output and AppWrap data locations are writable and have free space.",
            )
        };
        let store = appwrap_core::studio_project::ProjectStore::default_location()
            .map_err(recovery_error)?;
        let attempt = store
            .begin_build(Path::new(&request.output))
            .map_err(recovery_error)?;
        let journal = std::sync::Mutex::new(Some(attempt));
        let extracted = studio::detect_wizard_icon(
            request.detect_wizard_icon,
            &request.source_root,
            &request.manifest_text,
            format,
        );
        let result = appwrap_compiler::compile_text_controlled_with_wizard_icon(
            appwrap_compiler::CompileOptions {
                manifest_path,
                source_root: request.source_root.into(),
                output: request.output.into(),
                runtime_template: runtime,
                signing_key: request.signing_key.into(),
                key_id: request.key_id,
                hardware_id: request.hardware_id,
                hardware_secret: None,
                overwrite: request.overwrite,
            },
            &request.manifest_text,
            format,
            &lease.control,
            |stage| {
                if let Ok(mut guard) = journal.lock() {
                    if let Some(attempt) = guard.as_mut() {
                        let _ = store.update_build_phase(attempt, stage);
                    }
                }
                let _ = app.emit("build://progress", stage);
            },
            extracted.as_ref().map(studio::wizard_icon_for_compiler),
        );
        if let Ok(Some(attempt)) = journal.into_inner() {
            let _ = store.end_build(attempt);
        }
        drop(lease);
        result.map_err(|error| BuildDiagnostic::from_error(component, error))
    })
    .await
    .unwrap_or_else(|_| Err(BuildDiagnostic::worker_failed(component)))
    .map_err(BuildDiagnostic::record)
}

#[tauri::command(rename_all = "camelCase")]
async fn load_package(app: AppHandle) -> std::result::Result<Option<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        if !has_overlay(&executable).map_err(|error| error.to_string())? {
            return Ok(None);
        }
        let (loaded, mut reader) =
            load_installer_with_reader(&executable, &[]).map_err(|error| error.to_string())?;
        let branding = serde_json::json!({
            "icon": read_optional_asset(
                &mut reader,
                "icon",
                loaded.manifest.branding.icon.as_deref(),
            ),
            "banner": read_optional_asset(
                &mut reader,
                "banner",
                loaded.manifest.branding.banner.as_deref(),
            ),
        });
        let state = app.state::<UiState>();
        let mut guard = state
            .assets
            .lock()
            .map_err(|_| "UI asset cache lock poisoned".to_string())?;
        *guard = Some(reader);
        drop(guard);
        // The desktop shell never supplies external trust anchors, so a
        // trusted result can only come from manifest-declared keys. Surface
        // that distinction to the UI instead of claiming third-party trust.
        let trust_source = if loaded.trusted { "manifest" } else { "none" };
        let upgrade_review = review_progress_upgrade(&executable);
        let offer = upgrade_review.offer();
        let has_offer = offer.is_some();
        *state
            .progress_offer
            .lock()
            .map_err(|_| "Upgrade review state lock poisoned".to_string())? = offer;
        app.state::<startup_window::StartupWindow>()
            .record_package_route(has_offer)?;
        Ok(Some(serde_json::json!({
            "manifest": loaded.manifest,
            "trusted": loaded.trusted,
            "trust_source": trust_source,
            "key_id": loaded.key_id,
            "public_key": loaded.public_key,
            "branding": branding,
            "upgradeReview": upgrade_review,
        })))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn read_optional_asset(
    reader: &mut ArchiveReader,
    name: &str,
    relative: Option<&Path>,
) -> Option<AssetResponse> {
    let relative = relative?;
    read_asset_from_reader(reader, name, relative).ok()
}

fn read_asset_from_reader(
    reader: &mut ArchiveReader,
    name: &str,
    relative: &Path,
) -> std::result::Result<AssetResponse, String> {
    let archive_path = asset_archive_path(relative).map_err(|error| error.to_string())?;
    let bytes = reader
        .read_file_with_limit(&archive_path, None, 32 * 1024 * 1024)
        .map_err(|error| error.to_string())?;
    Ok(AssetResponse {
        name: name.to_string(),
        mime: mime_for(relative),
        data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

#[tauri::command(rename_all = "camelCase")]
async fn read_asset(name: String, app: AppHandle) -> std::result::Result<AssetResponse, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let state = app.state::<UiState>();
        let mut guard = state
            .assets
            .lock()
            .map_err(|_| "UI asset cache lock poisoned".to_string())?;
        if guard.is_none() {
            let overlay = read_overlay(&executable).map_err(|error| error.to_string())?;
            let reader = ArchiveReader::open_overlay(&executable, &overlay)
                .map_err(|error| error.to_string())?;
            *guard = Some(reader);
        }
        let reader = guard.as_mut().expect("reader initialized above");
        let relative = match name.as_str() {
            "banner" => reader.manifest().branding.banner.clone(),
            "icon" => reader.manifest().branding.icon.clone(),
            "logo" => reader.manifest().branding.logo.clone(),
            "license" => reader.manifest().package.license.file.clone(),
            _ => return Err("unknown asset".into()),
        }
        .ok_or_else(|| "asset is not configured".to_string())?;
        match read_asset_from_reader(reader, &name, &relative) {
            Ok(response) => Ok(response),
            Err(error) => {
                // Drop a possibly corrupted cache; the next read re-authenticates.
                *guard = None;
                Err(error)
            }
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
async fn verify_publisher_key(publisher_key: String) -> std::result::Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        verify_external_publisher(&executable, &publisher_key).map(|_| ())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
async fn preview_install(
    app: AppHandle,
    request: InstallRequest,
    publisher_key: Option<String>,
) -> std::result::Result<InstallSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let request = bind_installer(request, publisher_key.as_deref())?;
        let mut request = request;
        request.simulate = true;
        install(request, &TauriSink::new(app)).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
async fn start_install(
    app: AppHandle,
    request: InstallRequest,
    publisher_key: Option<String>,
    state: State<'_, UiState>,
) -> std::result::Result<InstallSummary, String> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        let window_state = app.state::<UiState>();
        let _transaction = window_state
            .install_transaction
            .try_lock()
            .map_err(|_| "An installation is already in progress.".to_string())?;
        let request = bind_installer(request, publisher_key.as_deref())?;
        desktop_install(request, &TauriSink::new(app.clone())).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    *state
        .last_summary
        .lock()
        .map_err(|_| "UI state lock poisoned")? = Some(result.clone());
    Ok(result)
}

#[tauri::command]
async fn start_progress_upgrade(
    app: AppHandle,
    state: State<'_, UiState>,
) -> std::result::Result<InstallSummary, String> {
    // The renderer must first prepare the compact native window, lay out
    // progress, and present it. Never start a transaction in a hidden view.
    if !app
        .state::<startup_window::StartupWindow>()
        .progress_presented()
    {
        return Err("The progress window has not been presented. Reopen Setup.".into());
    }
    let window = app.get_webview_window("main");
    let result = tauri::async_runtime::spawn_blocking(move || {
        let window_state = app.state::<UiState>();
        let _transaction = window_state
            .install_transaction
            .try_lock()
            .map_err(|_| "An installation is already in progress.".to_string())?;
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let offer = window_state
            .progress_offer
            .lock()
            .map_err(|_| "Upgrade review state lock poisoned".to_string())?
            .take()
            .ok_or_else(|| {
                "No verified progress-only upgrade review is available. Reopen Setup.".to_string()
            })?;
        progress_upgrade(&executable, offer, &TauriSink::new(app.clone()))
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|result| result);
    if result
        .as_ref()
        .map_or(true, |summary| summary.restart_warning.is_some())
    {
        if let Some(window) = &window {
            let _ = window.set_min_size(Some(tauri::LogicalSize::new(760.0, 560.0)));
            let _ = window.set_size(tauri::LogicalSize::new(820.0, 600.0));
            let _ = window.center();
        }
    }
    let summary = result?;
    *state
        .last_summary
        .lock()
        .map_err(|_| "UI state lock poisoned".to_string())? = Some(summary.clone());
    Ok(summary)
}

#[tauri::command]
fn close_installer_window(
    window: tauri::WebviewWindow,
    state: State<'_, UiState>,
) -> std::result::Result<(), String> {
    let _idle = state
        .install_transaction
        .try_lock()
        .map_err(|_| "Wait for the installation to finish before closing Setup.".to_string())?;
    window.close().map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
fn last_summary(state: State<'_, UiState>) -> Option<InstallSummary> {
    state
        .last_summary
        .lock()
        .ok()
        .and_then(|summary| summary.clone())
}

#[tauri::command(rename_all = "camelCase")]
fn installer_update() -> std::result::Result<Option<appwrap_core::update::UpdateCheckResult>, String>
{
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let loaded = load_installer(&executable, &[]).map_err(|error| error.to_string())?;
    check_update(&loaded, &[], &appwrap_runtime::model::NullSink)
        .map(Some)
        .map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
async fn apply_installer_update(
    app: AppHandle,
    dry_run: Option<bool>,
) -> std::result::Result<InstallSummary, String> {
    let dry_run = dry_run.unwrap_or(false);
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let loaded = load_installer(&executable, &[]).map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        apply_update(&loaded, &[], dry_run, &TauriSink::new(app)).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
fn rollback_versions() -> std::result::Result<Vec<appwrap_core::Version>, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let loaded = load_installer(&executable, &[]).map_err(|error| error.to_string())?;
    list_rollback_versions(
        &loaded.manifest.package.id,
        loaded.manifest.install.default_scope,
        &loaded.manifest.package.version,
    )
    .map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
async fn rollback_installer(
    app: AppHandle,
    version: String,
    dry_run: Option<bool>,
) -> std::result::Result<(), String> {
    let dry_run = dry_run.unwrap_or(false);
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let loaded = load_installer(&executable, &[]).map_err(|error| error.to_string())?;
    let version = appwrap_core::Version::parse(&version).map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        rollback_to(
            &loaded.manifest.package.id,
            loaded.manifest.install.default_scope,
            &loaded.manifest.package.version,
            &version,
            dry_run,
            &TauriSink::new(app),
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
async fn finish_action(
    app: AppHandle,
    index: usize,
    arguments: Vec<String>,
    publisher_key: Option<String>,
    dry_run: Option<bool>,
) -> std::result::Result<(), String> {
    let dry_run = dry_run.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let keys = external_publisher_keys(&executable, publisher_key.as_deref())?;
        let loaded = load_installer(&executable, &keys).map_err(|error| error.to_string())?;
        run_finish_action(
            &loaded,
            Path::new(""),
            index,
            &arguments,
            &TauriSink::new(app),
            false,
            dry_run,
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
fn recommendations(
    manifest_text: String,
    format: String,
) -> std::result::Result<Vec<appwrap_core::recommend::ComponentRecommendation>, String> {
    let manifest = PackageManifest::parse(&manifest_text, parse_format(&format)?)
        .map_err(|error| error.to_string())?;
    let feedback_path = appwrap_core::paths::app_data_dir()
        .map_err(|error| error.to_string())?
        .join("recommendations.json");
    let feedback: RecommendationFeedback = load_feedback(&feedback_path);
    recommend(&manifest, &EvaluationContext::default(), &feedback)
        .map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
fn set_telemetry(enabled: bool) -> std::result::Result<serde_json::Value, String> {
    let directory = appwrap_core::paths::app_data_dir()
        .map_err(|error| error.to_string())?
        .join("Telemetry");
    let options = appwrap_core::manifest::TelemetryOptions {
        opt_in: enabled,
        local_only: true,
        ..Default::default()
    };
    let store = TelemetryStore::new(&directory, &options).map_err(|error| error.to_string())?;
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = directory.join("preferences.json");
    fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({ "enabled": enabled, "local_only": true }))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(serde_json::json!({ "enabled": store.enabled(), "local_only": true, "path": store.path() }))
}

#[tauri::command(rename_all = "camelCase")]
fn plugin_definitions() -> std::result::Result<Vec<appwrap_core::manifest::PluginDefinition>, String>
{
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let loaded = load_installer(&executable, &[]).map_err(|error| error.to_string())?;
    Ok(loaded.manifest.plugins)
}

fn verify_external_publisher(
    executable: &Path,
    publisher_key: &str,
) -> std::result::Result<[u8; 32], String> {
    let publisher_key = publisher_key.trim();
    if publisher_key.len() != 64 || !publisher_key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Enter the publisher’s 64-character public key.".into());
    }
    let key = appwrap_core::crypto::parse_public_key(publisher_key)
        .map_err(|_| "The publisher public key is not valid.".to_string())?
        .to_bytes();
    let overlay = read_overlay(executable).map_err(|error| error.to_string())?;
    if !overlay
        .verify_signature(&[key])
        .map_err(|error| error.to_string())?
    {
        return Err("The supplied publisher key does not match this Setup signature.".into());
    }
    Ok(key)
}

fn external_publisher_keys(
    executable: &Path,
    publisher_key: Option<&str>,
) -> std::result::Result<Vec<[u8; 32]>, String> {
    match publisher_key {
        Some(key) => verify_external_publisher(executable, key).map(|verified| vec![verified]),
        None => Ok(Vec::new()),
    }
}

fn bind_installer(
    mut request: InstallRequest,
    publisher_key: Option<&str>,
) -> std::result::Result<InstallRequest, String> {
    request.installer = std::env::current_exe().map_err(|error| error.to_string())?;
    // The desktop route uses the user-supplied key explicitly, not keys or
    // trust overrides from view state. The CLI policy is unchanged.
    request.trusted_keys = external_publisher_keys(&request.installer, publisher_key)?;
    request.allow_untrusted = false;
    Ok(request)
}

fn parse_format(format: &str) -> std::result::Result<ManifestFormat, String> {
    match format.to_ascii_lowercase().as_str() {
        "json" => Ok(ManifestFormat::Json),
        "toml" => Ok(ManifestFormat::Toml),
        _ => Err("format must be toml or json".into()),
    }
}

fn mime_for(path: &std::path::Path) -> String {
    match path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("html") | Some("htm") => "text/html",
        Some("md") => "text/markdown",
        _ => "text/plain",
    }
    .into()
}

fn desktop_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

pub fn run() {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    if arguments.iter().any(|argument| argument == "--mcp") {
        std::process::exit(appwrap_cli::run(&["--mcp".into()]));
    }
    if arguments.iter().any(|argument| argument == "--cli") {
        std::process::exit(appwrap_cli::run(&arguments));
    }
    if interactive_uninstall::requested(&arguments) {
        std::process::exit(interactive_uninstall::run(&arguments));
    }
    install_crash_logging();
    let generated_installer = match std::env::current_exe()
        .map_err(|error| error.to_string())
        .and_then(|executable| {
            startup_image::generated_installer(&executable)
                .map(|present| present.then_some(executable))
                .map_err(|error| error.to_string())
        }) {
        Ok(installer) => installer,
        Err(error) => {
            let _ = RunLog::default()
                .write("startup", &appwrap_core::logging::redact_diagnostic(&error));
            appwrap_runtime::webview::show_native_error("AppWrap could not classify its executable or package. Re-download the application or installer before trying again.");
            std::process::exit(1);
        }
    };
    let studio_mode = generated_installer.is_none();
    if let Some(executable) = generated_installer {
        if let Some(arguments) = silent_arguments(&arguments, &executable) {
            std::process::exit(appwrap_cli::run(&arguments));
        }
        if let Err(error) = appwrap_runtime::webview::ensure_webview2(&executable) {
            appwrap_runtime::webview::show_native_error(&error.to_string());
            std::process::exit(1);
        }
    } else if let Some(detail) = studio_webview_startup_error(tauri::webview_version()) {
        let _ = RunLog::default().write("studio_startup", &detail);
        if !["APPWRAP_HEADLESS", "CI", "CONTINUOUS_INTEGRATION"]
            .iter()
            .any(|name| std::env::var_os(name).is_some())
            && appwrap_runtime::platform::is_interactive_desktop()
        {
            appwrap_runtime::webview::show_native_error(
                "AppWrap Studio cannot open because it could not use Microsoft Edge WebView2 Runtime.\n\n\
                 Install or repair WebView2 Runtime, then open AppWrap again. If you are offline, \
                 use Microsoft's Evergreen Standalone Installer.",
            );
        } else {
            eprintln!("AppWrap Studio WebView2 check failed: {detail}");
        }
        std::process::exit(1);
    }
    tauri::Builder::default()
        .setup(move |app| {
            if studio_mode {
                if let Some(window) = app.get_webview_window("main") {
                    if let Err(error) = studio_window::fit_to_work_area(&window) {
                        let _ = RunLog::default().write("studio_window", &error.to_string());
                    }
                }
            }
            startup_window::arm_watchdog(app.handle().clone());
            Ok(())
        })
        .manage(startup_window::StartupWindow::new(if studio_mode {
            startup_window::Mode::Studio
        } else {
            startup_window::Mode::Installer
        }))
        .manage(UiState::default())
        .manage(studio_source_scans::StudioSourceScans::default())
        .manage(studio_builds::StudioBuilds::default())
        .invoke_handler(tauri::generate_handler![
            app_mode,
            startup_window::prepare_startup_window,
            startup_window::reveal_startup_window,
            startup_window::startup_failed,
            system_appearance,
            studio::analyze_package,
            studio::studio_project_build_plan,
            studio::studio_compare_build_modes,
            studio::scan_source_folder,
            studio::discover_source_metadata,
            studio::inspect_studio_source,
            studio::cancel_studio_source,
            studio::cancel_studio_build,
            studio::studio_environment,
            studio::sandboxie_capability,
            studio::sandboxie_capture,
            studio::portable_readiness,
            studio::build_portable,
            studio::compile_portable,
            studio::portable_output_review,
            studio::run_log_path,
            studio::open_run_log,
            studio::create_signing_key,
            studio::choose_directory,
            studio::choose_file,
            studio::open_output_folder,
            studio::save_build_receipt,
            studio::verify_build_receipt,
            studio::studio_open_project,
            studio::studio_save_project,
            studio::studio_write_draft,
            studio::studio_discard_draft,
            studio::studio_recovery_status,
            studio::studio_known_good,
            studio::choose_save_file,
            validate_manifest,
            compile_package,
            load_package,
            start_progress_upgrade,
            read_asset,
            verify_publisher_key,
            preview_install,
            start_install,
            close_installer_window,
            last_summary,
            installer_update,
            apply_installer_update,
            rollback_versions,
            rollback_installer,
            finish_action,
            recommendations,
            set_telemetry,
            plugin_definitions,
        ])
        .run(desktop_context())
        .expect("failed to run AppWrap");
}

// Use the loader's result rather than an EdgeUpdate key or a leftover folder.
// A system can have both and still fail to create a Studio WebView.
fn studio_webview_startup_error<E: std::fmt::Display>(
    probe: std::result::Result<String, E>,
) -> Option<String> {
    match probe {
        Ok(version)
            if version
                .split_whitespace()
                .next()
                .is_some_and(|value| value != "0.0.0.0") =>
        {
            None
        }
        Ok(_) => Some("WebView2 loader returned no usable runtime version".into()),
        Err(error) => Some(format!(
            "WebView2 loader could not locate the runtime: {error}"
        )),
    }
}

#[cfg(test)]
mod studio_webview_startup_tests {
    use super::studio_webview_startup_error;

    #[test]
    fn accepts_the_runtime_returned_by_the_loader() {
        for version in ["159.0.4402.55", "159.0.4402.55 beta"] {
            assert_eq!(
                studio_webview_startup_error(Ok::<_, &str>(version.into())),
                None
            );
        }
    }

    #[test]
    fn rejects_missing_or_zero_runtime_versions() {
        for version in ["", "  ", "0.0.0.0", "0.0.0.0 beta"] {
            assert!(studio_webview_startup_error(Ok::<_, &str>(version.into())).is_some());
        }
    }

    #[test]
    fn retains_loader_error_for_the_local_run_log() {
        let error = studio_webview_startup_error(Err("loader test error")).unwrap();
        assert!(error.contains("loader test error"));
    }
}

fn silent_arguments(arguments: &[String], executable: &std::path::Path) -> Option<Vec<String>> {
    let mode =
        arguments
            .iter()
            .find_map(|argument| match argument.to_ascii_lowercase().as_str() {
                "/s" | "/silent" | "-s" => Some("silent"),
                "/q" | "/quiet" | "-q" => Some("quiet"),
                "/silent-update" => Some("silent-update"),
                _ => None,
            })?;
    let mut result = vec![
        "--cli".into(),
        "install".into(),
        executable.to_string_lossy().into_owned(),
        "--silent".into(),
    ];
    if mode == "quiet" {
        result = vec![
            "--cli".into(),
            "install".into(),
            executable.to_string_lossy().into_owned(),
            "--quiet".into(),
        ];
    }
    if mode == "silent-update" {
        result.push("--silent-update".into());
    }
    for argument in arguments {
        if let Some(value) = argument.strip_prefix("/D=") {
            result.extend(["--dir".into(), value.into()]);
        }
        if let Some(value) = argument.strip_prefix("/LOG=") {
            result.extend(["--log".into(), value.into()]);
        }
    }
    Some(result)
}

#[cfg(test)]
mod publisher_key_tests {
    use super::*;
    use appwrap_core::archive::{append_overlay, ArchiveWriter};
    use appwrap_core::manifest::CompressionAlgorithm;
    use ed25519_dalek::SigningKey;

    #[test]
    fn setup_checks_only_the_independently_supplied_key() {
        let dir = tempfile::tempdir().unwrap();
        let temp = dir.path();
        let blob = temp.join("bundle.awpkg");
        let manifest = PackageManifest::parse(
            include_str!("../../ui/examples/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        let mut writer = ArchiveWriter::new(
            temp.join("payload.tmp"),
            CompressionAlgorithm::None,
            64 * 1024,
            0,
            None,
        )
        .unwrap();
        fs::write(temp.join("App.exe"), b"test payload").unwrap();
        fs::write(temp.join("extras.txt"), b"extra data").unwrap();
        writer.add_file(temp.join("App.exe"), "App.exe").unwrap();
        writer
            .add_file(temp.join("extras.txt"), "extras.txt")
            .unwrap();
        writer.finish(&manifest, &blob).unwrap();
        let template = temp.join("inert-stub.bin");
        fs::write(&template, b"MZ test data, not executable").unwrap();
        let installer = temp.join("signer-fixture.bin");
        let key = SigningKey::from_bytes(&[7; 32]);
        append_overlay(template, blob, &installer, &key, "ui-test").unwrap();

        let expected = key.verifying_key().to_bytes();
        assert_eq!(
            external_publisher_keys(&installer, Some(&hex::encode(expected))).unwrap(),
            vec![expected]
        );
        let other = SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes();
        assert!(verify_external_publisher(&installer, &hex::encode(other))
            .unwrap_err()
            .contains("does not match"));
        assert!(verify_external_publisher(&installer, "invalid").is_err());
        assert!(external_publisher_keys(&installer, None)
            .unwrap()
            .is_empty());
    }
}

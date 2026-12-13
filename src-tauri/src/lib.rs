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
    apply_update, check_update, install, list_rollback_versions, load_installer,
    load_installer_with_reader, rollback_to, run_finish_action,
};
use appwrap_runtime::model::{EventSink, InstallEvent, InstallRequest, InstallSummary};
use base64::Engine;

mod studio;

#[derive(Default)]
struct UiState {
    last_summary: Mutex<Option<InstallSummary>>,
    /// Verified overlay reader cached for the process lifetime so repeated
    /// asset reads (branding, license) do not re-authenticate the archive.
    assets: Mutex<Option<ArchiveReader>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompileRequest {
    pub manifest_text: String,
    pub format: String,
    pub source_root: String,
    pub output: String,
    pub runtime_template: Option<String>,
    pub signing_key: String,
    pub key_id: String,
    pub hardware_id: Option<String>,
    pub overwrite: bool,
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
            let _ = appwrap_runtime::platform::open_path(log.path().to_path_buf());
        }
    }));
}

#[tauri::command(rename_all = "camelCase")]
fn app_mode() -> &'static str {
    if std::env::current_exe()
        .ok()
        .and_then(|path| has_overlay(&path).ok())
        .unwrap_or(false)
    {
        "installer"
    } else {
        "compiler"
    }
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
    request: CompileRequest,
) -> std::result::Result<appwrap_compiler::CompileResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = request.runtime_template.unwrap_or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        let format = parse_format(&request.format)?;
        let manifest_path =
            PathBuf::from(format!("{}.manifest.{}", request.output, request.format));
        // The journal exists only while this build runs. If Studio dies
        // mid-build, the next launch reports the interrupted step, removes the
        // temporary files, and restores a half-replaced installer.
        let store = appwrap_core::studio_project::ProjectStore::default_location().ok();
        let journal = std::sync::Mutex::new(
            store
                .as_ref()
                .and_then(|store| store.begin_build(Path::new(&request.output)).ok()),
        );
        let result = appwrap_compiler::compile_text_with_progress(
            appwrap_compiler::CompileOptions {
                manifest_path,
                source_root: request.source_root.into(),
                output: request.output.into(),
                runtime_template: runtime.into(),
                signing_key: request.signing_key.into(),
                key_id: request.key_id,
                hardware_id: request.hardware_id,
                hardware_secret: None,
                overwrite: request.overwrite,
            },
            &request.manifest_text,
            format,
            |stage| {
                if let (Some(store), Ok(mut guard)) = (store.as_ref(), journal.lock()) {
                    if let Some(journal) = guard.as_mut() {
                        let _ = store.update_build_phase(journal, stage);
                    }
                }
                let _ = app.emit("build://progress", stage);
            },
        );
        if let (Some(store), Ok(guard)) = (store.as_ref(), journal.lock()) {
            if let Some(journal) = guard.as_ref() {
                store.end_build(journal);
            }
        }
        result.map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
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
        Ok(Some(serde_json::json!({
            "manifest": loaded.manifest,
            "trusted": loaded.trusted,
            "trust_source": trust_source,
            "key_id": loaded.key_id,
            "public_key": loaded.public_key,
            "branding": branding,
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
async fn preview_install(
    app: AppHandle,
    request: InstallRequest,
) -> std::result::Result<InstallSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let request = bind_installer(request)?;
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
    state: State<'_, UiState>,
) -> std::result::Result<InstallSummary, String> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        let request = bind_installer(request)?;
        install(request, &TauriSink::new(app)).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    *state
        .last_summary
        .lock()
        .map_err(|_| "UI state lock poisoned")? = Some(result.clone());
    Ok(result)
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
    dryRun: Option<bool>,
) -> std::result::Result<InstallSummary, String> {
    let dry_run = dryRun.unwrap_or(false);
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
    dryRun: Option<bool>,
) -> std::result::Result<(), String> {
    let dry_run = dryRun.unwrap_or(false);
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
    allow_untrusted: Option<bool>,
    dryRun: Option<bool>,
) -> std::result::Result<(), String> {
    let dry_run = dryRun.unwrap_or(false);
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let loaded = load_installer(&executable, &[]).map_err(|error| error.to_string())?;
    let allow_untrusted = allow_untrusted.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        run_finish_action(
            &loaded,
            Path::new(""),
            index,
            &arguments,
            &TauriSink::new(app),
            allow_untrusted,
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

fn bind_installer(mut request: InstallRequest) -> std::result::Result<InstallRequest, String> {
    request.installer = std::env::current_exe().map_err(|error| error.to_string())?;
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

pub fn run() {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    if arguments.iter().any(|argument| argument == "--mcp") {
        std::process::exit(appwrap_cli::run(&["--mcp".into()]));
    }
    if arguments.iter().any(|argument| argument == "--cli") {
        std::process::exit(appwrap_cli::run(&arguments));
    }
    install_crash_logging();
    if let Some(executable) = std::env::current_exe().ok() {
        if has_overlay(&executable).unwrap_or(false) {
            if let Some(arguments) = silent_arguments(&arguments, &executable) {
                std::process::exit(appwrap_cli::run(&arguments));
            }
            if let Err(error) = appwrap_runtime::webview::ensure_webview2(&executable) {
                appwrap_runtime::webview::show_native_error(&error.to_string());
                std::process::exit(1);
            }
        }
    }
    tauri::Builder::default()
        .manage(UiState::default())
        .invoke_handler(tauri::generate_handler![
            app_mode,
            system_appearance,
            studio::analyze_package,
            studio::scan_source_folder,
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
            read_asset,
            preview_install,
            start_install,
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
        .run(tauri::generate_context!())
        .expect("failed to run AppWrap");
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

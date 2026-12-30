//! Tauri adapter for headless studio services and native desktop dialogs.

use std::fs;
use std::path::{Path, PathBuf};

use appwrap_service::{self, StudioAnalysisRequest};

use crate::studio_build_diagnostic::{BuildComponent, BuildDiagnostic};
use appwrap_compiler::GeneratedWizardIcon;
use appwrap_core::{archive::payload_archive_path, manifest::ManifestFormat, PackageManifest};
use appwrap_service::source_metadata::{extract_application_icon, ExtractedApplicationIcon};

/// Only the installed primary executable can supply inferred Setup wizard art.
/// Explicit art, ambiguous destination mappings and unsupported images retain the
/// normal branding path. Never put extracted image bytes in an IPC request.
pub(crate) fn detect_wizard_icon(
    enabled: bool,
    source_root: &str,
    manifest_text: &str,
    format: ManifestFormat,
) -> Option<ExtractedApplicationIcon> {
    if !enabled || manifest_text.len() > 4 * 1024 * 1024 {
        return None;
    }
    let manifest = PackageManifest::parse(manifest_text, format).ok()?;
    let source = wizard_icon_source(&manifest)?;
    extract_application_icon(source_root, source.to_str()?)
        .ok()
        .flatten()
}

fn wizard_icon_source(manifest: &PackageManifest) -> Option<&Path> {
    if manifest.branding.icon.is_some() {
        return None;
    }
    let main = manifest.package.main_executable.as_deref()?;
    let expected = payload_archive_path(&format!("{{app}}/{main}")).ok()?;
    let mut matches = manifest.files.iter().filter(|file| {
        payload_archive_path(&file.destination)
            .ok()
            .is_some_and(|destination| destination.eq_ignore_ascii_case(&expected))
    });
    let only = matches.next()?;
    matches.next().is_none().then_some(only.source.as_path())
}

pub(crate) fn wizard_icon_for_compiler(icon: &ExtractedApplicationIcon) -> GeneratedWizardIcon<'_> {
    GeneratedWizardIcon {
        ico_bytes: &icon.ico_bytes,
        source_relative: Path::new(&icon.relative_exe),
        source_bytes: icon.source_bytes,
        source_sha256: &icon.source_sha256,
    }
}

fn compile_portable_request(
    mut request: appwrap_compiler::portable::build::BuildRequest,
    control: &appwrap_compiler::BuildControl,
    use_detected_wizard_icon: bool,
) -> appwrap_core::Result<appwrap_compiler::portable::build::BuildResult> {
    if let Some(setup) = request.setup.as_mut() {
        if setup.runtime_template.as_os_str().is_empty() {
            setup.runtime_template = std::env::current_exe()?;
        }
    }
    let extracted = if use_detected_wizard_icon {
        request
            .setup
            .as_ref()
            .zip(request.portable.source_root.to_str())
            .and_then(|(setup, root)| {
                let format = match setup.format.as_str() {
                    "toml" => ManifestFormat::Toml,
                    "json" => ManifestFormat::Json,
                    _ => return None,
                };
                detect_wizard_icon(true, root, &setup.manifest_text, format)
            })
    } else {
        None
    };
    appwrap_compiler::portable::build::compile_controlled_with_wizard_icon(
        request,
        control,
        extracted.as_ref().map(wizard_icon_for_compiler),
    )
}

#[tauri::command(rename_all = "camelCase")]
pub async fn compile_portable(
    request: appwrap_compiler::portable::build::BuildRequest,
) -> Result<appwrap_compiler::portable::build::BuildResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        compile_portable_request(request, &appwrap_compiler::BuildControl::default(), false)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn portable_output_review(
    paths: Vec<PathBuf>,
) -> Result<Vec<appwrap_compiler::portable::build::OutputIdentity>, String> {
    if paths.len() > 4 {
        return Err("At most four output/receipt identities may be reviewed.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut result = Vec::new();
        for path in paths {
            appwrap_compiler::portable::build::validate_output_destination(&path)
                .map_err(|error| error.to_string())?;
            match fs::symlink_metadata(&path) {
                Ok(_) => result.push(
                    appwrap_compiler::portable::build::output_identity(&path)
                        .map_err(|error| error.to_string())?,
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(result)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Read-only optional-provider capability; never starts a sandbox or payload.
#[tauri::command(rename_all = "camelCase")]
pub async fn sandboxie_capability(
    request: appwrap_core::portability_analysis::SandboxieProbeRequest,
) -> Result<appwrap_core::portability_analysis::SandboxieCapability, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_service::sandboxie::probe_sandboxie(&request)
    })
    .await
    .map_err(|error| error.to_string())
}

/// Executes an explicitly selected payload inside a uniquely owned Sandboxie
/// box and returns evidence-bound file/registry observations. No host fallback.
#[tauri::command(rename_all = "camelCase")]
pub async fn sandboxie_capture(
    request: appwrap_service::sandboxie_capture::SandboxieCaptureRequest,
) -> Result<appwrap_service::sandboxie_capture::SandboxieCaptureResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_service::sandboxie_capture::capture(&request)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Inert configuration/readiness planning, deliberately distinct from a build.
#[tauri::command(rename_all = "camelCase")]
pub async fn portable_readiness(
    request: appwrap_compiler::portable::PortableRequest,
) -> Result<appwrap_compiler::portable::PortablePlan, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_compiler::portable::plan_portable(&request)
    })
    .await
    .map_err(|error| error.to_string())
}

/// Builds a validated PAF or Setup+PAF pair from one immutable request.
#[tauri::command(rename_all = "camelCase")]
pub async fn build_portable(
    window: tauri::WebviewWindow,
    builds: tauri::State<'_, crate::studio_builds::StudioBuilds>,
    request: appwrap_compiler::portable::build::BuildRequest,
    build_id: Option<String>,
    use_detected_wizard_icon: Option<bool>,
) -> Result<appwrap_compiler::portable::build::BuildResult, BuildDiagnostic> {
    let component = BuildComponent::portable(request.setup.is_some());
    let lease = builds
        .begin_for_window(&window, build_id.as_deref())
        .map_err(|error| {
            BuildDiagnostic::from_error(component, appwrap_core::Error::message(error))
        })?;
    tauri::async_runtime::spawn_blocking(move || {
        let result = compile_portable_request(
            request,
            &lease.control,
            use_detected_wizard_icon.unwrap_or(false),
        );
        drop(lease);
        result.map_err(|error| BuildDiagnostic::from_error(component, error))
    })
    .await
    .unwrap_or_else(|_| Err(BuildDiagnostic::worker_failed(component)))
    .map_err(BuildDiagnostic::record)
}

#[tauri::command(rename_all = "camelCase")]
pub fn cancel_studio_build(
    window: tauri::WebviewWindow,
    builds: tauri::State<'_, crate::studio_builds::StudioBuilds>,
    build_id: String,
) -> crate::studio_builds::Cancellation {
    builds.cancel(window.label(), &build_id)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn studio_project_build_plan(
    project: appwrap_core::studio_project::StudioProject,
) -> Result<appwrap_service::project_build::ProjectBuildPlan, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_service::project_build::plan(&project).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Opt-in declaration comparison only: no compiler, file inspection, or build authorization.
#[tauri::command(rename_all = "camelCase")]
pub async fn studio_compare_build_modes(
    project: appwrap_core::studio_project::StudioProject,
    startup: tauri::State<'_, crate::startup_window::StartupWindow>,
) -> Result<appwrap_service::project_build::ProjectModeComparison, String> {
    if startup.mode != crate::startup_window::Mode::Studio {
        return Err("Build mode comparison is available in Studio only.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_service::project_build::compare_modes(&project).map_err(|error| error.to_string())
    })
    .await
    .map_err(|_| "The build mode comparison did not finish.".to_string())?
}

#[tauri::command(rename_all = "camelCase")]
pub async fn analyze_package(request: StudioAnalysisRequest) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_service::analyze_package(request).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
pub async fn scan_source_folder(source_root: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_service::scan_source_folder(source_root).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Read executable version resources without loading or running an executable.
#[tauri::command(rename_all = "camelCase")]
pub async fn discover_source_metadata(
    source_dir: String,
) -> Result<appwrap_service::source_metadata::SourceMetadataReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_service::source_metadata::discover(&source_dir)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Inspect one selected local source with a single owner-scoped lifetime.
#[tauri::command(rename_all = "camelCase")]
pub async fn inspect_studio_source(
    window: tauri::WebviewWindow,
    scans: tauri::State<'_, crate::studio_source_scans::StudioSourceScans>,
    source_root: String,
    scan_id: String,
) -> Result<appwrap_service::source_metadata::StudioSourceInspection, String> {
    let lease = scans.begin(window.label(), &scan_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let result =
            appwrap_service::source_metadata::inspect_studio_source(&source_root, &lease.control);
        drop(lease);
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
pub fn cancel_studio_source(
    window: tauri::WebviewWindow,
    scans: tauri::State<'_, crate::studio_source_scans::StudioSourceScans>,
    scan_id: String,
) -> Result<crate::studio_source_scans::CancelReply, String> {
    scans.cancel(window.label(), &scan_id)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn studio_environment() -> serde_json::Value {
    tauri::async_runtime::spawn_blocking(appwrap_service::studio_environment)
        .await
        .unwrap_or_else(|error| serde_json::json!({ "error": error.to_string() }))
}

#[tauri::command(rename_all = "camelCase")]
pub fn run_log_path() -> Result<String, String> {
    appwrap_core::logging::default_log_path()
        .map(|path| path.to_string_lossy().into_owned())
        .ok_or_else(|| "AppWrap could not locate local app data for run.log".into())
}

#[tauri::command(rename_all = "camelCase")]
pub fn open_run_log() -> Result<String, String> {
    let path = appwrap_core::logging::default_log_path()
        .ok_or_else(|| "AppWrap could not locate local app data for run.log".to_string())?;
    let log =
        appwrap_core::logging::RunLog::open(path.clone()).map_err(|error| error.to_string())?;
    log.write("info", "User opened the local diagnostic log")
        .map_err(|error| error.to_string())?;
    appwrap_runtime::platform::open_path(path.clone()).map_err(|error| error.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command(rename_all = "camelCase")]
pub fn create_signing_key(path: String) -> Result<serde_json::Value, String> {
    appwrap_service::create_signing_key(path).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
pub fn save_build_receipt(output: String, receipt: String) -> Result<String, String> {
    appwrap_service::save_build_receipt(output, receipt).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
pub fn verify_build_receipt(path: String) -> Result<serde_json::Value, String> {
    appwrap_service::verify_build_receipt(path).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
pub fn choose_directory() -> Option<String> {
    let script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$dialog = New-Object System.Windows.Forms.FolderBrowserDialog
$dialog.Description = 'Choose the app files folder on this build machine'
$dialog.ShowNewFolderButton = $true
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $dialog.SelectedPath }
"#;
    run_dialog(script)
}

#[tauri::command(rename_all = "camelCase")]
pub fn choose_file(filter: String) -> Option<String> {
    let safe_filter = filter.replace('\'', "''");
    let script = format!(
        r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$dialog = New-Object System.Windows.Forms.OpenFileDialog
$dialog.Filter = '{safe_filter}'
$dialog.CheckFileExists = $true
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $dialog.FileName }}
"#
    );
    run_dialog(&script)
}

fn run_dialog(script: &str) -> Option<String> {
    match appwrap_runtime::platform::run_powershell_text(
        script,
        &[],
        std::time::Duration::from_secs(180),
    ) {
        Ok(result) if result.status.success() => {
            let value = result.stdout.trim();
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        }
        _ => None,
    }
}

#[tauri::command(rename_all = "camelCase")]
pub fn open_output_folder(path: String) -> Result<(), String> {
    let output = PathBuf::from(path);
    let folder = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let canonical = fs::canonicalize(folder)
        .map_err(|error| format!("The output folder is unavailable: {error}"))?;
    appwrap_runtime::platform::open_path(canonical).map_err(|error| error.to_string())
}

// -- project save and work recovery -------------------------------------------

use appwrap_core::studio_project::{
    Draft, KnownGoodCopy, OpenedProject, ProjectFileKind, ProjectStore, RecoveryStatus,
    SaveFailure, SaveFailureKind, SaveReceipt, StudioProject,
};

fn project_store() -> Result<ProjectStore, SaveFailure> {
    ProjectStore::default_location().map_err(|error| SaveFailure {
        kind: SaveFailureKind::Unavailable,
        message: format!("AppWrap could not locate its local recovery folder: {error}"),
        path: String::new(),
        previous_intact: true,
        current: None,
    })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn studio_open_project(path: String) -> Result<OpenedProject, SaveFailure> {
    tauri::async_runtime::spawn_blocking(move || project_store()?.open(Path::new(&path)))
        .await
        .map_err(join_failure)?
}

/// Saves only on an explicit request; it never starts a build.
#[tauri::command(rename_all = "camelCase")]
pub async fn studio_save_project(
    path: String,
    kind: ProjectFileKind,
    project: StudioProject,
    expected: Option<appwrap_core::studio_project::Fingerprint>,
) -> Result<SaveReceipt, SaveFailure> {
    tauri::async_runtime::spawn_blocking(move || {
        let receipt = project_store()?.save(Path::new(&path), kind, &project, expected.as_ref())?;
        if let Some(log) = appwrap_core::logging::default_log_path()
            .and_then(|path| appwrap_core::logging::RunLog::open(path).ok())
        {
            let _ = log.write("info", "Saved the Studio project");
        }
        Ok(receipt)
    })
    .await
    .map_err(join_failure)?
}

#[tauri::command(rename_all = "camelCase")]
pub async fn studio_write_draft(draft: Draft) -> Result<Draft, String> {
    tauri::async_runtime::spawn_blocking(move || {
        project_store()
            .map_err(|error| error.message)?
            .write_draft(draft)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
pub fn studio_discard_draft(draft_id: String) -> Result<(), String> {
    project_store()
        .map_err(|error| error.message)?
        .discard_draft(&draft_id)
        .map_err(|error| error.to_string())
}

/// Drafts to offer and interrupted builds to report. Recovering an
/// interrupted build only removes its temporary files and puts a
/// half-replaced installer back; nothing is rebuilt, signed, or published.
#[tauri::command(rename_all = "camelCase")]
pub async fn studio_recovery_status() -> Result<RecoveryStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        Ok(project_store()
            .map_err(|error| error.message)?
            .recovery_status())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(rename_all = "camelCase")]
pub fn studio_known_good(path: String) -> Result<Vec<KnownGoodCopy>, String> {
    Ok(project_store()
        .map_err(|error| error.message)?
        .known_good(Path::new(&path)))
}

fn join_failure(error: impl std::fmt::Display) -> SaveFailure {
    SaveFailure {
        kind: SaveFailureKind::Io,
        message: error.to_string(),
        path: String::new(),
        previous_intact: true,
        current: None,
    }
}

/// The native dialog selects a path only. Studio confirms replacement of the
/// version it actually inspected, independently of the picker.
#[tauri::command(rename_all = "camelCase")]
pub fn choose_save_file(filter: String, default_name: String) -> Option<String> {
    let safe_filter = filter.replace('\'', "''");
    let safe_name = default_name
        .chars()
        .filter(|character| {
            !matches!(
                character,
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\''
            )
        })
        .take(120)
        .collect::<String>();
    let script = format!(
        r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$dialog = New-Object System.Windows.Forms.SaveFileDialog
$dialog.Filter = '{safe_filter}'
$dialog.FileName = '{safe_name}'
$dialog.OverwritePrompt = $false
$dialog.AddExtension = $true
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $dialog.FileName }}
"#
    );
    run_dialog(&script)
}

#[cfg(test)]
mod studio_wizard_icon_tests {
    use super::*;

    #[test]
    fn studio_wizard_icon_resolves_only_the_unambiguous_installed_primary() {
        let mut manifest = PackageManifest::parse(
            include_str!("../../tests/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        assert!(wizard_icon_source(&manifest).is_none());
        manifest.package.main_executable = Some("app.exe".into());
        assert_eq!(wizard_icon_source(&manifest), Some(Path::new("App.exe")));
        manifest.files[0].source = "bin/Producer.exe".into();
        assert_eq!(
            wizard_icon_source(&manifest),
            Some(Path::new("bin/Producer.exe"))
        );
        // A user-selected asset must not be displaced by new inference.
        manifest.branding.icon = Some("own-art.ico".into());
        assert!(wizard_icon_source(&manifest).is_none());
        manifest.branding.icon = None;
        manifest.files[1].destination = "{app}/APP.EXE".into();
        assert!(wizard_icon_source(&manifest).is_none());
    }
}

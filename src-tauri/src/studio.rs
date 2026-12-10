//! Tauri adapter for headless studio services and native desktop dialogs.

use std::fs;
use std::path::{Path, PathBuf};

use appwrap_service::{self, StudioAnalysisRequest};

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
    overwrite_changed: bool,
) -> Result<SaveReceipt, SaveFailure> {
    tauri::async_runtime::spawn_blocking(move || {
        let receipt = project_store()?.save(
            Path::new(&path),
            kind,
            &project,
            expected.as_ref(),
            overwrite_changed,
        )?;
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

/// Native Save As dialog. Windows asks before replacing an existing file,
/// so a confirmed choice may overwrite it.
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
$dialog.OverwritePrompt = $true
$dialog.AddExtension = $true
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ $dialog.FileName }}
"#
    );
    run_dialog(&script)
}

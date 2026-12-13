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
pub async fn studio_review_portable_folders(
    current: String,
    previous: Option<String>,
) -> Result<appwrap_importer::portable::PortableReview, String> {
    if current.trim().is_empty() {
        return Err("Choose the unpacked PortableApps folder first.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_importer::portable::review_portable_folders(
            Path::new(&current),
            previous.as_deref().map(Path::new),
        )
    })
    .await
    .map_err(|_| "AppWrap could not review the selected folder.".into())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn choose_portable_review_directory() -> Option<String> {
    let script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$dialog = New-Object System.Windows.Forms.FolderBrowserDialog
$dialog.Description = 'Choose an existing PortableApps folder to review'
$dialog.ShowNewFolderButton = $false
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { $dialog.SelectedPath }
"#;
    tauri::async_runtime::spawn_blocking(move || run_dialog(script))
        .await
        .ok()
        .flatten()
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

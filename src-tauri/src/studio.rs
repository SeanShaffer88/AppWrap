//! Tauri adapter for headless studio services and native desktop dialogs.

use std::fs;
use std::path::{Path, PathBuf};

use appwrap_service::{self, StudioAnalysisRequest};

fn compile_portable_request(
    mut request: appwrap_compiler::portable::build::BuildRequest,
) -> Result<appwrap_compiler::portable::build::BuildResult, String> {
    if let Some(setup) = request.setup.as_mut() {
        if setup.runtime_template.as_os_str().is_empty() {
            setup.runtime_template = std::env::current_exe().map_err(|error| error.to_string())?;
        }
    }
    appwrap_compiler::portable::build::compile(request).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn compile_portable(
    request: appwrap_compiler::portable::build::BuildRequest,
) -> Result<appwrap_compiler::portable::build::BuildResult, String> {
    tauri::async_runtime::spawn_blocking(move || compile_portable_request(request))
        .await
        .map_err(|error| error.to_string())?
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

/// Read prepared metadata without running tools or changing files.
#[tauri::command(rename_all = "camelCase")]
pub async fn portable_inspect(
    source_root: std::path::PathBuf,
) -> Result<appwrap_compiler::portable::metadata::PortableInspection, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_compiler::portable::metadata::inspect(&source_root)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Check PortableApps metadata and paths independently of tool readiness.
#[tauri::command(rename_all = "camelCase")]
pub async fn portable_format_validate(
    request: appwrap_compiler::portable::PortableRequest,
) -> Result<appwrap_compiler::portable::PortableFormatReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        appwrap_compiler::portable::validate_format(&request)
    })
    .await
    .map_err(|error| error.to_string())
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
    request: appwrap_compiler::portable::build::BuildRequest,
) -> Result<appwrap_compiler::portable::build::BuildResult, String> {
    tauri::async_runtime::spawn_blocking(move || compile_portable_request(request))
        .await
        .map_err(|error| error.to_string())?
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

const MAX_BUILD_LOG_BYTES: usize = 1024 * 1024;

/// Prompt locally and write a new log only. The renderer never supplies the path.
#[tauri::command]
pub async fn save_build_log(text: String) -> Result<Option<String>, String> {
    if text.trim().is_empty() || text.len() > MAX_BUILD_LOG_BYTES {
        return Err("Choose a nonempty build log no larger than 1 MiB.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let Some(destination) =
            choose_save_file("Build log (*.log)|*.log".into(), "appwrap-build.log".into())
        else {
            return Ok(None);
        };
        write_new_build_log(Path::new(&destination), text.as_bytes())?;
        Ok(Some(destination))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn write_new_build_log(destination: &Path, log: &[u8]) -> Result<(), String> {
    use std::io::Write;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(
            destination.components().next(),
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        ) {
            return Err("Choose a log file on a local drive.".into());
        }
    }
    if !destination.is_absolute()
        || !destination
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("log"))
    {
        return Err("Choose a local filename ending in .log.".into());
    }
    let parent = destination
        .parent()
        .ok_or_else(|| "Choose an existing folder for this log.".to_string())?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    temporary
        .write_all(log)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|error| error.to_string())?;
    temporary.persist_noclobber(destination).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            "That log already exists. Choose a new filename; nothing was overwritten.".into()
        } else {
            error.error.to_string()
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod build_log_tests {
    #[test]
    fn saves_new_log_without_overwriting_or_accepting_a_non_log_destination() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("synthetic.log");
        super::write_new_build_log(&path, b"first proof").unwrap();
        assert!(super::write_new_build_log(&path, b"second").is_err());
        assert!(
            super::write_new_build_log(&temp.path().join("not-an-installer.exe"), b"no").is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"first proof");
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}

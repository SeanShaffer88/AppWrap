#![cfg(windows)]

//! Headless studio services shared by Tauri, the CLI, and MCP adapters.

pub mod project_build;
pub mod sandboxie;
pub mod sandboxie_capture;

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;

use appwrap_core::condition::EvaluationContext;
use appwrap_core::integrity::{sha256_file, sha256_range};
use appwrap_core::manifest::{ManifestFormat, PackageManifest};
use appwrap_core::planner::create_plan;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use appwrap_core::{Error, Result};
use source_metadata::{ReviewSourceFile, ReviewSourceRoot};

pub mod source_inspection;
pub mod source_metadata;
mod source_scan;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioAnalysisRequest {
    pub manifest_text: String,
    pub format: String,
    pub source_root: String,
    pub output: String,
    pub runtime_template: String,
    pub signing_key: String,
    pub hardware_id: Option<String>,
    pub overwrite: bool,
}

fn issue(severity: &str, code: &str, message: &str, setting: &str, fix: &str) -> serde_json::Value {
    serde_json::json!({
        "severity": severity, "code": code, "message": message,
        "setting": setting, "fix": fix
    })
}

fn secret_issues(text: &str, setting: &str, issues: &mut Vec<serde_json::Value>) {
    let lower = text.to_ascii_lowercase();
    if lower.contains("-----begin") && lower.contains("private key-----") {
        issues.push(issue(
            "error",
            "embedded-private-key",
            "A private key appears to be embedded in package content.",
            setting,
            "Remove the private key. Store it outside the package and select only its file path in Signing.",
        ));
    }
    if ["aws_secret_access_key", "github_pat_", "ghp_", "xoxb-"]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        issues.push(issue(
            "error",
            "embedded-credential",
            "Package content contains a credential-shaped value.",
            setting,
            "Remove the credential, rotate it if it was shared, and supply secrets through secure signing configuration.",
        ));
    } else if [
        "password =",
        "password:",
        "secret =",
        "api_key =",
        "token =",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        issues.push(issue(
            "warning",
            "possible-credential",
            "Package content may contain a password, secret, or token.",
            setting,
            "Review this content. Keep credentials out of manifests and payload files.",
        ));
    }
}

/// Preserve the existing bounded, UTF-8-only credential scan using the same
/// held file handle used for the payload hash. Non-text content is ignored.
fn review_text(source: &mut ReviewSourceFile<'_>) -> Option<String> {
    const MAX_TEXT_BYTES: u64 = 1024 * 1024;
    if source.size > MAX_TEXT_BYTES {
        return None;
    }
    source.file.seek(SeekFrom::Start(0)).ok()?;
    let mut text = String::new();
    (&mut source.file)
        .take(MAX_TEXT_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 == source.size).then_some(text)
}

fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Error {
    Error::Io {
        path: path.into(),
        source,
    }
}

/// Replace a local output only after its complete contents are written. The
/// temporary lives beside the destination so rename remains on one volume.
pub fn atomic_write_text(path: impl AsRef<Path>, text: &str) -> Result<()> {
    appwrap_core::journal::atomic_write_bytes(path, text.as_bytes())
}

fn parse_format(format: &str) -> Result<ManifestFormat> {
    match format.to_ascii_lowercase().as_str() {
        "json" => Ok(ManifestFormat::Json),
        "toml" => Ok(ManifestFormat::Toml),
        _ => Err(Error::message("format must be toml or json")),
    }
}

pub fn analyze_package(request: StudioAnalysisRequest) -> Result<serde_json::Value> {
    let format = parse_format(&request.format)?;
    let manifest = PackageManifest::parse(&request.manifest_text, format)?;
    let context = EvaluationContext {
        os_version: appwrap_runtime::platform::os_version(),
        architecture: appwrap_runtime::platform::architecture(),
        per_machine: manifest.install.default_scope
            == appwrap_core::manifest::InstallScope::PerMachine,
        elevated: appwrap_runtime::platform::is_elevated(),
        ..EvaluationContext::default()
    };
    let plan = create_plan(&manifest, &context, None)?;
    let mut issues = Vec::new();
    let mut files = Vec::new();
    let mut total_bytes = 0u64;

    if request.source_root.trim().is_empty() {
        issues.push(issue(
            "error",
            "source-required",
            "Choose the folder on this build machine that contains your app files.",
            "configure.sourceRoot",
            "Select a source folder, then make sure each file listed in Package exists beneath it.",
        ));
    } else {
        match ReviewSourceRoot::open(&request.source_root) {
            Ok(root) => {
                for file in &plan.files {
                    match root.open_file(&file.source) {
                        Ok(mut source) => {
                            let size = source.size;
                            let hash = sha256_range(&mut source.file, 0, size)
                                .map(hex::encode)
                                .ok()
                                .filter(|_| {
                                    source.file.metadata().is_ok_and(|meta| meta.len() == size)
                                });
                            let size_matches =
                                file.size.is_none_or(|expected| expected == size);
                            let hash_matches = file.sha256.as_ref().is_none_or(|expected| {
                                hash.as_ref()
                                    .is_some_and(|actual| actual.eq_ignore_ascii_case(expected))
                            });
                            if !size_matches || !hash_matches {
                                issues.push(issue(
                                    "error",
                                    "input-changed",
                                    &format!(
                                        "'{}' no longer matches the size or hash declared in the package.",
                                        file.source.display()
                                    ),
                                    "package.files",
                                    "Rebuild the package definition from the current files, or update its declared size and SHA-256.",
                                ));
                            }
                            if hash.is_none() {
                                issues.push(issue(
                                    "error",
                                    "input-unreadable",
                                    &format!("AppWrap could not verify the bytes of '{}'.", file.source.display()),
                                    "package.files",
                                    "Make sure the source file is readable and retry the review.",
                                ));
                            } else if let Some(text) = review_text(&mut source) {
                                secret_issues(
                                    &text,
                                    &format!("package.files.{}", file.source.display()),
                                    &mut issues,
                                );
                            }
                            total_bytes = total_bytes.saturating_add(size);
                            files.push(serde_json::json!({
                                "source": file.source.display().to_string(),
                                "destination": file.destination,
                                "size": size, "exists": true,
                                "sha256": hash,
                                "component": file.component
                            }));
                        }
                        Err(_) => issues.push(issue(
                            "error",
                            "missing-input",
                            &format!(
                                "The build machine cannot find or safely read '{}' in the selected source folder.",
                                file.source.display()
                            ),
                            "configure.sourceRoot",
                            "Choose the correct folder and an ordinary local file, not a linked or offline entry.",
                        )),
                    }
                }
                for asset in manifest.all_relative_assets() {
                    match root.open_file(&asset) {
                        Ok(mut source) => {
                            if let Some(text) = review_text(&mut source) {
                                secret_issues(
                                    &text,
                                    &format!("package.asset.{}", asset.display()),
                                    &mut issues,
                                );
                            }
                        }
                        Err(_) => issues.push(issue(
                            "error",
                            "missing-asset",
                            &format!(
                                "The package asset '{}' is missing or cannot be safely read on the build machine.",
                                asset.display()
                            ),
                            "package.branding",
                            "Add an ordinary local asset beneath the selected source folder or remove its package setting.",
                        )),
                    }
                }
            }
            Err(_) => issues.push(issue(
                "error",
                "source-folder-missing",
                "Choose an existing ordinary source folder on a fixed local drive. Linked or offline folders cannot be reviewed.",
                "configure.sourceRoot",
                "This path is the build machine's source folder, not the folder on the user's PC.",
            )),
        }
    }
    if plan.files.is_empty() {
        issues.push(issue(
            "warning",
            "no-payload",
            "No payload files are included in this package.",
            "package.files",
            "Use Configure → Include all files, or confirm that the installer intentionally contains only actions.",
        ));
    }
    if let Some(executable) = &manifest.package.main_executable {
        let expected = format!("\\{}", executable.replace('/', "\\"));
        if !plan
            .files
            .iter()
            .any(|file| file.destination.replace('/', "\\").ends_with(&expected))
        {
            issues.push(issue(
                "warning",
                "main-executable-missing",
                &format!("The main executable '{}' is not declared in the selected payload files.", executable),
                "package.files",
                "Include the executable at the matching destination, or update the package's main executable path.",
            ));
        }
    }
    secret_issues(&request.manifest_text, "package.manifest", &mut issues);

    let runtime = if request.runtime_template.trim().is_empty() {
        std::env::current_exe()?
    } else {
        PathBuf::from(&request.runtime_template)
    };
    if !runtime.is_file() {
        issues.push(issue(
            "error",
            "runtime-missing",
            "The AppWrap runtime template cannot be found on this build machine.",
            "configure.runtimeTemplate",
            "Leave this blank to use the running AppWrap.exe, or select a valid AppWrap executable.",
        ));
    }
    if !manifest.security.require_payload_signature {
        issues.push(issue(
            "error",
            "payload-signature-disabled",
            "Payload signature verification is disabled in this package.",
            "package.security.require_payload_signature",
            "Enable payload signature verification before creating a signed installer.",
        ));
    }
    if let Some(binding) = &manifest.security.hardware_binding {
        if binding.require_secret {
            issues.push(issue(
                "warning",
                "hardware-secret-required",
                "Hardware binding also requires a secret at build and install time.",
                "package.security.hardware_binding",
                "Use a secure local build workflow to supply the secret. The studio does not store it.",
            ));
        }
    }
    if request.signing_key.trim().is_empty() {
        issues.push(issue(
            "error",
            "signing-key-required",
            "A local signing key is required so Windows can verify the installer's publisher.",
            "configure.signingKey",
            "Choose Create signing key. The private key stays on this build machine and is never embedded in the package.",
        ));
    } else if !Path::new(&request.signing_key).is_file() {
        issues.push(issue(
            "error",
            "signing-key-missing",
            "The selected signing key file does not exist on this build machine.",
            "configure.signingKey",
            "Choose an existing key or create a new local signing key.",
        ));
    }
    if request
        .hardware_id
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
        && manifest.security.hardware_binding.is_none()
    {
        issues.push(issue(
            "warning",
            "hardware-id-unused",
            "A hardware ID is set, but hardware binding is not enabled in the package.",
            "configure.hardwareId",
            "Enable hardware binding in the TOML manifest, or clear the hardware ID.",
        ));
    }
    if manifest.security.hardware_binding.is_some()
        && request
            .hardware_id
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
    {
        issues.push(issue(
            "error",
            "hardware-id-required",
            "This package uses hardware binding and needs a hardware ID at build time.",
            "configure.hardwareId",
            "Enter the target hardware ID, or disable hardware binding for a general-release package.",
        ));
    }
    let output = PathBuf::from(if request.output.trim().is_empty() {
        format!("C:\\Dist\\{}-Setup.exe", manifest.package.name)
    } else {
        request.output.clone()
    });
    if !output
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".exe")
    {
        issues.push(issue(
            "error",
            "output-extension",
            "The output file must end in .exe.",
            "configure.output",
            "Use a Windows executable name such as MyApp-Setup.exe.",
        ));
    }
    if output.exists() && !request.overwrite {
        issues.push(issue(
            "warning",
            "output-exists",
            "An installer already exists at the output location and will not be replaced yet.",
            "configure.overwrite",
            "Review the existing file, then enable Allow replacement or choose a new output path.",
        ));
    }
    let architectures = if manifest.install.architectures.is_empty() {
        vec!["any".to_string()]
    } else {
        manifest
            .install
            .architectures
            .iter()
            .map(|arch| arch.label().to_string())
            .collect()
    };
    if !architectures
        .iter()
        .any(|arch| arch == "any" || arch == context.architecture.label())
    {
        issues.push(issue(
            "error",
            "architecture-mismatch",
            &format!(
                "This build machine is {}, but the package targets {}.",
                context.architecture.label(),
                architectures.join(", ")
            ),
            "package.install.architectures",
            "Build on a matching Windows architecture or update the package's supported architectures.",
        ));
    }
    if let Some(minimum) = &manifest.install.min_windows {
        if context.os_version < *minimum {
            issues.push(issue(
                "error",
                "windows-too-old",
                &format!(
                    "This package requires Windows {} or newer; this build machine has {}.",
                    minimum, context.os_version
                ),
                "package.install.min_windows",
                "Test on a supported Windows version or lower the requirement only if the app supports it.",
            ));
        }
    }
    for prerequisite in &plan.prerequisites {
        let mut compatible = true;
        let mut note =
            "Checked during installation; this forecast cannot guarantee availability offline."
                .to_string();
        match &prerequisite.kind {
            appwrap_core::manifest::PrerequisiteKind::WebView2 => {
                compatible = appwrap_runtime::platform::webview2_available();
                note = if compatible {
                    "WebView2 is available on this build machine.".to_string()
                } else {
                    "WebView2 was not detected on this build machine.".to_string()
                };
            }
            appwrap_core::manifest::PrerequisiteKind::Windows { version } => {
                compatible = context.os_version >= *version;
                note = format!("Requires Windows {version} or newer.");
            }
            _ => {}
        }
        if !compatible {
            issues.push(issue(
                "error",
                "prerequisite-incompatible",
                &format!("{} is not currently satisfied: {note}", prerequisite.name),
                "package.prerequisites",
                "Install or bundle the prerequisite, or test on a compatible Windows PC.",
            ));
        } else if prerequisite.required {
            issues.push(issue(
                "warning",
                "prerequisite-review",
                &format!("{}: {note}", prerequisite.name),
                "package.prerequisites",
                "Verify this dependency on a clean target PC before distributing the installer.",
            ));
        }
        if prerequisite.bundle.is_none() {
            issues.push(issue(
                "info",
                "offline-prerequisite",
                &format!(
                    "{} is not bundled, so installation may need a download or a prepared target PC.",
                    prerequisite.name
                ),
                "package.prerequisites",
                "Bundle an offline prerequisite installer when distributing to disconnected machines.",
            ));
        }
    }
    if context.per_machine && !context.elevated {
        issues.push(issue(
            "warning",
            "elevation-review",
            "The default installs for all users and will request administrator approval on the target PC.",
            "package.install.default_scope",
            "Choose Current user for a no-UAC installer, or plan for administrator approval.",
        ));
    }
    if manifest.update.enabled && manifest.update.automatic_check {
        issues.push(issue(
            "info",
            "network-review",
            "Automatic update checks are enabled and may require network access on the installed app.",
            "package.update",
            "Disable automatic checks for a fully offline package, or provide a local update feed.",
        ));
    }
    if plan.actions.iter().any(|action| action.require_approval) {
        issues.push(issue(
            "warning",
            "trusted-action",
            "This package includes actions that require the user's explicit approval.",
            "package.actions",
            "Review each action and its rollback behavior before building.",
        ));
    }
    let error_count = issues
        .iter()
        .filter(|item| item["severity"] == "error")
        .count();
    let warning_count = issues
        .iter()
        .filter(|item| item["severity"] == "warning")
        .count();
    let mut changes = plan
        .files
        .iter()
        .map(|file| {
            serde_json::json!({
                "action": "create-or-replace", "kind": "file",
                "target": format!("{{install-root}}\\{}", file.destination),
                "detail": format!("From build-machine source '{}'", file.source.display()),
                "reversible": !file.overwrite
            })
        })
        .collect::<Vec<_>>();
    for shortcut in &manifest.install.shortcuts {
        changes.push(serde_json::json!({
            "action": "create-shortcut", "kind": "shortcut",
            "target": format!("{{{:?}}}\\{}", shortcut.location, shortcut.name),
            "detail": format!("Points to {}", shortcut.target),
            "reversible": true
        }));
    }
    for entry in &manifest.registry {
        changes.push(serde_json::json!({
            "action": if entry.delete_on_uninstall { "set-and-remove-on-uninstall" } else { "set" },
            "kind": "registry", "target": format!("{:?}\\{}\\{}", entry.hive, entry.path, entry.name),
            "detail": "Journaled by the installer runtime", "reversible": true
        }));
    }
    for entry in &manifest.environment {
        changes.push(serde_json::json!({
            "action": "set-environment-variable", "kind": "environment",
            "target": entry.name, "detail": format!("{:?} scope", entry.scope), "reversible": true
        }));
    }
    for association in &manifest.associations {
        changes.push(serde_json::json!({
            "action": "register-file-association", "kind": "association",
            "target": association.extension,
            "detail": format!("Uses {}", association.prog_id), "reversible": true
        }));
    }
    for service in &manifest.services {
        changes.push(serde_json::json!({
            "action": "configure-service", "kind": "service", "target": service.name,
            "detail": "May require administrator approval", "reversible": service.delete_on_uninstall
        }));
    }
    for rule in &manifest.firewall {
        changes.push(serde_json::json!({
            "action": "configure-firewall", "kind": "firewall", "target": rule.name,
            "detail": "May require administrator approval", "reversible": rule.delete_on_uninstall
        }));
    }
    for action in &plan.actions {
        changes.push(serde_json::json!({
            "action": "run-action", "kind": "script", "target": action.name,
            "detail": if action.rollback.is_some() { "Rollback action declared" } else { "No rollback action declared" },
            "reversible": action.rollback.is_some()
        }));
    }
    Ok(serde_json::json!({
        "issues": issues, "files": files, "totalBytes": total_bytes,
        "errorCount": error_count, "warningCount": warning_count,
        "architecture": context.architecture.label(),
        "osVersion": context.os_version.to_string(),
        "architectures": architectures,
        "components": plan.components,
        "excludedComponents": plan.excluded.iter().map(|item| serde_json::json!({
            "id": item.id, "reason": item.reason
        })).collect::<Vec<_>>(),
        "changes": changes,
        "prerequisites": plan.prerequisites,
        "uninstallPlan": [
            "Stop the installed app if it is running.",
            "Remove files recorded in the AppWrap installation receipt.",
            "Remove configured shortcuts and integrations.",
            "Delete the install folder and local AppWrap state."
        ],
        "rollbackPlan": if manifest.install.keep_previous_versions > 0 {
            vec!["Keep the previous installed version for rollback.", "If an update fails, restore the journaled pre-update state.", "Rollback is available after a successful prior installation."]
        } else {
            vec!["Previous-version retention is disabled.", "Reinstall the previous installer to recover."]
        },
        "networkRequired": manifest.prerequisites.iter().any(|item| item.bundle.is_none()) || (manifest.update.enabled && manifest.update.automatic_check),
        "webview2Available": appwrap_runtime::platform::webview2_available()
    }))
}
pub fn scan_source_folder(source_root: String) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(source_scan::scan(Path::new(
        &source_root,
    ))?)?)
}

pub fn studio_environment() -> serde_json::Value {
    let signing_key = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("AppWrap")
        .join("keys")
        .join("appwrap.key");
    // Prefer an explicitly configured Rust toolchain over whatever "rustc"
    // happens to resolve first on the caller's PATH.
    let rustc = std::env::var_os("RUSTC").map(PathBuf::from);
    let rustc_label = rustc
        .as_ref()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("rustc"));
    let rust_version = Command::new(&rustc_label)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_else(|| "Rust compiler (version unavailable at runtime)".into());
    serde_json::json!({
        "appVersion": env!("CARGO_PKG_VERSION"),
        "rustVersion": rust_version,
        "platform": std::env::consts::OS,
        "architecture": appwrap_runtime::platform::architecture().label(),
        "osVersion": appwrap_runtime::platform::os_version().to_string(),
        "webview2Available": appwrap_runtime::platform::webview2_available(),
        "defaultSigningKey": signing_key.to_string_lossy(),
        "networkRequired": false
    })
}

pub fn create_signing_key(path: String) -> Result<serde_json::Value> {
    let path = PathBuf::from(path);
    if path.exists() {
        appwrap_core::crypto::parse_signing_key(&path)?;
        return Ok(serde_json::json!({ "path": path.to_string_lossy(), "created": false }));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| io(parent, source))?;
    }
    let public_key = appwrap_compiler::keygen(&path, false)?;
    Ok(serde_json::json!({
        "path": path.to_string_lossy(), "created": true, "publicKey": public_key
    }))
}

pub fn save_build_receipt(output: String, receipt: String) -> Result<String> {
    if receipt.len() > 4 * 1024 * 1024 {
        return Err(Error::Validation("Build receipt exceeds 4 MiB".into()));
    }
    let value: serde_json::Value = serde_json::from_str(&receipt)?;
    if value.get("schemaVersion").and_then(|value| value.as_u64()) != Some(1) {
        return Err(Error::Validation("Unsupported build receipt schema".into()));
    }
    let path = PathBuf::from(output).with_extension("receipt.json");
    let text = serde_json::to_string_pretty(&value)?;
    atomic_write_text(&path, &text)?;
    Ok(path.to_string_lossy().into_owned())
}

pub fn verify_build_receipt(path: String) -> Result<serde_json::Value> {
    let path = PathBuf::from(path);
    let bytes = fs::read(&path).map_err(|source| io(&path, source))?;
    let receipt: serde_json::Value = serde_json::from_slice(&bytes)?;
    let derived_output = path.with_extension("");
    let derived_output = derived_output.to_string_lossy();
    let (output, expected) = if let Some(output) = receipt.get("output").and_then(Value::as_str) {
        (
            output,
            receipt
                .get("output_sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Validation("Receipt has no installer hash".into()))?,
        )
    } else if let Some(expected) = receipt.get("output_sha256").and_then(Value::as_str) {
        (derived_output.as_ref(), expected)
    } else {
        (
            receipt
                .get("outputs")
                .and_then(|value| value.get("installer"))
                .and_then(|value| value.as_str())
                .ok_or_else(|| Error::Validation("Receipt has no output path".into()))?,
            receipt
                .get("outputs")
                .and_then(|value| value.get("installerSha256"))
                .and_then(|value| value.as_str())
                .ok_or_else(|| Error::Validation("Receipt has no installer hash".into()))?,
        )
    };
    let output = PathBuf::from(output);
    let actual = hex::encode(sha256_file(&output)?);
    Ok(serde_json::json!({
        "path": path.to_string_lossy(), "valid": actual == expected,
        "expectedSha256": expected, "actualSha256": actual
    }))
}

/// Built-in template metadata is embedded so installed and portable copies do
/// not depend on a source checkout or network access.
pub fn list_templates() -> Result<serde_json::Value> {
    let value: serde_json::Value =
        serde_json::from_str(include_str!("../../../ui/examples/templates.json"))?;
    Ok(value)
}

pub fn export_template(
    manifest_text: &str,
    format: &str,
    name: &str,
    version: &str,
) -> Result<String> {
    let parsed_format = parse_format(format)?;
    let manifest = PackageManifest::parse(manifest_text, parsed_format)?;
    let value = serde_json::json!({
        "schemaVersion": 1,
        "template": {
            "id": manifest.package.id,
            "version": version,
            "name": name,
            "description": manifest.package.description,
            "requiredFields": ["package.id", "package.name", "package.version", "package.publisher"],
            "defaults": {
                "installScope": manifest.install.default_scope,
                "architectures": manifest.install.architectures
            },
            "validationRules": [
                "Validate with the supported AppWrap version before sharing.",
                "Do not include private keys or credentials."
            ],
            "manifest": { "format": format, "text": manifest_text }
        }
    });
    serde_json::to_string_pretty(&value).map_err(Error::from)
}

pub fn import_template(template_text: &str) -> Result<(String, String)> {
    let value: serde_json::Value = serde_json::from_str(template_text)?;
    if value.get("schemaVersion").and_then(|value| value.as_u64()) != Some(1) {
        return Err(Error::Validation("unsupported template schema".into()));
    }
    let template = value
        .get("template")
        .ok_or_else(|| Error::Validation("template is missing".into()))?;
    let manifest = template
        .get("manifest")
        .ok_or_else(|| Error::Validation("template.manifest is missing".into()))?;
    let format = manifest
        .get("format")
        .and_then(|value| value.as_str())
        .ok_or_else(|| Error::Validation("template.manifest.format is missing".into()))?;
    let text = manifest
        .get("text")
        .and_then(|value| value.as_str())
        .ok_or_else(|| Error::Validation("template.manifest.text is missing".into()))?;
    let parsed_format = parse_format(format)?;
    PackageManifest::parse(text, parsed_format)?;
    if !template
        .get("requiredFields")
        .is_some_and(|value| value.is_array())
        || !template
            .get("validationRules")
            .is_some_and(|value| value.is_array())
    {
        return Err(Error::Validation(
            "template must declare requiredFields and validationRules".into(),
        ));
    }
    Ok((format.to_string(), text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_uses_held_ordinary_files_and_refuses_linked_payloads_and_assets() {
        let work = tempfile::tempdir().unwrap();
        let root = work.path().join("source");
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let payload = nested.join("App.exe");
        let asset = root.join("banner.txt");
        let outside = work.path().join("outside.txt");
        fs::write(&payload, b"password = x").unwrap();
        fs::write(&asset, b"ordinary banner").unwrap();
        fs::write(&outside, b"ghp_synthetic_fixture").unwrap();

        let manifest = include_str!("../../../ui/examples/minimal.toml")
            .replace("source = \"App.exe\"", "source = \"nested/App.exe\"")
            + "\n[branding]\nbanner = 'banner.txt'\n";
        let request = |source: &Path| StudioAnalysisRequest {
            manifest_text: manifest.clone(),
            format: "toml".into(),
            source_root: source.to_str().unwrap().into(),
            output: work.path().join("result.exe").to_str().unwrap().into(),
            runtime_template: String::new(),
            signing_key: String::new(),
            hardware_id: None,
            overwrite: false,
        };
        let has_issue = |report: &Value, code: &str| {
            report["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["code"] == code)
        };
        let ordinary = analyze_package(request(&root)).unwrap();
        let files = ordinary["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["size"].as_u64(), Some(12));
        let expected_hash = hex::encode(sha256_file(&payload).unwrap());
        assert_eq!(files[0]["sha256"].as_str(), Some(expected_hash.as_str()));
        assert_eq!(ordinary["totalBytes"].as_u64(), Some(12));
        assert!(has_issue(&ordinary, "possible-credential"));
        assert!(!has_issue(&ordinary, "missing-input"));
        assert!(!has_issue(&ordinary, "missing-asset"));
        assert_eq!(fs::read(&payload).unwrap(), b"password = x");

        // Hard links are an actual cross-scope alias even without symlink
        // creation privilege. Neither aliased declaration may be read.
        fs::remove_file(&payload).unwrap();
        fs::remove_file(&asset).unwrap();
        fs::hard_link(&outside, &payload).unwrap();
        fs::hard_link(&outside, &asset).unwrap();
        let refused = analyze_package(request(&root)).unwrap();
        assert!(has_issue(&refused, "missing-input"));
        assert!(has_issue(&refused, "missing-asset"));
        assert!(!has_issue(&refused, "embedded-credential"));
        assert!(refused["files"].as_array().unwrap().is_empty());
        assert_eq!(refused["totalBytes"].as_u64(), Some(0));
        assert_eq!(fs::read(&outside).unwrap(), b"ghp_synthetic_fixture");
        assert!(!work.path().join("result.exe").exists());

        let redirected = root.join("redirected");
        let link_made = std::os::windows::fs::symlink_dir(work.path(), &redirected).is_ok();
        let reviewed = ReviewSourceRoot::open(root.to_str().unwrap()).unwrap();
        assert!(reviewed.open_file(Path::new("../outside.txt")).is_err());
        assert!(reviewed.open_file(Path::new("nested/App.exe")).is_err());
        assert!(reviewed
            .open_file(Path::new("nested/../banner.txt"))
            .is_err());
        // Some Windows test accounts lack directory symlink permission.
        if link_made {
            assert!(reviewed
                .open_file(Path::new("redirected/outside.txt"))
                .is_err());
        }
        drop(reviewed);
        if link_made {
            fs::remove_dir(&redirected).unwrap();
        }
    }

    #[test]
    fn atomic_output_replaces_only_after_complete_write() {
        let path = std::env::temp_dir().join(format!(
            "appwrap-atomic-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        atomic_write_text(&path, "first").unwrap();
        atomic_write_text(&path, "second").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn versioned_template_round_trip_preserves_manifest() {
        let manifest = include_str!("../../../ui/examples/minimal.toml");
        let template = export_template(manifest, "toml", "Starter", "2.0.0").unwrap();
        assert!(template.contains("\"schemaVersion\": 1"));
        let (format, restored) = import_template(&template).unwrap();
        assert_eq!(format, "toml");
        assert_eq!(restored, manifest);
    }

    #[test]
    fn template_import_rejects_missing_validation_metadata() {
        let value = serde_json::json!({
            "schemaVersion": 1,
            "template": { "manifest": { "format": "toml", "text": "" } }
        });
        assert!(import_template(&value.to_string()).is_err());
    }
}

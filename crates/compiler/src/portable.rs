//! Read-only boundary for user application PortableApps packaging.
//!
//! This module does not launch tools, payloads or installers. A plan is not a
//! build result. Official compiler execution and atomic multi-output publication
//! must be integrated before `build_available` may become true.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub mod build;
pub mod metadata;

const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CLOSURE_FILES: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableRequest {
    pub app_id: String,
    pub version: String,
    pub source_root: PathBuf,
    pub output: PathBuf,
    /// Optional reviewed field edits; applied only to the captured package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<metadata::PortableMetadata>,
    /// Explicitly selected package icon; used for package metadata and the
    /// final installer executable, never merely as a cosmetic preview.
    pub app_icon: Option<PathBuf>,
    /// Optional independent final installer executable icon.
    pub installer_icon: Option<PathBuf>,
    #[serde(default)]
    pub png_icons: Vec<PortablePngIcon>,
    pub left_pane: Option<PathBuf>,
    /// Canonical App/AppInfo/Launcher/<AppID>.ini content. This is inert data
    /// during planning, not a claim that a launcher was compiled.
    pub launcher_ini: Option<String>,
    pub installer_ini: Option<String>,
    /// Selected directory is only a location hint. It never supplies trust pins.
    pub toolchain_directory: Option<PathBuf>,
    pub installer_toolchain: Option<PortableToolchain>,
    pub launcher_toolchain: Option<PortableToolchain>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortablePngIcon {
    pub size: u32,
    pub path: PathBuf,
}

/// Complete provisioned closure, not only a pin for the visible executable.
/// Supplying these pins does not grant execution authorization.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableToolchain {
    pub root: PathBuf,
    pub version: String,
    pub archive_sha256: String,
    pub files: Vec<PortableToolPin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableToolPin {
    pub relative_path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableDiagnostic {
    pub code: String,
    pub field: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableAsset {
    pub role: String,
    pub source: PathBuf,
    pub package_path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableReadiness {
    pub installer_closure_verified: bool,
    pub launcher_closure_verified: bool,
    pub build_available: bool,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortablePlan {
    pub schema_version: u32,
    pub app_id: String,
    pub version: String,
    pub output: PathBuf,
    pub readiness: PortableReadiness,
    pub diagnostics: Vec<PortableDiagnostic>,
    pub assets: Vec<PortableAsset>,
    pub launcher_ini_path: String,
    pub launcher_ini_sha256: Option<String>,
    pub installer_ini_sha256: Option<String>,
    pub verification_level: String,
    pub app_info_ini: Option<String>,
}

/// Validate explicit configuration and local tool readiness without creating
/// files. Missing tools never trigger download, elevation or a shim fallback.
pub fn plan_portable(request: &PortableRequest) -> PortablePlan {
    plan(request, true)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableFormatReport {
    pub valid: bool,
    pub diagnostics: Vec<PortableDiagnostic>,
    pub app_info_ini: Option<String>,
}

/// Validate local PortableApps format inputs without tool discovery or execution.
pub fn validate_format(request: &PortableRequest) -> PortableFormatReport {
    let plan = plan(request, false);
    PortableFormatReport {
        valid: plan.diagnostics.is_empty(),
        diagnostics: plan.diagnostics,
        app_info_ini: plan.app_info_ini,
    }
}

fn plan(request: &PortableRequest, check_tools: bool) -> PortablePlan {
    let mut plan = PortablePlan {
        schema_version: 1,
        app_id: request.app_id.clone(),
        version: request.version.clone(),
        output: request.output.clone(),
        readiness: PortableReadiness {
            installer_closure_verified: false,
            launcher_closure_verified: false,
            build_available: false,
            status: "Unavailable".into(),
        },
        diagnostics: Vec::new(),
        assets: Vec::new(),
        launcher_ini_path: format!("App/AppInfo/Launcher/{}.ini", request.app_id),
        launcher_ini_sha256: None,
        installer_ini_sha256: None,
        verification_level: "NotBuilt".into(),
        app_info_ini: None,
    };
    if request.app_id.is_empty()
        || request.app_id.len() > 128
        || !request
            .app_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        issue(
            &mut plan,
            "invalid-app-id",
            "appId",
            "App ID must contain 1–128 ASCII letters, digits, hyphens or underscores.",
        );
    }
    if request.version.is_empty()
        || request.version.len() > 80
        || !request
            .version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        issue(
            &mut plan,
            "invalid-version",
            "version",
            "Supply a bounded application version without control or path characters.",
        );
    }
    if let Err(reason) = plain_local(&request.source_root, true) {
        issue(&mut plan, "source-unavailable", "sourceRoot", &reason);
    } else {
        for relative in ["App", "App/AppInfo", "App/AppInfo/appinfo.ini"] {
            let path = request.source_root.join(relative);
            if let Err(reason) = plain_local(&path, relative != "App/AppInfo/appinfo.ini") {
                issue(&mut plan, "portable-layout-required", "sourceRoot", &reason);
            }
        }
        // Stock PAL and Installer auto-include these files. Planning imported
        // configuration must never silently authorize compile-time code.
        for relative in metadata::FORBIDDEN {
            let hook = request.source_root.join(relative);
            if hook
                .parent()
                .is_some_and(|parent| plain_local(parent, true).is_ok())
                && fs::symlink_metadata(hook).is_ok()
            {
                issue(&mut plan, "custom-code-inert", "sourceRoot", "Imported auto-included NSIS code is not authorized by portable configuration planning.");
            }
        }
    }
    match metadata::effective_app_info(&request.source_root, request) {
        Ok(text) => {
            if let Err(reason) = metadata::check_app_info(&request.source_root, request, &text) {
                issue(&mut plan, "appinfo-invalid", "metadata", &reason);
            }
            plan.app_info_ini = Some(text);
        }
        Err(reason) => issue(&mut plan, "appinfo-unavailable", "metadata", &reason),
    }
    if check_tools || !request.output.as_os_str().is_empty() {
        match request
            .output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            Some(parent) => {
                if let Err(reason) = plain_local(parent, true) {
                    issue(&mut plan, "output-parent-unavailable", "output", &reason);
                }
            }
            None => issue(
                &mut plan,
                "output-required",
                "output",
                "Select an absolute local output path with an existing parent.",
            ),
        }
        if !request
            .output
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".paf.exe")
        {
            issue(
                &mut plan,
                "output-extension",
                "output",
                "Portable installer output must end in .paf.exe.",
            );
        }
    }
    if let Some(text) = &request.launcher_ini {
        match build::checked_literal_ini(text)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                if !text.is_ascii() {
                    return Err("The current PAL adapter needs ASCII Launcher.ini.".into());
                }
                config(text)
            }) {
            Ok(hash) => plan.launcher_ini_sha256 = Some(hash),
            Err(reason) => issue(&mut plan, "launcher-config-invalid", "launcherIni", &reason),
        }
    }
    if let Some(text) = &request.installer_ini {
        match build::checked_literal_ini(text)
            .map_err(|e| e.to_string())
            .and_then(|()| config(text))
        {
            Ok(hash) => plan.installer_ini_sha256 = Some(hash),
            Err(reason) => issue(
                &mut plan,
                "installer-config-invalid",
                "installerIni",
                &reason,
            ),
        }
    }
    if let Some(path) = &request.app_icon {
        add_asset(
            &mut plan,
            "appIcon",
            path,
            "App/AppInfo/appicon.ico",
            AssetKind::Icon,
        );
    }
    if let Some(path) = &request.installer_icon {
        add_asset(
            &mut plan,
            "installerIcon",
            path,
            "Other/Source/PortableApps.comInstaller.ico",
            AssetKind::Icon,
        );
    }
    if check_tools {
        if let Some(root) = &request.toolchain_directory {
            if let Err(reason) = plain_local(root, true) {
                issue(
                    &mut plan,
                    "toolchain-location-unavailable",
                    "toolchainDirectory",
                    &reason,
                );
            } else if request.installer_toolchain.is_none() {
                issue(&mut plan, "toolchain-pins-required", "toolchainDirectory", "A selected tool directory is not a verified compiler closure. Supply reviewed archive and file pins before execution.");
            }
        }
    }
    let mut sizes = BTreeSet::new();
    for icon in &request.png_icons {
        if ![16, 32, 48, 128, 256].contains(&icon.size) || !sizes.insert(icon.size) {
            issue(
                &mut plan,
                "png-size-invalid",
                "pngIcons",
                "Use one PNG per supported size: 16, 32, 48, 128 or 256 pixels.",
            );
        } else {
            add_asset(
                &mut plan,
                "pngIcon",
                &icon.path,
                &format!("App/AppInfo/appicon_{}.png", icon.size),
                AssetKind::Png(icon.size),
            );
        }
    }
    if let Some(path) = &request.left_pane {
        add_asset(
            &mut plan,
            "leftPane",
            path,
            "Other/Source/PortableApps.comInstaller.bmp",
            AssetKind::LeftPane,
        );
    }
    if !check_tools {
        return plan;
    }
    plan.readiness.installer_closure_verified =
        verify_toolchain(&mut plan, request.installer_toolchain.as_ref(), false);
    if request.launcher_ini.is_some() {
        plan.readiness.launcher_closure_verified =
            verify_toolchain(&mut plan, request.launcher_toolchain.as_ref(), true);
    }
    plan.readiness.build_available = plan.diagnostics.is_empty()
        && plan.readiness.installer_closure_verified
        && (request.launcher_ini.is_none() || plan.readiness.launcher_closure_verified);
    if plan.readiness.build_available {
        plan.readiness.status = "ReadyToBuild".into();
    }
    plan
}

fn issue(plan: &mut PortablePlan, code: &str, field: &str, message: &str) {
    plan.diagnostics.push(PortableDiagnostic {
        code: code.into(),
        field: field.into(),
        message: message.into(),
    });
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn valid_sha(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn config(text: &str) -> std::result::Result<String, String> {
    if text.len() > MAX_CONFIG_BYTES || text.contains('\0') {
        return Err("Configuration exceeds 1 MiB or contains NUL.".into());
    }
    if text.lines().any(|line| {
        line.encode_utf16().count() > 8000 || line.chars().any(|c| c.is_control() && c != '\t')
    }) {
        return Err(
            "Configuration contains control characters or a line longer than 8000 UTF-16 units."
                .into(),
        );
    }
    Ok(sha(text.as_bytes()))
}

fn relative(value: &str) -> bool {
    !value.is_empty()
        && !value.contains(':')
        && !value.starts_with(['/', '\\'])
        && value.split(['/', '\\']).all(|part| {
            !part.is_empty() && part != "." && part != ".." && !part.ends_with(['.', ' '])
        })
        && !value.chars().any(|c| c.is_control())
}

/// Walk root-to-leaf without following a link to inspect its descendants.
fn plain_local(path: &Path, directory: bool) -> std::result::Result<(), String> {
    let text = path.to_string_lossy();
    if !path.is_absolute() || text.starts_with("\\\\") || text.starts_with("//") {
        return Err("Only absolute local paths are supported.".into());
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root_path_name: *const u16) -> u32;
        }
        let bytes = text.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || !matches!(bytes[2], b'\\' | b'/')
        {
            return Err("Only canonical local drive paths are supported.".into());
        }
        let root = [bytes[0] as u16, b':' as u16, b'\\' as u16, 0];
        // Removable, fixed and RAM disks are local. Reject mapped network
        // drives before any filesystem probe, including missing paths.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
            return Err("The selected drive is not an available local volume.".into());
        }
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        if matches!(part, Component::ParentDir | Component::CurDir) {
            return Err("Path aliases are not supported.".into());
        }
        if let Component::Normal(value) = part {
            let value = value.to_string_lossy();
            let stem = value.split('.').next().unwrap_or("").to_ascii_uppercase();
            if value.ends_with(['.', ' '])
                || value.contains(':')
                || value.chars().any(char::is_control)
                || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem.len() == 4
                    && matches!(stem.as_bytes()[3], b'1'..=b'9'))
            {
                return Err("Path contains a device name or normalized alias.".into());
            }
        }
        current.push(part.as_os_str());
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&current)
            .map_err(|_| "Path is missing or inaccessible.".to_string())?;
        #[cfg(windows)]
        let linked = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let linked = metadata.file_type().is_symlink();
        if linked {
            return Err("Linked or reparse paths are not supported.".into());
        }
    }
    let metadata =
        fs::symlink_metadata(path).map_err(|_| "Path is missing or inaccessible.".to_string())?;
    if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err("Path has the wrong file type.".into());
    }
    Ok(())
}

enum AssetKind {
    Icon,
    Png(u32),
    LeftPane,
}
fn add_asset(
    plan: &mut PortablePlan,
    role: &str,
    path: &Path,
    package_path: &str,
    kind: AssetKind,
) {
    let result = (|| -> std::result::Result<Vec<u8>, String> {
        plain_local(path, false)?;
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|_| "Asset cannot be opened.")?
            .take(MAX_ASSET_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Asset cannot be read.")?;
        if bytes.len() as u64 > MAX_ASSET_BYTES {
            return Err("Asset exceeds 32 MiB.".into());
        }
        match kind {
            AssetKind::Icon
                if bytes.len() >= 6
                    && bytes[..4] == [0, 0, 1, 0]
                    && u16::from_le_bytes([bytes[4], bytes[5]]) > 0 => {}
            AssetKind::Png(size)
                if bytes.len() >= 24
                    && bytes[..8] == *b"\x89PNG\r\n\x1a\n"
                    && bytes[12..16] == *b"IHDR"
                    && u32::from_be_bytes(bytes[16..20].try_into().unwrap()) == size
                    && u32::from_be_bytes(bytes[20..24].try_into().unwrap()) == size => {}
            AssetKind::LeftPane
                if bytes.len() >= 26
                    && bytes[..2] == *b"BM"
                    && i32::from_le_bytes(bytes[18..22].try_into().unwrap()) == 328
                    && i32::from_le_bytes(bytes[22..26].try_into().unwrap()).unsigned_abs()
                        == 628 => {}
            _ => return Err("Artwork header or dimensions do not match the selected role.".into()),
        }
        Ok(bytes)
    })();
    match result {
        Ok(bytes) => plan.assets.push(PortableAsset {
            role: role.into(),
            source: path.into(),
            package_path: package_path.into(),
            sha256: sha(&bytes),
            bytes: bytes.len() as u64,
        }),
        Err(reason) => issue(plan, "asset-invalid", role, &reason),
    }
}

fn verify_toolchain(
    plan: &mut PortablePlan,
    tool: Option<&PortableToolchain>,
    launcher: bool,
) -> bool {
    let field = if launcher {
        "launcherToolchain"
    } else {
        "installerToolchain"
    };
    let Some(tool) = tool else {
        issue(plan, "toolchain-unavailable", field, "Provision the complete official toolchain offline, with its archive and file hashes, before building.");
        return false;
    };
    let (version, archive) = if launcher {
        (
            "2.2.9",
            "7bc93e47b885d5e953fa2082a2e65169ae98128026ac4d747f774a23bd01345b",
        )
    } else {
        (
            "3.9.26",
            "819cf1edd6203255804125849ef2444e431624c42d9d44daff2cb135ba3f26aa",
        )
    };
    if !valid_sha(&tool.archive_sha256)
        || !tool.archive_sha256.eq_ignore_ascii_case(archive)
        || tool.version != version
        || tool.files.is_empty()
        || tool.files.len() > MAX_CLOSURE_FILES
    {
        issue(plan, "toolchain-pins-invalid", field, "Toolchain requires an archive identity, version and bounded complete file-pin manifest.");
        return false;
    }
    if let Err(reason) = plain_local(&tool.root, true) {
        issue(plan, "toolchain-unavailable", field, &reason);
        return false;
    }
    let mut paths = BTreeSet::new();
    let mut closure_bytes = 0u64;
    for pin in &tool.files {
        closure_bytes = match closure_bytes.checked_add(pin.bytes) {
            Some(bytes) if bytes <= 2 * 1024 * 1024 * 1024 && pin.bytes <= 128 * 1024 * 1024 => {
                bytes
            }
            _ => {
                issue(
                    plan,
                    "toolchain-budget-exceeded",
                    field,
                    "Toolchain pins exceed 128 MiB per file or 2 GiB total.",
                );
                return false;
            }
        };
        if !relative(&pin.relative_path)
            || !valid_sha(&pin.sha256)
            || !paths.insert(pin.relative_path.replace('\\', "/").to_ascii_lowercase())
        {
            issue(
                plan,
                "toolchain-pins-invalid",
                field,
                "Toolchain has an invalid or duplicate pin.",
            );
            return false;
        }
        let path = tool.root.join(pin.relative_path.replace('\\', "/"));
        if plain_local(&path, false).is_err() {
            issue(
                plan,
                "toolchain-file-unavailable",
                field,
                "A pinned toolchain member is missing, linked or inaccessible.",
            );
            return false;
        }
        let Ok(mut file) = File::open(&path) else {
            issue(
                plan,
                "toolchain-file-unavailable",
                field,
                "A pinned member cannot be opened.",
            );
            return false;
        };
        let mut hash = Sha256::new();
        let mut length = 0u64;
        let mut buffer = [0u8; 65536];
        loop {
            let Ok(count) = file.read(&mut buffer) else {
                issue(
                    plan,
                    "toolchain-file-unavailable",
                    field,
                    "A pinned member cannot be read.",
                );
                return false;
            };
            if count == 0 {
                break;
            }
            length = match length.checked_add(count as u64) {
                Some(value) if value <= pin.bytes => value,
                _ => {
                    issue(
                        plan,
                        "toolchain-file-mismatch",
                        field,
                        "A pinned toolchain member changed length.",
                    );
                    return false;
                }
            };
            hash.update(&buffer[..count]);
        }
        if length != pin.bytes || !hex::encode(hash.finalize()).eq_ignore_ascii_case(&pin.sha256) {
            issue(
                plan,
                "toolchain-file-mismatch",
                field,
                "A pinned toolchain member changed hash or length.",
            );
            return false;
        }
    }
    let required: &[&str] = if launcher {
        &[
            "portableapps.comlaunchergenerator.exe",
            "app/nsis/makensis.exe",
            "other/source/portableapps.comlauncher.nsi",
        ]
    } else {
        &[
            "portableapps.cominstaller.exe",
            "app/nsis/makensis.exe",
            "app/installer/portableapps.cominstaller.nsi",
        ]
    };
    if required.iter().any(|path| !paths.contains(*path)) {
        issue(
            plan,
            "toolchain-closure-incomplete",
            field,
            "Required official compiler/source members are not in the provisioned closure.",
        );
        return false;
    }
    match build::verify_complete_closure(tool) {
        Ok(()) => true,
        Err(reason) => {
            issue(plan, "toolchain-closure-unqualified", field, &reason);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configs_are_bounded_and_preserved_without_execution() {
        assert_eq!(
            config("[Launch]\nProgramExecutable=Payload\\App.exe\n")
                .unwrap()
                .len(),
            64
        );
        assert!(config("[Launch]\0").is_err());
        assert!(config(&"a".repeat(8001)).is_err());
        assert!(!relative("../Custom.nsh"));
        assert!(!relative("C:\\Custom.nsh"));
        assert!(relative("App/AppInfo/appicon.ico"));
    }
}

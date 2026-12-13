//! Optional Sandboxie-Plus capability inspection. No command is executed.
//!
//! The future capture provider must authenticate its service and uniquely owned
//! box before execution. This module deliberately reports execution unsupported,
//! including when every configured binary pin matches.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf, Prefix};

use appwrap_core::integrity::sha256_range;
use appwrap_core::portability_analysis::{
    SandboxieCapability, SandboxieCapabilityStatus, SandboxieProbeRequest, SandboxieServiceState,
    SandboxieToolEvidence, SandboxieToolPin,
};

const TOOL_NAMES: [&str; 3] = ["Start.exe", "SbieSvc.exe", "SbieDll.dll"];
const MAX_TOOL_BYTES: u64 = 128 * 1024 * 1024;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// Read at most three fixed local files and query SbieSvc status through SCM.
/// Does not load a DLL, run a tool, create a box or change service state.
pub fn probe_sandboxie(request: &SandboxieProbeRequest) -> SandboxieCapability {
    let pins = match validate_pins(&request.expected_files) {
        Ok(pins) => pins,
        Err(message) => return SandboxieCapability::unavailable(message),
    };
    let mut result = SandboxieCapability::unavailable(
        "Sandboxie-assisted capture is not implemented. Continue with dry-run package analysis.",
    );
    let candidates = if let Some(directory) = &request.installation_directory {
        if directory.trim().is_empty() {
            result
                .diagnostics
                .push("The selected installation directory is empty.".into());
            return result;
        }
        vec![PathBuf::from(directory)]
    } else {
        // These are bounded conventional locations, never executable search PATH.
        let mut paths = Vec::new();
        for variable in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(variable) {
                let candidate = PathBuf::from(base).join("Sandboxie-Plus");
                if !paths.contains(&candidate) {
                    paths.push(candidate);
                }
            }
        }
        paths
    };
    let mut installation = None;
    for candidate in candidates {
        match inspect_directory(&candidate) {
            Ok(path) => {
                installation = Some(path);
                break;
            }
            Err(message) if request.installation_directory.is_some() => {
                result.diagnostics.push(message);
                return result;
            }
            Err(_) => {}
        }
    }
    let Some(root) = installation else {
        result.diagnostics.push("No acceptable local Sandboxie-Plus installation was found. Select its installation directory explicitly if installed elsewhere.".into());
        return result;
    };
    result.installation_directory = Some(root.to_string_lossy().into_owned());
    result.service_state = query_service_state();
    result.tools = TOOL_NAMES
        .iter()
        .map(|name| inspect_tool(&root, name, pins.get(&name.to_ascii_lowercase()).copied()))
        .collect();
    let readable = result.tools.iter().all(|tool| tool.sha256.is_some());
    let matched = readable && result.tools.iter().all(|tool| tool.pin_matched);
    result.status = if matched {
        SandboxieCapabilityStatus::IdentityVerified
    } else if readable {
        SandboxieCapabilityStatus::Detected
    } else {
        SandboxieCapabilityStatus::Unavailable
    };
    if readable && !matched {
        result.diagnostics.push(
            "Binary identities are not fully pinned. Discovery alone does not establish trust."
                .into(),
        );
    }
    if result.service_state != SandboxieServiceState::Running {
        result.diagnostics.push(
            "The named SbieSvc service is not confirmed running. No service action was attempted."
                .into(),
        );
    }
    result.limitations.push("SCM status is read-only and does not authenticate the running service image or establish a usable sandbox.".into());
    result
}

fn validate_pins(pins: &[SandboxieToolPin]) -> Result<BTreeMap<String, &SandboxieToolPin>, String> {
    if pins.len() > TOOL_NAMES.len() {
        return Err("Too many Sandboxie tool pins.".into());
    }
    let mut result = BTreeMap::new();
    for pin in pins {
        let name = pin.name.to_ascii_lowercase();
        if !TOOL_NAMES
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&pin.name))
            || pin.sha256.len() != 64
            || !pin.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            || pin.bytes < 64
            || pin.bytes > MAX_TOOL_BYTES
            || result.insert(name, pin).is_some()
        {
            return Err("Sandboxie pins must contain unique fixed tool names, bounded byte lengths and exact SHA-256 values.".into());
        }
    }
    Ok(result)
}

pub(super) fn inspect_directory(path: &Path) -> Result<PathBuf, String> {
    let text = path.to_string_lossy();
    if text.len() > 32760 || text.chars().any(char::is_control) {
        return Err("Invalid installation path.".into());
    }
    // Reject Win32 aliases before any filesystem call, including components
    // which Path::components would otherwise normalize away.
    for part in text
        .get(2..)
        .unwrap_or("")
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
    {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| number.len() == 1 && matches!(number.as_bytes()[0], b'1'..=b'9'));
        if part == "." || part == ".." || reserved {
            return Err(
                "Installation paths cannot contain device names or relative aliases.".into(),
            );
        }
    }
    let components = path.components().collect::<Vec<_>>();
    if !matches!(components.first(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        || !matches!(components.get(1), Some(Component::RootDir))
        || components.iter().skip(2).any(|part| !matches!(part, Component::Normal(name) if !name.to_string_lossy().ends_with('.') && !name.to_string_lossy().ends_with(' ') && !name.to_string_lossy().contains(':')))
    { return Err("Select an absolute local installation path without aliases or device syntax.".into()); }
    let drive = format!("{}\\", &text[..2]);
    let wide = drive.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
    if !matches!(kind, 2 | 3 | 6) {
        return Err("Remote or unknown installation volumes are not inspected.".into());
    }
    let mut ancestor = PathBuf::new();
    for part in components {
        ancestor.push(part.as_os_str());
        // Prefix alone (C:) is not an absolute ancestor.
        if ancestor.as_os_str().len() <= 2 {
            continue;
        }
        let metadata = fs::symlink_metadata(&ancestor)
            .map_err(|_| "Installation ancestor is missing or unreadable.")?;
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(
                "Installation ancestors must be local directories without reparse points.".into(),
            );
        }
    }
    Ok(path.to_path_buf())
}

fn inspect_tool(root: &Path, name: &str, pin: Option<&SandboxieToolPin>) -> SandboxieToolEvidence {
    let path = root.join(name);
    let mut result = SandboxieToolEvidence {
        name: name.into(),
        path: path.to_string_lossy().into_owned(),
        bytes: None,
        sha256: None,
        pin_matched: false,
        diagnostic: None,
    };
    let inspect = || -> Result<(u64, String), String> {
        inspect_directory(root)?;
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(|_| "Tool is missing, locked or unreadable.")?;
        let metadata = file
            .metadata()
            .map_err(|_| "Cannot inspect tool metadata.")?;
        if !metadata.is_file()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || !(64..=MAX_TOOL_BYTES).contains(&metadata.len())
        {
            return Err("Tool must be a bounded regular file without a reparse point.".into());
        }
        let mut header = [0; 64];
        file.read_exact(&mut header)
            .map_err(|_| "Cannot read tool header.")?;
        if header[..2] != *b"MZ" {
            return Err("Tool lacks the Windows executable header.".into());
        }
        let pe_offset =
            u32::from_le_bytes(header[60..64].try_into().expect("fixed header range")) as u64;
        if pe_offset < 64
            || pe_offset
                .checked_add(24)
                .is_none_or(|end| end > metadata.len())
        {
            return Err("Tool PE header offset is out of range.".into());
        }
        file.seek(SeekFrom::Start(pe_offset))
            .map_err(|_| "Cannot seek to tool PE header.")?;
        let mut pe = [0; 24];
        file.read_exact(&mut pe)
            .map_err(|_| "Cannot read tool PE header.")?;
        if pe[..4] != *b"PE\0\0" {
            return Err("Tool lacks a PE signature.".into());
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|_| "Cannot rewind tool.")?;
        let hash = sha256_range(&mut file, 0, metadata.len()).map_err(|_| "Cannot hash tool.")?;
        inspect_directory(root)?;
        Ok((metadata.len(), hex::encode(hash)))
    };
    match inspect() {
        Ok((bytes, hash)) => {
            result.pin_matched =
                pin.is_some_and(|pin| pin.bytes == bytes && pin.sha256.eq_ignore_ascii_case(&hash));
            result.bytes = Some(bytes);
            result.sha256 = Some(hash);
            if pin.is_some() && !result.pin_matched {
                result.diagnostic = Some("Configured binary pin does not match.".into());
            }
        }
        Err(message) => result.diagnostic = Some(message),
    }
    result
}

#[repr(C)]
#[derive(Default)]
struct ServiceStatusProcess {
    service_type: u32,
    current_state: u32,
    controls_accepted: u32,
    win32_exit_code: u32,
    service_specific_exit_code: u32,
    checkpoint: u32,
    wait_hint: u32,
    process_id: u32,
    service_flags: u32,
}

fn query_service_state() -> SandboxieServiceState {
    // SC_MANAGER_CONNECT and SERVICE_QUERY_STATUS only; neither permits changes.
    let manager = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), 1) };
    if manager.is_null() {
        return SandboxieServiceState::Unknown;
    }
    let name = "SbieSvc\0".encode_utf16().collect::<Vec<_>>();
    let service = unsafe { OpenServiceW(manager, name.as_ptr(), 4) };
    if service.is_null() {
        let error = std::io::Error::last_os_error().raw_os_error();
        unsafe {
            CloseServiceHandle(manager);
        }
        return if error == Some(1060) {
            SandboxieServiceState::Missing
        } else {
            SandboxieServiceState::Unknown
        };
    }
    let mut status = ServiceStatusProcess::default();
    let mut needed = 0;
    let ok = unsafe {
        QueryServiceStatusEx(
            service,
            0,
            (&mut status as *mut ServiceStatusProcess).cast(),
            std::mem::size_of::<ServiceStatusProcess>() as u32,
            &mut needed,
        )
    };
    unsafe {
        CloseServiceHandle(service);
        CloseServiceHandle(manager);
    }
    if ok == 0 {
        return SandboxieServiceState::Unknown;
    }
    match status.current_state {
        1 => SandboxieServiceState::Stopped,
        4 => SandboxieServiceState::Running,
        2 | 3 | 5 | 6 | 7 => SandboxieServiceState::Transitioning,
        _ => SandboxieServiceState::Unknown,
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenSCManagerW(
        machine: *const u16,
        database: *const u16,
        access: u32,
    ) -> *mut std::ffi::c_void;
    fn OpenServiceW(
        manager: *mut std::ffi::c_void,
        name: *const u16,
        access: u32,
    ) -> *mut std::ffi::c_void;
    fn QueryServiceStatusEx(
        service: *mut std::ffi::c_void,
        level: u32,
        buffer: *mut u8,
        size: u32,
        needed: *mut u32,
    ) -> i32;
    fn CloseServiceHandle(handle: *mut std::ffi::c_void) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(name: &str) -> SandboxieToolPin {
        SandboxieToolPin {
            name: name.into(),
            sha256: "a".repeat(64),
            bytes: 1024,
        }
    }

    #[test]
    fn probe_rejects_arbitrary_or_duplicate_tool_names_before_io() {
        assert!(validate_pins(&[pin("../private.key")]).is_err());
        assert!(validate_pins(&[pin("Start.exe"), pin("START.EXE")]).is_err());
        assert!(validate_pins(&[pin("Start.exe"), pin("SbieSvc.exe"), pin("SbieDll.dll")]).is_ok());
        let mut invalid = pin("Start.exe");
        invalid.sha256 = "not a hash".into();
        assert!(validate_pins(&[invalid]).is_err());
    }

    #[test]
    fn invalid_configuration_falls_back_without_execution_authority() {
        let result = probe_sandboxie(&SandboxieProbeRequest {
            installation_directory: Some("\\\\server\\share".into()),
            expected_files: vec![pin("unexpected.exe")],
        });
        assert_eq!(result.status, SandboxieCapabilityStatus::Unavailable);
        assert!(!result.execution_supported);
        assert!(!result.service_identity_verified);
        assert_eq!(result.fallback, "dryRunAnalysis");
        assert!(result.tools.is_empty());
    }

    #[test]
    fn authored_remote_and_relative_paths_are_rejected_without_following_them() {
        for path in [
            "\\\\server\\share",
            "//server/share",
            "C:relative",
            ".",
            "\\\\?\\C:\\tools",
        ] {
            assert!(inspect_directory(Path::new(path)).is_err(), "{path}");
        }
    }
}

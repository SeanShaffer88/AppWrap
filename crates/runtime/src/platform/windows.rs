//! Windows system integration. All process execution uses argument vectors and
//! validated values; no manifest text is ever passed to a command shell.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::windows::{ffi::OsStrExt, fs::MetadataExt, process::CommandExt};
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use appwrap_core::condition::RegistryHive;
use appwrap_core::crypto::hardware_id_parts;
use appwrap_core::error::IoContext;
use appwrap_core::manifest::{
    EnvironmentOperation, EnvironmentScope, FileAssociation, FirewallAction, FirewallDirection,
    FirewallProtocol, FirewallRule, InstallScope, Prerequisite, PrerequisiteKind, RegistryValue,
    ServiceDefinition, ServiceStartType, ShortcutDefinition, ShortcutLocation,
};
use appwrap_core::{Architecture, Error, Result, Version};
use winreg::enums::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE, REG_BINARY,
};
use winreg::RegKey;

pub struct InstanceMutex {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

impl Drop for InstanceMutex {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

pub fn acquire_instance_mutex(app_id: &str, per_machine: bool) -> Result<InstanceMutex> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let scope = if per_machine { "Global" } else { "Local" };
    let name = format!("{scope}\\AppWrap.{app_id}.Install");
    let wide = wide_null(&name);
    let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 1, wide.as_ptr()) };
    if handle.is_null() {
        return Err(Error::message("Could not create the installer mutex"));
    }
    let error = unsafe { GetLastError() };
    if error == ERROR_ALREADY_EXISTS {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
        return Err(Error::message(
            "Another AppWrap installer is already running for this application",
        ));
    }
    Ok(InstanceMutex { handle })
}

pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{
        CheckTokenMembership, CreateWellKnownSid, WinBuiltinAdministratorsSid,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    let mut administrators = [0u8; 68];
    let mut size = 0u32;
    unsafe {
        if CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            std::ptr::null_mut(),
            administrators.as_mut_ptr().cast(),
            &mut size,
        ) == 0
        {
            return false;
        }
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            windows_sys::Win32::Security::TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return false;
        }
        let mut member = 0;
        let result = CheckTokenMembership(token, administrators.as_mut_ptr().cast(), &mut member)
            != 0
            && member != 0;
        CloseHandle(token);
        result
    }
}

/// Open a local path with the Windows shell. Kept behind the platform adapter
/// so headless cores never depend on Explorer or native window APIs.
/// True only when this process has access to the visible interactive input
/// desktop. Used to keep crash dialogs and editors out of CI and headless jobs.
pub fn is_interactive_desktop() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, DESKTOP_READOBJECTS,
    };
    unsafe {
        let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desktop.is_null() {
            return false;
        }
        CloseDesktop(desktop);
        true
    }
}

pub fn open_path(path: impl AsRef<Path>) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let path = wide_null(&path.as_ref().to_string_lossy());
    let verb = wide_null("open");
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err(Error::message("Windows could not open the requested path"))
    } else {
        Ok(())
    }
}

pub fn elevation_arguments() -> Result<Vec<String>> {
    Ok(std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect())
}

pub fn relaunch_elevated(arguments: &[String]) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let executable = std::env::current_exe().map_err(|source| Error::Io {
        path: PathBuf::from("current_exe"),
        source,
    })?;
    let directory = executable.parent().and_then(Path::to_str).unwrap_or("C:\\");
    let executable = wide_null(&executable.to_string_lossy());
    let parameters = wide_null(&quote_windows_arguments(arguments));
    let directory = wide_null(directory);
    let verb = wide_null("runas");
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            executable.as_ptr(),
            parameters.as_ptr(),
            directory.as_ptr(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        Err(Error::message(
            "Windows did not approve the elevation request",
        ))
    } else {
        Ok(())
    }
}

pub fn os_version() -> Version {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm
        .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion")
        .ok();
    let mut build = key
        .as_ref()
        .and_then(|key| key.get_value::<String, _>("CurrentBuildNumber").ok())
        .unwrap_or_else(|| "22631".into());
    let mut major = key
        .as_ref()
        .and_then(|key| key.get_value::<u32, _>("CurrentMajorVersionNumber").ok())
        .unwrap_or(10);
    let mut minor = key
        .as_ref()
        .and_then(|key| key.get_value::<u32, _>("CurrentMinorVersionNumber").ok())
        .unwrap_or(0);
    if key.is_none() {
        major = 10;
        minor = 0;
        build = "22631".into();
    }
    Version::parse(&format!("{major}.{minor}.{build}"))
        .unwrap_or_else(|_| Version::parse("10.0.22631").unwrap())
}

pub fn architecture() -> Architecture {
    match std::env::consts::ARCH {
        "x86_64" => Architecture::X64,
        "x86" => Architecture::X86,
        "aarch64" => Architecture::Arm64,
        _ => Architecture::Any,
    }
}

pub fn hardware_id() -> Result<String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let crypto = hklm
        .open_subkey_with_flags(
            "SOFTWARE\\Microsoft\\Cryptography",
            KEY_READ | KEY_WOW64_64KEY,
        )
        .map_err(|_| Error::message("Could not read the machine GUID"))?;
    let guid = crypto
        .get_value::<String, _>("MachineGuid")
        .map_err(|_| Error::message("Machine GUID is unavailable"))?;
    let computer = std::env::var("COMPUTERNAME").unwrap_or_default();
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let install = hklm
        .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion")
        .and_then(|key| key.get_value::<String, _>("InstallDate"))
        .unwrap_or_default();
    Ok(hardware_id_parts(&[&guid, &computer, &drive, &install]))
}

pub fn system_appearance() -> (String, String) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let theme = hkcu
        .open_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .ok()
        .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme").ok())
        .map(|value| if value == 0 { "dark" } else { "light" }.to_owned())
        .unwrap_or_else(|| "dark".to_owned());
    let accent = hkcu
        .open_subkey("SOFTWARE\\Microsoft\\Windows\\DShell\\Settings")
        .ok()
        .and_then(|key| key.get_value::<u32, _>("AccentColor").ok())
        .map(abgr_to_css)
        .unwrap_or_else(|| "#88c0d0".to_owned());
    (theme, accent)
}

fn abgr_to_css(value: u32) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        (value >> 16) & 0xff,
        (value >> 8) & 0xff,
        value & 0xff
    )
}

pub fn webview2_available() -> bool {
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let root = RegKey::predef(hive);
        for path in [
            "SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
            "SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ] {
            if let Ok(key) = root.open_subkey(path) {
                if key.get_value::<String, _>("pv").ok().is_some() {
                    return true;
                }
            }
        }
    }
    [
        "ProgramFiles(x86)\\Microsoft\\EdgeWebView\\Application",
        "ProgramFiles\\Microsoft\\EdgeWebView\\Application",
    ]
    .iter()
    .any(|path| {
        std::env::var_os(path)
            .map(PathBuf::from)
            .map(|path| path.is_dir())
            .unwrap_or(false)
    })
}

pub fn detect_prerequisite(prerequisite: &Prerequisite) -> Result<(bool, String)> {
    let (found, message) = match &prerequisite.kind {
        PrerequisiteKind::Windows { version } => (
            os_version() >= *version,
            format!("Windows {} or newer is required", version),
        ),
        PrerequisiteKind::WebView2 => (
            webview2_available(),
            "Microsoft Edge WebView2 Runtime is required".into(),
        ),
        PrerequisiteKind::DotNetDesktop { version } => {
            let found = registry_root_exists(HKEY_LOCAL_MACHINE, "SOFTWARE\\dotnet\\Setup\\InstalledVersions\\x64\\sharedfx\\Microsoft.WindowsDesktop.App");
            (
                found,
                format!(".NET Desktop Runtime {version} or newer is required"),
            )
        }
        PrerequisiteKind::DotNetRuntime { version } => {
            let found = registry_root_exists(
                HKEY_LOCAL_MACHINE,
                "SOFTWARE\\dotnet\\Setup\\InstalledVersions\\x64\\sharedfx\\Microsoft.NETCore.App",
            );
            (
                found,
                format!(".NET Runtime {version} or newer is required"),
            )
        }
        PrerequisiteKind::VcRedist {
            architecture,
            version,
        } => {
            let node = match architecture {
                Architecture::X86 => "x86",
                _ => "x64",
            };
            let path = format!("SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\{node}");
            let installed = RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
                .ok()
                .and_then(|key| key.get_value::<u32, _>("Installed").ok())
                .unwrap_or(0)
                != 0;
            (
                installed,
                format!("Visual C++ {node} Redistributable {version} or newer is required"),
            )
        }
        PrerequisiteKind::File {
            path,
            minimum_version,
        } => {
            let found = Path::new(path).is_file();
            let _ = minimum_version;
            (found, format!("Required file is missing: {path}"))
        }
        PrerequisiteKind::Registry {
            hive,
            path,
            name,
            expected,
        } => {
            let actual = read_registry(*hive, path, name).ok().flatten();
            (
                actual.as_deref() == Some(expected.as_str()),
                format!("Required registry value does not match: {path}\\{name}"),
            )
        }
        PrerequisiteKind::Command {
            executable,
            arguments,
            success_exit,
        } => {
            let status = run_process(
                executable,
                arguments,
                Path::new("."),
                Duration::from_secs(30),
            )
            .map(|result| result.status.code().unwrap_or(-1));
            (
                status.as_ref().ok() == Some(success_exit),
                format!("Prerequisite command failed: {executable}"),
            )
        }
        PrerequisiteKind::PowerShell { script, arguments } => {
            let found = script.is_file();
            let _ = arguments;
            (
                found,
                format!("Prerequisite script is unavailable: {}", script.display()),
            )
        }
    };
    Ok((found, message))
}

fn registry_root_exists(hive: winreg::HKEY, path: &str) -> bool {
    RegKey::predef(hive)
        .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
        .is_ok()
}

pub fn install_prerequisite_bundle(prerequisite: &Prerequisite, bundle: &Path) -> Result<()> {
    let status = run_process(
        bundle,
        &prerequisite.silent_args,
        bundle.parent().unwrap_or(Path::new(".")),
        Duration::from_secs(1800),
    )?;
    if !status.status.success() {
        return Err(Error::message(format!(
            "Prerequisite '{}' installer failed",
            prerequisite.name
        )));
    }
    Ok(())
}

pub fn read_registry(hive: RegistryHive, path: &str, name: &str) -> Result<Option<String>> {
    Ok(
        read_registry_value(hive, path, name)?.and_then(|value| match value {
            RegistryValue::String(value) | RegistryValue::ExpandString(value) => Some(value),
            RegistryValue::DWord(value) => Some(value.to_string()),
            RegistryValue::QWord(value) => Some(value.to_string()),
            _ => None,
        }),
    )
}

pub fn read_registry_value(
    hive: appwrap_core::condition::RegistryHive,
    path: &str,
    name: &str,
) -> Result<Option<RegistryValue>> {
    use winreg::enums::{REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_QWORD, REG_SZ};
    let key = match open_registry(hive, path, false) {
        Ok(key) => key,
        Err(_) => return Ok(None),
    };
    let raw = match key.get_raw_value(name) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    let value = match raw.vtype {
        REG_SZ | REG_EXPAND_SZ => {
            let units = raw
                .bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
                .collect::<Vec<_>>();
            let text = String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_owned();
            if raw.vtype == REG_SZ {
                RegistryValue::String(text)
            } else {
                RegistryValue::ExpandString(text)
            }
        }
        REG_DWORD if raw.bytes.len() >= 4 => {
            RegistryValue::DWord(u32::from_le_bytes(raw.bytes[..4].try_into().unwrap()))
        }
        REG_QWORD if raw.bytes.len() >= 8 => {
            RegistryValue::QWord(u64::from_le_bytes(raw.bytes[..8].try_into().unwrap()))
        }
        REG_BINARY => RegistryValue::Binary(raw.bytes),
        REG_MULTI_SZ => {
            let units = raw
                .bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
                .collect::<Vec<_>>();
            RegistryValue::MultiString(
                String::from_utf16_lossy(&units)
                    .split('\0')
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

pub fn delete_registry_key(hive: RegistryHive, path: &str) -> Result<()> {
    let root = match hive {
        RegistryHive::Hkcu => RegKey::predef(HKEY_CURRENT_USER),
        RegistryHive::Hklm => RegKey::predef(HKEY_LOCAL_MACHINE),
    };
    match root.delete_subkey(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(registry_error(error)),
    }
}

pub fn write_registry(
    hive: appwrap_core::condition::RegistryHive,
    path: &str,
    name: &str,
    value: &RegistryValue,
) -> Result<()> {
    let key = open_registry(hive, path, true)?;
    match value {
        RegistryValue::String(value) => {
            key.set_value(name, &value.as_str())
                .map_err(registry_error)?;
        }
        RegistryValue::ExpandString(value) => {
            use winreg::enums::REG_EXPAND_SZ;
            let raw = winreg::RegValue {
                vtype: REG_EXPAND_SZ,
                bytes: wide_null(value)
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            };
            key.set_raw_value(name, &raw).map_err(registry_error)?;
        }
        RegistryValue::DWord(value) => {
            key.set_value(name, value).map_err(registry_error)?;
        }
        RegistryValue::QWord(value) => {
            key.set_value(name, value).map_err(registry_error)?;
        }
        RegistryValue::Binary(value) => {
            let raw = winreg::RegValue {
                vtype: REG_BINARY,
                bytes: value.clone(),
            };
            key.set_raw_value(name, &raw).map_err(registry_error)?;
        }
        RegistryValue::MultiString(value) => {
            key.set_value(name, value).map_err(registry_error)?;
        }
    }
    Ok(())
}

pub fn delete_registry(hive: RegistryHive, path: &str, name: &str) -> Result<()> {
    let key = open_registry(hive, path, true)?;
    key.delete_value(name).map_err(registry_error)?;
    Ok(())
}

fn open_registry(hive: RegistryHive, path: &str, write: bool) -> Result<winreg::RegKey> {
    let root = match hive {
        RegistryHive::Hkcu => RegKey::predef(HKEY_CURRENT_USER),
        RegistryHive::Hklm => RegKey::predef(HKEY_LOCAL_MACHINE),
    };
    if write {
        root.create_subkey_with_flags(path, KEY_WRITE | KEY_WOW64_64KEY)
            .map(|(key, _)| key)
            .map_err(registry_error)
    } else {
        root.open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
            .map_err(registry_error)
    }
}

fn registry_error(error: std::io::Error) -> Error {
    Error::message(format!("Registry operation failed: {error}"))
}

pub fn apply_environment(
    name: &str,
    value: &str,
    scope: EnvironmentScope,
    operation: EnvironmentOperation,
) -> Result<()> {
    let (hive, path) = match scope {
        EnvironmentScope::User => (RegistryHive::Hkcu, "Environment"),
        EnvironmentScope::Machine => (
            RegistryHive::Hklm,
            "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment",
        ),
    };
    match operation {
        EnvironmentOperation::Remove => {
            let _ = delete_registry(hive, path, name);
        }
        EnvironmentOperation::Set => write_registry(
            hive,
            path,
            name,
            &RegistryValue::ExpandString(value.to_owned()),
        )?,
        EnvironmentOperation::Append | EnvironmentOperation::Prepend => {
            let existing = read_registry(hive, path, name)?.unwrap_or_default();
            let updated = if existing.is_empty() {
                value.to_owned()
            } else if operation == EnvironmentOperation::Append {
                format!("{existing};{value}")
            } else {
                format!("{value};{existing}")
            };
            write_registry(hive, path, name, &RegistryValue::ExpandString(updated))?;
        }
    }
    broadcast_environment_change();
    Ok(())
}

fn broadcast_environment_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let environment = wide_null("Environment");
    unsafe {
        SendMessageTimeoutW(
            std::ptr::null_mut(),
            WM_SETTINGCHANGE,
            0,
            environment.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            std::ptr::null_mut(),
        );
    }
}

pub fn apply_association(
    root: &Path,
    association: &FileAssociation,
    version: &Version,
    arch: Architecture,
) -> Result<()> {
    let executable = resolve_target(root, &association.executable, version, arch)?;
    let command = if association.arguments.is_empty() {
        format!("\"{}\" \"%1\"", executable.display())
    } else {
        format!(
            "\"{}\" {} \"%1\"",
            executable.display(),
            association.arguments
        )
    };
    write_registry(
        RegistryHive::Hkcu,
        &format!("Software\\Classes\\{}", association.extension),
        "",
        &RegistryValue::String(association.prog_id.clone()),
    )?;
    write_registry(
        RegistryHive::Hkcu,
        &format!(
            "Software\\Classes\\{}\\shell\\open\\command",
            association.prog_id
        ),
        "",
        &RegistryValue::String(command),
    )?;
    if let Some(icon) = &association.icon {
        write_registry(
            RegistryHive::Hkcu,
            &format!("Software\\Classes\\{}\\DefaultIcon", association.prog_id),
            "",
            &RegistryValue::String(
                resolve_target(root, icon, version, arch)?
                    .to_string_lossy()
                    .into_owned(),
            ),
        )?;
    }
    Ok(())
}

pub fn remove_association(association: &FileAssociation) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let _ = hkcu.delete_subkey(format!(
        "Software\\Classes\\{}\\shell\\open\\command",
        association.prog_id
    ));
    let _ = hkcu.delete_subkey(format!(
        "Software\\Classes\\{}\\DefaultIcon",
        association.prog_id
    ));
    let _ = hkcu.delete_subkey(format!("Software\\Classes\\{}", association.prog_id));
    Ok(())
}

pub fn create_shortcut(
    root: &Path,
    shortcut: &ShortcutDefinition,
    scope: InstallScope,
    version: &Version,
    arch: Architecture,
) -> Result<PathBuf> {
    create_shortcut_inner(root, shortcut, scope, version, arch, None)
}

pub(crate) fn create_guarded_shortcut(
    root: &Path,
    shortcut: &ShortcutDefinition,
    scope: InstallScope,
    version: &Version,
    arch: Architecture,
    before_publish: &mut dyn FnMut(&ShortcutIdentity) -> Result<()>,
) -> Result<PathBuf> {
    create_shortcut_inner(root, shortcut, scope, version, arch, Some(before_publish))
}

type ShortcutPublishHook<'a> = dyn FnMut(&ShortcutIdentity) -> Result<()> + 'a;

fn create_shortcut_inner(
    root: &Path,
    shortcut: &ShortcutDefinition,
    scope: InstallScope,
    version: &Version,
    arch: Architecture,
    mut before_publish: Option<&mut ShortcutPublishHook<'_>>,
) -> Result<PathBuf> {
    let guarded = before_publish.is_some();
    // Only the live writer resolves the executable. Before extraction and
    // during preview it is normal for its file to be absent.
    let target = resolve_target(root, &shortcut.target, version, arch)?;
    if !fs::metadata(&target).context(&target)?.is_file() {
        return Err(Error::Validation("shortcut target must be a file".into()));
    }
    let working_dir = shortcut
        .working_dir
        .as_ref()
        .map(|value| resolve_target(root, value, version, arch))
        .transpose()?
        .unwrap_or_else(|| target.parent().unwrap_or(root).to_path_buf());
    if !fs::metadata(&working_dir).context(&working_dir)?.is_dir() {
        return Err(Error::Validation(
            "shortcut working directory must be a directory".into(),
        ));
    }
    let icon = shortcut
        .icon
        .as_ref()
        .and_then(|value| resolve_target(root, value, version, arch).ok())
        .filter(|value| value.is_file())
        .unwrap_or_else(|| target.clone());
    let target = shortcut_local_path(&target)?;
    let working_dir = shortcut_local_path(&working_dir)?;
    let icon = shortcut_local_path(&icon)?;
    let path = shortcut_path(shortcut, scope)?;
    let directory = path
        .parent()
        .ok_or_else(|| Error::Validation("shortcut folder is unavailable".into()))?;
    fs::create_dir_all(directory).context(directory)?;
    let previous = shortcut_metadata(&path)?;
    if guarded && previous.is_some() {
        return Err(Error::Validation(
            "The new shortcut name is occupied; it was not changed".into(),
        ));
    }

    // COM writes and verifies a staged link first. No existing shortcut is
    // opened for writing; a collision with a different target fails closed.
    static NEXT_SHORTCUT: AtomicU64 = AtomicU64::new(0);
    let staging = directory.join(format!(
        ".appwrap-shortcut-{}-{}",
        std::process::id(),
        NEXT_SHORTCUT.fetch_add(1, Ordering::Relaxed),
    ));
    fs::create_dir(&staging).context(&staging)?;
    let pending = staging.join("Pending.lnk");
    let staging_hold = if guarded {
        Some(crate::retained_directory::HeldLocation::open_for_publish(
            &staging, true,
        )?)
    } else {
        None
    };
    let mut guarded_pending_identity = None;
    let result = (|| {
        let request = serde_json::json!({
            "existing": previous.as_ref().map(|_| path.as_path()),
            "pending": &pending,
            "target": &target,
            "arguments": &shortcut.arguments,
            "working_dir": &working_dir,
            "icon": &icon,
        });
        // e.g., an apostrophe or a PowerShell expression in Arguments must
        // stay data. The fixed script receives only encoded JSON, never code.
        let request = hex::encode(serde_json::to_vec(&request)?);
        let result = run_powershell_text(
            include_str!("write-shortcut.ps1"),
            &[request],
            Duration::from_secs(30),
        )?;
        if !result.status.success() {
            return Err(Error::message(format!(
                "Could not create shortcut '{}': {}",
                shortcut.name,
                result.stderr.trim()
            )));
        }
        if !shortcut_metadata(&pending)?.is_some_and(|file| file.len() > 0) {
            return Err(Error::message(
                "Windows did not create the expected shortcut",
            ));
        }
        let current = shortcut_metadata(&path)?;
        let fingerprint = |file: &fs::Metadata| (file.len(), file.modified().ok());
        if previous.as_ref().map(fingerprint) != current.as_ref().map(fingerprint) {
            return Err(Error::message(
                "The shortcut changed while it was being prepared",
            ));
        }
        if let Some(publish) = before_publish.as_mut() {
            let hold = staging_hold
                .as_ref()
                .ok_or_else(|| Error::Integrity("guarded staging proof missing".into()))?;
            hold.recheck()?;
            let identity = guarded_pending_command(root, shortcut, version, &pending)?;
            hold.recheck()?;
            guarded_pending_identity = Some(identity.clone());
            // Durable transaction records the exact staged identity before the
            // no-replace publish. Failure leaves foreign destination untouched.
            publish(&identity)?;
            hold.recheck()?;
            publish_verified_shortcut(&pending, &path, &identity, false)?;
        } else {
            fs::rename(&pending, &path).context(&path)?;
        }
        if !shortcut_metadata(&path)?.is_some_and(|file| file.len() > 0) {
            return Err(Error::message("The installed shortcut is missing"));
        }
        Ok(path)
    })();
    if !guarded {
        let _ = fs::remove_file(&pending);
    } else if let Some(identity) = guarded_pending_identity {
        if pending.exists() {
            let _ = remove_verified_shortcut(&pending, &identity);
        }
    }
    drop(staging_hold);
    let _ = fs::remove_dir(&staging); // never recursively remove unknown files
                                      // Guarded failures preserve the exact staging directory for diagnosis.
    result
}

/// Locate a shortcut before its target is installed. Only an ordinary leaf
/// name inside the selected Windows folder may be snapshotted or written.
pub(crate) fn installed_shortcut_choice(
    root: &Path,
    shortcut: &ShortcutDefinition,
    version: &Version,
) -> Result<bool> {
    let path = shortcut_path(shortcut, InstallScope::PerUser)?;
    if shortcut_metadata(&path)?.is_none() {
        return Ok(false);
    }
    let target = shortcut_local_path(&resolve_target(
        root,
        &shortcut.target,
        version,
        architecture(),
    )?)?;
    let request = hex::encode(serde_json::to_vec(&serde_json::json!({
        "path": &path,
        "target": &target,
        "arguments": &shortcut.arguments,
    }))?);
    let result = run_powershell_text(
        include_str!("read-shortcut-choice.ps1"),
        &[request],
        Duration::from_secs(30),
    )?;
    if !result.status.success() || result.stdout.trim() != "verified" {
        return Err(Error::Validation(format!(
            "The existing shortcut '{}' could not be verified. It was not changed.",
            shortcut.name
        )));
    }
    Ok(true)
}

pub type ShortcutIdentity = appwrap_core::journal::ShortcutFileIdentity;

pub struct OwnedShortcutRemoval {
    pub definition: ShortcutDefinition,
    pub path: PathBuf,
    pub identity: ShortcutIdentity,
    pub bytes: Vec<u8>,
}

/// Open a regular, non-linked shell link with write/delete sharing denied.
/// Read from the held object, not from a second pathname open.
fn locked_shortcut(path: &Path, delete: bool) -> Result<(fs::File, ShortcutIdentity, Vec<u8>)> {
    use std::io::Read;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_READ_DATA, FILE_SHARE_READ,
    };
    shortcut_metadata(path)?
        .ok_or_else(|| Error::Validation("The shortcut disappeared before verification".into()))?;
    let mut file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_READ_DATA | if delete { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .context(path)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error()).context(path);
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
        || info.nNumberOfLinks != 1
        || index == 0
        || file.metadata().context(path)?.len() > 1024 * 1024
    {
        return Err(Error::Validation(
            "The shortcut is linked, oversized or not a regular file".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).context(path)?;
    if bytes.len() > 1024 * 1024 {
        return Err(Error::Validation(
            "The shortcut exceeds the verification limit".into(),
        ));
    }
    let identity = ShortcutIdentity {
        volume: info.dwVolumeSerialNumber,
        index,
        sha256: appwrap_core::integrity::sha256_hex(&bytes),
    };
    Ok((file, identity, bytes))
}

/// Plan removal only of a link matching a signed predecessor's complete
/// command. Foreign/customized links are deliberately left untouched.
pub(crate) fn plan_owned_shortcut_removal(
    root: &Path,
    shortcut: &ShortcutDefinition,
    version: &Version,
) -> Result<Option<OwnedShortcutRemoval>> {
    let path = shortcut_path(shortcut, InstallScope::PerUser)?;
    plan_owned_shortcut_at(root, shortcut, version, path)
}

fn plan_owned_shortcut_at(
    root: &Path,
    shortcut: &ShortcutDefinition,
    version: &Version,
    path: PathBuf,
) -> Result<Option<OwnedShortcutRemoval>> {
    if shortcut_metadata(&path)?.is_none() {
        return Ok(None);
    }
    let parent = path
        .parent()
        .ok_or_else(|| Error::Validation("shortcut parent missing".into()))?;
    let held_parent = crate::retained_directory::HeldLocation::open_for_publish(parent, true)?;
    let (held, identity, bytes) = locked_shortcut(&path, false)?;
    let target = resolve_target(root, &shortcut.target, version, architecture())?;
    let working = shortcut
        .working_dir
        .as_ref()
        .map(|value| resolve_target(root, value, version, architecture()))
        .transpose()?
        .unwrap_or_else(|| target.parent().unwrap_or(root).to_path_buf());
    let icon = shortcut
        .icon
        .as_ref()
        .and_then(|value| resolve_target(root, value, version, architecture()).ok())
        .filter(|value| value.is_file())
        .unwrap_or_else(|| target.clone());
    let request = hex::encode(serde_json::to_vec(&serde_json::json!({
        "path": &path, "target": shortcut_local_path(&target)?, "arguments": &shortcut.arguments,
        "icon": shortcut_local_path(&icon)?,
        "working_dir": shortcut_local_path(&working)?, "strict": true,
    }))?);
    let result = run_powershell_text(
        include_str!("read-shortcut-choice.ps1"),
        &[request],
        Duration::from_secs(30),
    )?;
    // Retain the original read handle through COM inspection. The mutation
    // will separately acquire the same file object by identity and digest.
    held_parent.recheck()?;
    drop(held);
    if !result.status.success() {
        return Err(Error::Validation(format!(
            "The prior shortcut '{}' could not be verified and was not changed",
            shortcut.name
        )));
    }
    let observed: serde_json::Value = serde_json::from_str(result.stdout.trim())?;
    let observed_path = |key| {
        observed
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
    };
    let actual_icon = observed_path("icon").rsplit_once(',');
    if observed_path("arguments") != shortcut.arguments
        || !canonical_shortcut_path_matches(observed_path("target"), &target)
        || !canonical_shortcut_path_matches(observed_path("working_dir"), &working)
        || !actual_icon.is_some_and(|(path, index)| {
            index.trim() == "0" && canonical_shortcut_path_matches(path, &icon)
        })
    {
        return Ok(None);
    }
    Ok(Some(OwnedShortcutRemoval {
        definition: shortcut.clone(),
        path,
        identity,
        bytes,
    }))
}

fn canonical_shortcut_path_matches(actual: &str, expected: &Path) -> bool {
    let Ok(actual) = shortcut_local_path(Path::new(actual)) else {
        return false;
    };
    let Ok(expected) = shortcut_local_path(expected) else {
        return false;
    };
    // Don't touch an unrelated drive or follow a foreign reparse point.
    if !actual
        .components()
        .next()
        .zip(expected.components().next())
        .is_some_and(|(left, right)| {
            left.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
        })
        || crate::install_journal::reject_linked_path(&actual).is_err()
    {
        return false;
    }
    // The canonical comparison disambiguates case-sensitive sibling names and
    // legitimate 8.3 aliases. No string-only ownership proof is sufficient.
    match (fs::canonicalize(&actual), fs::canonicalize(&expected)) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => false,
    }
}
pub(crate) fn remove_verified_shortcut(path: &Path, expected: &ShortcutIdentity) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let (file, actual, _) = locked_shortcut(path, true)?;
    if &actual != expected {
        return Err(Error::Validation(
            "The shortcut changed after verification; it was not removed".into(),
        ));
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error()).context(path);
    }
    drop(file);
    Ok(())
}

/// Rollback may recreate the prior bytes but must never overwrite a new link
/// occupying that name. Restoration uses create_new rather than copy/replace.
pub(crate) fn restore_verified_shortcut(
    path: &Path,
    backup: &Path,
    expected: &ShortcutIdentity,
) -> Result<()> {
    let (_, backup_identity, bytes) = locked_shortcut(backup, false)?;
    if backup_identity.sha256 != expected.sha256 {
        return Err(Error::Integrity(
            "The saved shortcut backup failed its digest check".into(),
        ));
    }
    if shortcut_metadata(path)?.is_some() {
        let (_, existing, _) = locked_shortcut(path, false)?;
        if existing.sha256 == expected.sha256 {
            return Ok(());
        }
        return Err(Error::Validation(
            "A different shortcut now occupies the previous name; rollback preserved it".into(),
        ));
    }
    let mut restored = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .context(path)?;
    restored.write_all(&bytes).context(path)?;
    restored.sync_all().context(path)?;
    Ok(())
}
/// An unchanged, fully verified Shell link moved within one known folder.
/// The same physical file identity is recorded durably before the move.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct GuardedShortcutRename {
    pub old: ShortcutDefinition,
    pub new: ShortcutDefinition,
    pub old_path: PathBuf,
    pub new_path: PathBuf,
    pub identity: ShortcutIdentity,
}

impl GuardedShortcutRename {
    fn verify_paths(&self) -> Result<()> {
        if self.old.location != self.new.location
            || self.old_path.parent() != self.new_path.parent()
            || shortcut_path(&self.old, InstallScope::PerUser)? != self.old_path
            || shortcut_path(&self.new, InstallScope::PerUser)? != self.new_path
            || self.old_path == self.new_path
        {
            return Err(Error::Integrity(
                "Guarded shortcut rename paths differ".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn plan(
        root: &Path,
        old: &ShortcutDefinition,
        new: &ShortcutDefinition,
        version: &Version,
    ) -> Result<Self> {
        let owned = plan_owned_shortcut_removal(root, old, version)?.ok_or_else(|| {
            Error::Validation(
                "The former enabled shortcut is absent or not owned; no rename was attempted"
                    .into(),
            )
        })?;
        let new_path = shortcut_path(new, InstallScope::PerUser)?;
        if shortcut_metadata(&new_path)?.is_some() {
            return Err(Error::Validation(
                "The renamed shortcut destination is occupied; it was not changed".into(),
            ));
        }
        let plan = Self {
            old: old.clone(),
            new: new.clone(),
            old_path: owned.path,
            new_path,
            identity: owned.identity,
        };
        plan.verify_paths()?;
        Ok(plan)
    }

    fn matches(&self, path: &Path) -> Result<bool> {
        if shortcut_metadata(path)?.is_none() {
            return Ok(false);
        }
        let (_, actual, _) = locked_shortcut(path, false)?;
        Ok(actual == self.identity)
    }

    pub(crate) fn apply(&self) -> Result<()> {
        self.verify_paths()?;
        if self.matches(&self.old_path)? {
            return rename_verified_shortcut(&self.old_path, &self.new_path, &self.identity);
        }
        // A durable transaction may resume after the exact no-replace rename.
        if shortcut_metadata(&self.old_path)?.is_none() && self.matches(&self.new_path)? {
            return Ok(());
        }
        Err(Error::Validation(
            "The verified shortcut changed before rename; no link was overwritten".into(),
        ))
    }

    pub(crate) fn verify_restore(&self) -> Result<()> {
        self.verify_paths()?;
        if self.matches(&self.old_path)? {
            return Ok(());
        }
        if shortcut_metadata(&self.old_path)?.is_none() && self.matches(&self.new_path)? {
            return Ok(());
        }
        Err(Error::Validation("Shortcut rollback cannot prove the former or renamed link; existing links were preserved".into()))
    }

    pub(crate) fn verify_signed_command(&self, root: &Path, version: &Version) -> Result<()> {
        self.verify_restore()?;
        let (definition, path) = if self.matches(&self.old_path)? {
            (&self.old, &self.old_path)
        } else {
            (&self.new, &self.new_path)
        };
        let owned =
            plan_owned_shortcut_at(root, definition, version, path.clone())?.ok_or_else(|| {
                Error::Validation("The saved shortcut no longer matches the signed command".into())
            })?;
        if owned.identity != self.identity {
            return Err(Error::Validation(
                "The saved shortcut identity differs".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn restore(&self) -> Result<()> {
        self.verify_restore()?;
        if self.matches(&self.old_path)? {
            return Ok(());
        }
        rename_verified_shortcut(&self.new_path, &self.old_path, &self.identity)
    }
}

fn rename_verified_shortcut(from: &Path, to: &Path, expected: &ShortcutIdentity) -> Result<()> {
    publish_verified_shortcut(from, to, expected, true)
}

fn publish_verified_shortcut(
    from: &Path,
    to: &Path,
    expected: &ShortcutIdentity,
    same_parent: bool,
) -> Result<()> {
    use std::mem::{offset_of, size_of};
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, SetFileInformationByHandle, FILE_RENAME_INFO,
    };
    #[repr(C)]
    struct RenameBuffer {
        flags: u32,
        root: HANDLE,
        length: u32,
        name: [u16; 1024],
    }
    const _: () = {
        assert!(offset_of!(RenameBuffer, root) == offset_of!(FILE_RENAME_INFO, RootDirectory));
        assert!(offset_of!(RenameBuffer, length) == offset_of!(FILE_RENAME_INFO, FileNameLength));
        assert!(offset_of!(RenameBuffer, name) == offset_of!(FILE_RENAME_INFO, FileName));
    };
    let parent = to
        .parent()
        .ok_or_else(|| Error::Validation("shortcut folder missing".into()))?;
    let source_parent = from
        .parent()
        .ok_or_else(|| Error::Validation("shortcut source folder missing".into()))?;
    if (same_parent && source_parent != parent)
        || (!same_parent
            && (source_parent.parent() != Some(parent)
                || from.file_name() != Some(std::ffi::OsStr::new("Pending.lnk"))
                || !source_parent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(".appwrap-shortcut-"))))
    {
        return Err(Error::Validation(
            "shortcut publish must remain inside its verified folder".into(),
        ));
    }
    let held_parent = crate::retained_directory::HeldLocation::open_for_publish(parent, true)?;
    let held_source =
        crate::retained_directory::HeldLocation::open_for_publish(source_parent, true)?;
    let (held, actual, _) = locked_shortcut(from, true)?;
    if &actual != expected || shortcut_metadata(to)?.is_some() {
        return Err(Error::Validation(
            "Shortcut source changed or destination is occupied; no link was overwritten".into(),
        ));
    }
    let mut record = RenameBuffer {
        flags: 0,
        root: std::ptr::null_mut(),
        length: 0,
        name: [0; 1024],
    };
    for (i, unit) in to.as_os_str().encode_wide().enumerate() {
        if i + 1 >= record.name.len() {
            return Err(Error::Validation(
                "shortcut destination exceeds supported path length".into(),
            ));
        }
        record.name[i] = unit;
        record.length += 2;
    }
    held_parent.recheck()?;
    held_source.recheck()?;
    // No replace flag. Rename the already-held source object, never reopen a
    // path for deletion. Held ancestors deny replacement through this call.
    if unsafe {
        SetFileInformationByHandle(
            held.as_raw_handle(),
            FileRenameInfo,
            std::ptr::from_ref(&record).cast(),
            (offset_of!(RenameBuffer, name) + record.length as usize + 2)
                .max(size_of::<FILE_RENAME_INFO>()) as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error()).context(to);
    }
    drop(held);
    held_parent.recheck()?;
    held_source.recheck()?;
    let (_, moved, _) = locked_shortcut(to, false)?;
    if &moved != expected {
        return Err(Error::Integrity("Renamed shortcut identity changed".into()));
    }
    Ok(())
}
pub(crate) fn require_shortcut_absent(
    shortcut: &ShortcutDefinition,
    scope: InstallScope,
) -> Result<()> {
    let path = shortcut_path(shortcut, scope)?;
    if shortcut_metadata(&path)?.is_some() {
        return Err(Error::Validation(
            "The new shortcut name is occupied; it was not changed".into(),
        ));
    }
    Ok(())
}

fn guarded_pending_command(
    root: &Path,
    shortcut: &ShortcutDefinition,
    version: &Version,
    pending: &Path,
) -> Result<ShortcutIdentity> {
    plan_owned_shortcut_at(root, shortcut, version, pending.to_path_buf())?
        .map(|owned| owned.identity)
        .ok_or_else(|| {
            Error::Validation(
                "Pending shortcut does not match the full signed command; it was preserved".into(),
            )
        })
}

pub(crate) fn verify_guarded_shortcut_command(
    root: &Path,
    shortcut: &ShortcutDefinition,
    version: &Version,
    path: &Path,
    identity: Option<&ShortcutIdentity>,
) -> Result<bool> {
    if !guarded_shortcut_creation_complete(path, identity)? {
        return Ok(false);
    }
    let actual = guarded_pending_command(root, shortcut, version, path)?;
    if identity != Some(&actual) {
        return Err(Error::Integrity(
            "Guarded shortcut identity changed during signed command proof".into(),
        ));
    }
    Ok(true)
}

pub(crate) fn guarded_shortcut_creation_complete(
    path: &Path,
    identity: Option<&ShortcutIdentity>,
) -> Result<bool> {
    if shortcut_metadata(path)?.is_none() {
        return Ok(false);
    }
    let Some(expected) = identity else {
        return Err(Error::Validation(
            "The guarded shortcut destination is occupied; it was preserved".into(),
        ));
    };
    let (_, actual, _) = locked_shortcut(path, false)?;
    if &actual != expected {
        return Err(Error::Validation(
            "The guarded shortcut destination changed; it was preserved".into(),
        ));
    }
    Ok(true)
}

pub(crate) fn restore_guarded_shortcut_create(
    path: &Path,
    identity: Option<&ShortcutIdentity>,
) -> Result<()> {
    // No recorded created identity means publication was never authorized.
    let Some(identity) = identity else {
        return Ok(());
    };
    if shortcut_metadata(path)?.is_none() {
        return Ok(());
    }
    remove_verified_shortcut(path, identity)
}

pub(crate) fn shortcut_path(shortcut: &ShortcutDefinition, scope: InstallScope) -> Result<PathBuf> {
    if !valid_shortcut_name(&shortcut.name) {
        return Err(Error::Validation("invalid Windows shortcut name".into()));
    }
    let directory = match shortcut.location {
        ShortcutLocation::Desktop => desktop_directory(scope)?,
        ShortcutLocation::StartMenu => start_menu_directory(scope)?,
        ShortcutLocation::Startup => startup_directory(scope)?,
    };
    let path = shortcut_local_path(&directory)?.join(format!("{}.lnk", shortcut.name));
    shortcut_metadata(&path)?;
    Ok(path)
}

fn valid_shortcut_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|ch| ch.is_control() || r#"\/:*?"<>|"#.contains(ch))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn shortcut_local_path(path: &Path) -> Result<PathBuf> {
    let mut parts = path.components();
    let drive = match parts.next() {
        Some(Component::Prefix(prefix)) => prefix.kind(),
        _ => {
            return Err(Error::Validation(
                "shortcut path must use a local drive".into(),
            ))
        }
    };
    if !matches!(parts.next(), Some(Component::RootDir))
        || !parts.all(|part| matches!(part, Component::Normal(name) if name.to_str().is_some_and(|name| !name.ends_with([' ', '.']) && !name.contains(':'))))
    {
        return Err(Error::Validation("invalid local shortcut path".into()));
    }
    match drive {
        Prefix::Disk(_) => Ok(path.into()),
        // A valid verbatim drive path is the output of canonicalize on
        // Windows. WScript rejects its prefix even for a normal local file.
        Prefix::VerbatimDisk(_) => path
            .to_str()
            .and_then(|path| path.strip_prefix("\\\\?\\"))
            .map(PathBuf::from)
            .ok_or_else(|| Error::Validation("invalid verbatim shortcut path".into())),
        _ => Err(Error::Validation(
            "shortcut path must use a local drive".into(),
        )),
    }
}

fn shortcut_metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let parents: Vec<_> = path.ancestors().skip(1).collect();
    for parent in parents.iter().rev().filter(|parent| parent.has_root()) {
        match fs::symlink_metadata(parent) {
            Ok(meta)
                if meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context(*parent),
            Ok(_) => {
                return Err(Error::Validation(
                    "shortcut folder is linked or is not a directory".into(),
                ))
            }
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta)
            if meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 =>
        {
            Ok(Some(meta))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context(path),
        Ok(_) => Err(Error::Validation(
            "shortcut is linked or is not a regular file".into(),
        )),
    }
}

pub fn remove_shortcut(path: &Path) -> Result<()> {
    if path.exists() {
        fs::remove_file(path).context(path)?;
    }
    Ok(())
}

pub(crate) fn desktop_directory(scope: InstallScope) -> Result<PathBuf> {
    match scope {
        InstallScope::PerUser => std::env::var_os("USERPROFILE")
            .map(|home| PathBuf::from(home).join("Desktop"))
            .ok_or_else(|| Error::message("Desktop folder is unavailable")),
        InstallScope::PerMachine => std::env::var_os("PUBLIC")
            .map(|public| PathBuf::from(public).join("Desktop"))
            .ok_or_else(|| Error::message("Public Desktop is unavailable")),
    }
}

pub(crate) fn start_menu_directory(scope: InstallScope) -> Result<PathBuf> {
    let base = match scope {
        InstallScope::PerUser => std::env::var_os("APPDATA"),
        InstallScope::PerMachine => std::env::var_os("ProgramData"),
    }
    .ok_or_else(|| Error::message("Start Menu folder is unavailable"))?;
    Ok(PathBuf::from(base).join("Microsoft\\Windows\\Start Menu\\Programs"))
}

pub(crate) fn startup_directory(scope: InstallScope) -> Result<PathBuf> {
    match scope {
        InstallScope::PerUser => std::env::var_os("APPDATA")
            .map(|data| {
                PathBuf::from(data).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup")
            })
            .ok_or_else(|| Error::message("Startup folder is unavailable")),
        InstallScope::PerMachine => std::env::var_os("ProgramData")
            .map(|data| {
                PathBuf::from(data).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup")
            })
            .ok_or_else(|| Error::message("Common Startup folder is unavailable")),
    }
}

pub fn apply_service(
    root: &Path,
    service: &ServiceDefinition,
    version: &Version,
    arch: Architecture,
) -> Result<()> {
    let executable = resolve_target(root, &service.executable, version, arch)?;
    let binary = if service.arguments.is_empty() {
        format!("\"{}\"", executable.display())
    } else {
        format!(
            "\"{}\" {}",
            executable.display(),
            join_windows_arguments(&service.arguments)
        )
    };
    let start = match service.start_type {
        ServiceStartType::Automatic => "auto",
        ServiceStartType::Manual => "demand",
        ServiceStartType::Disabled => "disabled",
        ServiceStartType::Boot => "system",
        ServiceStartType::System => "system",
    };
    let result = run_process(
        system_exe("sc.exe"),
        &[
            "create".into(),
            service.name.clone(),
            format!("binPath= {binary}"),
            format!("start= {start}"),
            format!("DisplayName= {}", service.display_name),
        ],
        Path::new("."),
        Duration::from_secs(30),
    )?;
    if !result.status.success() && !result.stderr.contains("1073") {
        return Err(Error::message(result.stderr.trim()));
    }
    if service.start_type == ServiceStartType::Automatic {
        run_process(
            system_exe("sc.exe"),
            &["start".into(), service.name.clone()],
            Path::new("."),
            Duration::from_secs(30),
        )?;
    }
    Ok(())
}

pub fn service_exists(service: &ServiceDefinition) -> bool {
    run_process(
        system_exe("sc.exe"),
        &["query".into(), service.name.clone()],
        Path::new("."),
        Duration::from_secs(15),
    )
    .map(|result| result.status.success())
    .unwrap_or(false)
}

pub fn remove_service(service: &ServiceDefinition) -> Result<()> {
    let _ = run_process(
        system_exe("sc.exe"),
        &["stop".into(), service.name.clone()],
        Path::new("."),
        Duration::from_secs(30),
    );
    let result = run_process(
        system_exe("sc.exe"),
        &["delete".into(), service.name.clone()],
        Path::new("."),
        Duration::from_secs(30),
    )?;
    if !result.status.success() && !result.stderr.contains("1072") {
        return Err(Error::message(result.stderr.trim()));
    }
    Ok(())
}

pub fn apply_firewall(
    root: &Path,
    rule: &FirewallRule,
    version: &Version,
    arch: Architecture,
) -> Result<()> {
    let program = resolve_target(root, &rule.program, version, arch)?;
    let action = match rule.action {
        FirewallAction::Allow => "allow",
        FirewallAction::Block => "block",
    };
    let direction = match rule.direction {
        FirewallDirection::Inbound => "in",
        FirewallDirection::Outbound => "out",
    };
    let protocol = match rule.protocol {
        FirewallProtocol::Tcp => "TCP",
        FirewallProtocol::Udp => "UDP",
        FirewallProtocol::Any => "any",
    };
    let mut args = vec![
        "advfirewall".into(),
        "firewall".into(),
        "add".into(),
        "rule".into(),
        format!("name={}", rule.name),
        format!("dir={direction}"),
        format!("action={action}"),
        format!("protocol={protocol}"),
        format!("program={}", program.display()),
        "enable=yes".into(),
    ];
    if !rule.local_ports.is_empty() {
        args.push(format!("localport={}", rule.local_ports.join(",")));
    }
    if !rule.remote_addresses.is_empty() {
        args.push(format!("remoteip={}", rule.remote_addresses.join(",")));
    }
    let result = run_process(
        system_exe("netsh.exe"),
        &args,
        Path::new("."),
        Duration::from_secs(30),
    )?;
    if !result.status.success() {
        return Err(Error::message(result.stderr.trim()));
    }
    Ok(())
}

pub fn firewall_rule_exists(rule: &FirewallRule) -> bool {
    run_process(
        system_exe("netsh.exe"),
        &[
            "advfirewall".into(),
            "firewall".into(),
            "show".into(),
            "rule".into(),
            format!("name={}", rule.name),
        ],
        Path::new("."),
        Duration::from_secs(15),
    )
    .map(|result| result.status.success() && !result.stdout.contains("No rules match"))
    .unwrap_or(false)
}

pub fn remove_firewall(rule: &FirewallRule) -> Result<()> {
    let result = run_process(
        system_exe("netsh.exe"),
        &[
            "advfirewall".into(),
            "firewall".into(),
            "delete".into(),
            "rule".into(),
            format!("name={}", rule.name),
        ],
        Path::new("."),
        Duration::from_secs(30),
    )?;
    if !result.status.success() {
        return Err(Error::message(format!(
            "firewall rule removal failed ({}): {}",
            result.status,
            result.stderr.trim()
        )));
    }
    Ok(())
}

pub fn register_arp(receipt: &appwrap_core::journal::InstallReceipt) -> Result<()> {
    let scope = if receipt.scope == "per-machine" {
        RegistryHive::Hklm
    } else {
        RegistryHive::Hkcu
    };
    let base = if scope == RegistryHive::Hklm {
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"
    } else {
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"
    };
    let path = format!("{base}\\{}", receipt.arp_key_name());
    write_registry(
        scope,
        &path,
        "DisplayName",
        &RegistryValue::String(receipt.name.clone()),
    )?;
    write_registry(
        scope,
        &path,
        "DisplayVersion",
        &RegistryValue::String(receipt.version.to_string()),
    )?;
    write_registry(
        scope,
        &path,
        "Publisher",
        &RegistryValue::String(receipt.publisher.clone()),
    )?;
    write_registry(
        scope,
        &path,
        "InstallLocation",
        &RegistryValue::String(receipt.install_root.to_string_lossy().into_owned()),
    )?;
    // Keep the existing per-user command. The CLI defaults to user, so
    // a machine entry must name its scope explicitly to avoid removing a
    // current-user installation of the same app.
    let scope_flag = if scope == RegistryHive::Hklm {
        " --scope machine"
    } else {
        ""
    };
    let command = RegistryValue::String(format!(
        "\"{}\" --cli uninstall --app-id {}{scope_flag} --silent",
        receipt.uninstaller.display(),
        receipt.app_id
    ));
    write_registry(scope, &path, "UninstallString", &command)?;
    write_registry(scope, &path, "QuietUninstallString", &command)?;
    write_registry(
        scope,
        &path,
        "EstimatedSize",
        &RegistryValue::DWord((receipt.estimated_size / 1024).min(u32::MAX as u64) as u32),
    )?;
    write_registry(scope, &path, "NoModify", &RegistryValue::DWord(1))?;
    write_registry(scope, &path, "NoRepair", &RegistryValue::DWord(1))?;
    Ok(())
}

/// Before modifying a namespaced registration, require the registered
/// identity to agree with the installed receipt. This check never repairs
/// or replaces a missing or different Windows entry.
pub(crate) fn verify_namespaced_arp(receipt: &appwrap_core::journal::InstallReceipt) -> Result<()> {
    if !receipt.namespaced_arp {
        return Ok(());
    }
    verify_owned_user_arp(receipt)
}

/// Ordinary progress-only upgrade requires the full registered identity even
/// for historical, non-namespaced AppWrap installations.
pub(crate) fn verify_owned_user_arp(receipt: &appwrap_core::journal::InstallReceipt) -> Result<()> {
    let mismatch = || {
        Error::Validation(
        "The AppWrap Windows entry does not match this installation. No installation changes were made.".into()
    )
    };
    if receipt.scope != "per-user" {
        return Err(mismatch());
    }
    let path = format!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}",
        receipt.arp_key_name()
    );
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(&path, KEY_READ | KEY_WOW64_64KEY)
        .map_err(|_| mismatch())?;
    let command = format!(
        r#""{}" --cli uninstall --app-id {} --silent"#,
        receipt.uninstaller.display(),
        receipt.app_id
    );
    for (field, expected) in [
        ("DisplayName", receipt.name.clone()),
        ("DisplayVersion", receipt.version.to_string()),
        ("Publisher", receipt.publisher.clone()),
        (
            "InstallLocation",
            receipt.install_root.to_string_lossy().into_owned(),
        ),
        ("UninstallString", command.clone()),
        ("QuietUninstallString", command),
    ] {
        let stored: String = key.get_value(field).map_err(|_| mismatch())?;
        if stored != expected {
            return Err(mismatch());
        }
    }
    Ok(())
}

pub fn remove_arp(app_id: &str, scope: InstallScope) -> Result<()> {
    let hive = if scope == InstallScope::PerMachine {
        RegistryHive::Hklm
    } else {
        RegistryHive::Hkcu
    };
    let base = if scope == InstallScope::PerMachine {
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"
    } else {
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"
    };
    let root = if scope == InstallScope::PerMachine {
        RegKey::predef(HKEY_LOCAL_MACHINE)
    } else {
        RegKey::predef(HKEY_CURRENT_USER)
    };
    root.delete_subkey(format!("{base}\\{app_id}"))
        .map_err(registry_error)?;
    let _ = hive;
    Ok(())
}

/// Check the entire per-user entry, not just an optional registry value.
pub(crate) fn user_arp_absent(app_id: &str) -> Result<bool> {
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{app_id}");
    match root.open_subkey(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(registry_error(error)),
    }
}

/// Publish a completely formed per-user entry, or leave the previous key alone.
pub(crate) fn create_retained_arp(receipt: &appwrap_core::journal::InstallReceipt) -> Result<()> {
    finish_retained_arp(receipt, None, false)
}

pub(crate) fn finish_retained_arp(
    receipt: &appwrap_core::journal::InstallReceipt,
    operation: Option<&str>,
    allow_existing: bool,
) -> Result<()> {
    use winreg::enums::REG_CREATED_NEW_KEY;
    use winreg::transaction::Transaction;
    use winreg::types::ToRegValue;

    let transaction = Transaction::new().map_err(registry_error)?;
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let parent = root
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | KEY_WRITE,
        )
        .map_err(registry_error)?;
    {
        let (key, disposition) = parent
            .create_subkey_transacted(receipt.arp_key_name(), &transaction)
            .map_err(registry_error)?;
        let command = format!(
            r#""{}" --cli uninstall --app-id {} --silent"#,
            receipt.uninstaller.display(),
            receipt.app_id
        );
        let mut expected = [
            ("DisplayName", receipt.name.to_reg_value()),
            ("DisplayVersion", receipt.version.to_string().to_reg_value()),
            ("Publisher", receipt.publisher.to_reg_value()),
            (
                "InstallLocation",
                receipt
                    .install_root
                    .to_string_lossy()
                    .into_owned()
                    .to_reg_value(),
            ),
            ("UninstallString", command.to_reg_value()),
            ("QuietUninstallString", command.to_reg_value()),
            (
                "EstimatedSize",
                ((receipt.estimated_size / 1024).min(u32::MAX as u64) as u32).to_reg_value(),
            ),
            ("NoModify", 1u32.to_reg_value()),
            ("NoRepair", 1u32.to_reg_value()),
        ]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
        if let Some(operation) = operation {
            expected.insert(
                "AppWrapRetainedOperation",
                operation.to_string().to_reg_value(),
            );
        }
        if disposition == REG_CREATED_NEW_KEY {
            for (name, value) in expected {
                key.set_raw_value(name, &value).map_err(registry_error)?;
            }
        } else {
            // A resumed commit may recognize only its own complete raw state.
            // Never repair, replace, or delete a key with unexpected values.
            if !allow_existing
                || operation.is_none()
                || key.enum_keys().next().is_some()
                || key.enum_values().take(expected.len() + 1).count() != expected.len()
            {
                return Err(Error::Validation(
                    "A Windows entry already exists. It was not changed.".into(),
                ));
            }
            for (name, value) in expected {
                if key.get_raw_value(name).map_err(registry_error)? != value {
                    return Err(Error::Validation("The existing Windows entry does not match this reinstall. It was not changed.".into()));
                }
            }
        }
    }
    transaction.commit().map_err(registry_error)
}

pub fn launch_application(
    root: &Path,
    executable: &str,
    arguments: &[String],
    version: &Version,
    arch: Architecture,
) -> Result<()> {
    let executable = resolve_target(root, executable, version, arch)?;
    let mut command = Command::new(&executable);
    command
        .args(arguments)
        .current_dir(executable.parent().unwrap_or(root))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().map_err(|source| Error::Io {
        path: executable,
        source,
    })?;
    Ok(())
}

/// Opens a URL in the user's default browser. The URL must already have been
/// validated (http(s), no embedded credentials); rundll32 is launched from the
/// system directory with an argument vector and never through a shell.
pub fn open_url(url: &str) -> Result<()> {
    let rundll32 = system_exe("rundll32.exe");
    let status = Command::new(&rundll32)
        .args(["url.dll,FileProtocolHandler", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|source| Error::Io {
            path: rundll32,
            source,
        })?;
    if !status.success() {
        return Err(Error::message("Windows could not open the URL"));
    }
    Ok(())
}

/// Opens a folder in Explorer. The path must already have been validated
/// (no control characters, an existing directory, no tokens left unresolved).
pub fn open_folder(path: &Path) -> Result<()> {
    if !path.is_dir() {
        return Err(Error::Validation(format!(
            "finish folder does not exist or is not a directory: {}",
            path.display()
        )));
    }
    let explorer = system_exe("explorer.exe");
    let status = Command::new(&explorer)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|source| Error::Io {
            path: explorer,
            source,
        })?;
    // Explorer returns 1 in some configurations even on success.
    if status.code().is_none() {
        return Err(Error::message("Windows could not open the folder"));
    }
    Ok(())
}

/// Lowercase, backslash-normalized form of a Windows path used for
/// exact image-path comparison. Also unwraps the `\\?\` prefix that
/// canonicalized paths carry so they still match what the Win32 API
/// reports for a running process.
pub fn normalize_image_path(path: &Path) -> String {
    let mut text = path
        .as_os_str()
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    if let Some(stripped) = text.strip_prefix("\\\\?\\unc\\") {
        text = format!("\\\\{stripped}");
    } else if let Some(stripped) = text.strip_prefix("\\\\?\\") {
        text = stripped.to_string();
    }
    while text.ends_with('\\') {
        text.pop();
    }
    text
}

/// Image paths (via `QueryFullProcessImageNameW`) for every process whose
/// executable file name equals `file_name` (case-insensitive), paired with
/// their process ids. Processes that cannot be queried (access denied,
/// already exited) are skipped rather than guessed at.
fn find_processes_with_image(file_name: &str) -> Vec<(u32, PathBuf)> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() {
        return Vec::new();
    }
    let invalid = snapshot as isize == -1;
    if invalid {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(snapshot) };
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
    while ok != 0 {
        let name_end = entry
            .szExeFile
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let image_name = String::from_utf16_lossy(&entry.szExeFile[..name_end]);
        if image_name.eq_ignore_ascii_case(file_name) {
            if let Some(image_path) = process_image_path(entry.th32ProcessID) {
                matches.push((entry.th32ProcessID, image_path));
            }
        }
        ok = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    unsafe { windows_sys::Win32::Foundation::CloseHandle(snapshot) };
    matches
}

fn process_image_path(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buffer = vec![0u16; 32768];
    let mut size = buffer.len() as u32;
    // WIN32_PATH_FORMAT (0) returns a Win32-style path, matching what
    // normalize_image_path compares against.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return None;
    }
    buffer.truncate(size as usize);
    Some(PathBuf::from(String::from_utf16_lossy(&buffer)))
}

struct CloseContext {
    pids: std::collections::HashSet<u32>,
    closed: u32,
}

unsafe extern "system" fn request_close_callback(
    hwnd: windows_sys::Win32::Foundation::HWND,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::BOOL {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, GA_ROOT,
        GW_OWNER, WM_CLOSE,
    };
    let context = &mut *(lparam as *mut CloseContext);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if !context.pids.contains(&pid) {
        return 1;
    }
    // Only the outermost, unowned window of the process gets WM_CLOSE.
    let root = GetAncestor(hwnd, GA_ROOT);
    if !root.is_null() && root != hwnd {
        return 1;
    }
    let owner = GetWindow(hwnd, GW_OWNER);
    if !owner.is_null() {
        return 1;
    }
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    PostMessageW(hwnd, WM_CLOSE, 0, 0);
    context.closed = context.closed.saturating_add(1);
    1
}

/// Ask every window owned by one of `pids` to close cleanly via WM_CLOSE.
/// Returns how many top-level windows were asked. Never terminates a
/// process: a program that will not close is left alone.
fn request_graceful_close(pids: &[u32]) -> u32 {
    use windows_sys::Win32::Foundation::LPARAM;
    use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;
    let mut context = CloseContext {
        pids: pids.iter().copied().collect(),
        closed: 0,
    };
    unsafe {
        EnumWindows(
            Some(request_close_callback),
            &mut context as *mut CloseContext as LPARAM,
        );
    }
    context.closed
}

/// Ask the installed copy(ies) of `executable` (resolved under
/// `install_root`) to close cleanly, and wait for them to exit.
///
/// Only processes whose image path matches the installed file exactly
/// (case-insensitive, `\\?\`-unwrapped) are considered — a portable copy
/// or a same-named process elsewhere on disk is never signalled. If any
/// instance cannot close, an error is returned and nothing has been
/// changed on disk, so the caller can stop before touching the install.
pub fn stop_application_processes(executable: &str, install_root: &Path) -> Result<()> {
    let target = install_root.join(Path::new(executable));
    let file_name = Path::new(executable)
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| Error::Validation("invalid executable name".into()))?
        .to_string();
    let normalized_target = normalize_image_path(&target);

    let matching = |normalized: &str| -> Vec<u32> {
        find_processes_with_image(&file_name)
            .into_iter()
            .filter(|(_, image)| normalize_image_path(image) == normalized)
            .map(|(pid, _)| pid)
            .collect()
    };

    let pids = matching(&normalized_target);
    if pids.is_empty() {
        return Ok(());
    }
    let asked = request_graceful_close(&pids);
    // A process with no closable window ignores WM_CLOSE; give it a
    // short grace period, and give windowed apps time to prompt/save.
    let budget = if asked > 0 {
        Duration::from_secs(10)
    } else {
        Duration::from_secs(2)
    };
    let deadline = Instant::now() + budget;
    loop {
        let remaining = matching(&normalized_target);
        if remaining.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::message(format!(
                "{} is still running ({} process{}; {}). Close it and run the installer again — nothing has been changed.",
                target.display(),
                remaining.len(),
                if remaining.len() == 1 { "" } else { "es" },
                remaining
                    .iter()
                    .map(|pid| format!("pid {pid}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// An exact-image, current-user/session process retained by handle. Keeping
/// handles open prevents a process ID from being recycled while WM_CLOSE is
/// being posted. No command-line snapshots, force termination or arbitrary
/// process relaunch are used for progress-only upgrades.
struct UpgradeProcess {
    pid: u32,
    handle: windows_sys::Win32::Foundation::HANDLE,
}
impl Drop for UpgradeProcess {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

fn upgrade_process_identity(
    process: windows_sys::Win32::Foundation::HANDLE,
) -> Result<(Vec<u64>, u32)> {
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenSessionId, TokenUser, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    let mut raw = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) } == 0 {
        return Err(Error::message(
            "Could not verify the running application's user",
        ));
    }
    let token = UpgradeProcess {
        pid: 0,
        handle: raw,
    };
    let mut needed = 0u32;
    unsafe {
        GetTokenInformation(
            token.handle,
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 || needed > 65536 {
        return Err(Error::message(
            "Could not size the running application's user SID",
        ));
    }
    let mut user = vec![0u64; (needed as usize).div_ceil(8)];
    if unsafe {
        GetTokenInformation(
            token.handle,
            TokenUser,
            user.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(Error::message(
            "Could not read the running application's user SID",
        ));
    }
    let mut session = 0u32;
    if unsafe {
        GetTokenInformation(
            token.handle,
            TokenSessionId,
            (&mut session as *mut u32).cast(),
            4,
            &mut needed,
        )
    } == 0
    {
        return Err(Error::message(
            "Could not verify the running application's Windows session",
        ));
    }
    Ok((user, session))
}

fn same_upgrade_user(process: windows_sys::Win32::Foundation::HANDLE) -> Result<bool> {
    use windows_sys::Win32::Security::{EqualSid, TOKEN_USER};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let (current, current_session) = upgrade_process_identity(unsafe { GetCurrentProcess() })?;
    let (candidate, session) = upgrade_process_identity(process)?;
    let current_user = unsafe { &*current.as_ptr().cast::<TOKEN_USER>() };
    let candidate_user = unsafe { &*candidate.as_ptr().cast::<TOKEN_USER>() };
    Ok(current_session == session
        && unsafe { EqualSid(current_user.User.Sid, candidate_user.User.Sid) } != 0)
}

fn scan_upgrade_processes(target: &Path) -> Result<Vec<UpgradeProcess>> {
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let name = target
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| Error::message("Invalid update entry point"))?;
    let expected = normalize_image_path(target);
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(Error::message(
            "Could not inspect running applications before updating",
        ));
    }
    let snapshot = UpgradeProcess {
        pid: 0,
        handle: raw,
    };
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snapshot.handle, &mut entry) };
    let mut result = Vec::new();
    if ok == 0 {
        return Err(Error::message("Could not read the process inventory"));
    }
    while ok != 0 {
        let n = entry
            .szExeFile
            .iter()
            .position(|&u| u == 0)
            .unwrap_or(entry.szExeFile.len());
        if String::from_utf16_lossy(&entry.szExeFile[..n]).eq_ignore_ascii_case(name) {
            let raw = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
                    0,
                    entry.th32ProcessID,
                )
            };
            if raw.is_null() {
                if unsafe { GetLastError() } != ERROR_INVALID_PARAMETER {
                    return Err(Error::message(
                        "A same-named process could not be inspected. Close it before updating.",
                    ));
                }
            } else {
                let process = UpgradeProcess {
                    pid: entry.th32ProcessID,
                    handle: raw,
                };
                // Windows can retain a terminated process object and list it in
                // snapshots while another owner still holds its process handle.
                // Only nonsignaled handles can represent a running app.
                match unsafe { WaitForSingleObject(process.handle, 0) } {
                    WAIT_OBJECT_0 => {
                        ok = unsafe { Process32NextW(snapshot.handle, &mut entry) };
                        continue;
                    }
                    WAIT_TIMEOUT => {}
                    _ => {
                        return Err(Error::message(
                            "Could not confirm whether a same-named process is running",
                        ))
                    }
                }
                let mut buffer = vec![0u16; 32768];
                let mut size = buffer.len() as u32;
                if unsafe {
                    QueryFullProcessImageNameW(process.handle, 0, buffer.as_mut_ptr(), &mut size)
                } == 0
                {
                    return Err(Error::message("A same-named process image could not be verified. Close it before updating."));
                }
                buffer.truncate(size as usize);
                let observed = PathBuf::from(String::from_utf16_lossy(&buffer));
                if normalize_image_path(&observed) == expected {
                    if fs::canonicalize(&observed).context(&observed)?
                        != fs::canonicalize(target).context(target)?
                    {
                        return Err(Error::message("The running application path has ambiguous case or identity. Close it before updating."));
                    }
                    if !same_upgrade_user(process.handle)? {
                        return Err(Error::message("The installed application is running under another Windows user or session. Close it before updating."));
                    }
                    match unsafe { WaitForSingleObject(process.handle, 0) } {
                        WAIT_OBJECT_0 => {}
                        WAIT_TIMEOUT => result.push(process),
                        _ => {
                            return Err(Error::message(
                                "Could not confirm whether the application is running",
                            ))
                        }
                    }
                }
            }
        }
        ok = unsafe { Process32NextW(snapshot.handle, &mut entry) };
    }
    if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
        return Err(Error::message(
            "The process inventory could not be completed",
        ));
    }
    Ok(result)
}

/// The signed opt-in is a narrow window-class contract, not a request to
/// broadcast WM_CLOSE to hidden helper windows. Enumerate first and require
/// precisely one matching unowned top-level window for each live held process.
fn matches_upgrade_close_window(
    hwnd: windows_sys::Win32::Foundation::HWND,
    pid: u32,
    class: &[u16],
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetClassNameW, GetWindow, GetWindowThreadProcessId, IsWindow, GA_ROOT,
        GW_OWNER,
    };
    let mut observed = 0u32;
    let mut name = [0u16; 256];
    unsafe {
        if IsWindow(hwnd) == 0
            || GetWindowThreadProcessId(hwnd, &mut observed) == 0
            || observed != pid
            || GetAncestor(hwnd, GA_ROOT) != hwnd
            || !GetWindow(hwnd, GW_OWNER).is_null()
        {
            return false;
        }
        let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
        len > 0 && &name[..len as usize] == class
    }
}

struct UpgradeWindowCandidates {
    pids: std::collections::HashSet<u32>,
    class: Vec<u16>,
    found: Vec<(u32, windows_sys::Win32::Foundation::HWND)>,
}

unsafe extern "system" fn collect_upgrade_close_window(
    hwnd: windows_sys::Win32::Foundation::HWND,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::BOOL {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let context = &mut *(lparam as *mut UpgradeWindowCandidates);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if context.pids.contains(&pid) && matches_upgrade_close_window(hwnd, pid, &context.class) {
        context.found.push((pid, hwnd));
    }
    1
}

fn collect_upgrade_close_windows(pids: &[u32], class: &str) -> Result<UpgradeWindowCandidates> {
    use windows_sys::Win32::Foundation::LPARAM;
    use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;
    let mut context = UpgradeWindowCandidates {
        pids: pids.iter().copied().collect(),
        class: class.encode_utf16().collect(),
        found: Vec::new(),
    };
    if unsafe {
        EnumWindows(
            Some(collect_upgrade_close_window),
            &mut context as *mut _ as LPARAM,
        )
    } == 0
    {
        return Err(Error::message(
            "Could not inspect the application's declared main window. Close it before updating.",
        ));
    }
    Ok(context)
}

fn all_upgrade_roots_hidden(states: impl IntoIterator<Item = bool>) -> Result<bool> {
    let mut states = states.into_iter();
    let Some(first) = states.next() else {
        return Ok(false);
    };
    if states.any(|hidden| hidden != first) {
        return Err(Error::message("The application has both visible and hidden main windows. Close it before updating. No installation files were changed."));
    }
    Ok(first)
}

#[test]
fn upgrade_hidden_roots_require_uniform_observed_visibility() {
    assert!(!all_upgrade_roots_hidden([]).unwrap());
    assert!(!all_upgrade_roots_hidden([false, false]).unwrap());
    assert!(all_upgrade_roots_hidden([true, true]).unwrap());
    assert!(all_upgrade_roots_hidden([false, true]).is_err());
    assert!(all_upgrade_roots_hidden([true, false]).is_err());
}

fn request_declared_upgrade_close(
    processes: &[UpgradeProcess],
    class: &str,
    track_visibility: bool,
) -> Result<UpgradeAppState> {
    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, PostMessageW, WM_CLOSE};
    let pids = processes
        .iter()
        .map(|process| process.pid)
        .collect::<Vec<_>>();
    let candidates = collect_upgrade_close_windows(&pids, class)?;
    let mut selected = Vec::new();
    for process in processes {
        match unsafe { WaitForSingleObject(process.handle, 0) } {
            WAIT_OBJECT_0 => continue,
            WAIT_TIMEOUT => {}
            _ => return Err(Error::message(
                "Could not confirm application identity before closing. Close it before updating.",
            )),
        }
        let mut matching = candidates
            .found
            .iter()
            .filter(|(pid, _)| *pid == process.pid);
        let (_, hwnd) = matching.next().ok_or_else(|| Error::message("The application's declared main window could not be found. Save and close it before updating. No installation files were changed."))?;
        if matching.next().is_some() {
            return Err(Error::message("The application's declared main window is ambiguous. Save and close it before updating. No installation files were changed."));
        }
        selected.push((
            process,
            *hwnd,
            track_visibility && unsafe { IsWindowVisible(*hwnd) == 0 },
        ));
    }
    let hidden = if track_visibility {
        all_upgrade_roots_hidden(selected.iter().map(|(_, _, hidden)| *hidden))?
    } else {
        false
    };
    // Only after every still-live process has an unambiguous candidate, post
    // WM_CLOSE. Re-prove each root, class and held process directly at posting.
    let mut close_requested = false;
    for (process, hwnd, prior_hidden) in selected {
        match unsafe { WaitForSingleObject(process.handle, 0) } {
            WAIT_OBJECT_0 => continue,
            WAIT_TIMEOUT => {},
            _ => return Err(Error::message("Could not confirm application identity before closing. No installation files were changed.")),
        }
        if !matches_upgrade_close_window(hwnd, process.pid, &candidates.class)
            || (track_visibility && unsafe { (IsWindowVisible(hwnd) == 0) != prior_hidden })
            || unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } == 0
        {
            return Err(Error::message("Could not request graceful closure of the declared main window. Some windows may have closed; save and close the application before updating. No installation files were changed."));
        }
        close_requested = true;
    }
    // If the user closed every selected root before a message was posted,
    // do not reopen a naturally closed app. Legacy callers keep prior behavior.
    Ok(upgrade_close_state(
        track_visibility,
        close_requested,
        hidden,
    ))
}

fn upgrade_close_state(
    track_visibility: bool,
    close_requested: bool,
    hidden: bool,
) -> UpgradeAppState {
    if !track_visibility {
        UpgradeAppState::VisibleOrLegacy
    } else if !close_requested {
        UpgradeAppState::NotRunning
    } else if hidden {
        UpgradeAppState::Hidden
    } else {
        UpgradeAppState::VisibleOrLegacy
    }
}

#[test]
fn upgrade_close_state_does_not_reopen_naturally_exited_opt_in() {
    use UpgradeAppState::*;
    assert_eq!(upgrade_close_state(true, false, true), NotRunning);
    assert_eq!(upgrade_close_state(true, false, false), NotRunning);
    assert_eq!(upgrade_close_state(true, true, true), Hidden);
    assert_eq!(upgrade_close_state(true, true, false), VisibleOrLegacy);
    assert_eq!(upgrade_close_state(false, false, false), VisibleOrLegacy);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpgradeAppState {
    NotRunning,
    VisibleOrLegacy,
    Hidden,
}

/// Stop only the previously signed main entry point, exact image, current
/// user and session. Refuse on a nonresponsive app; never forcibly terminate.
pub(crate) fn stop_current_user_for_upgrade(
    target: &Path,
    declared_window_class: Option<&str>,
    track_visibility: bool,
) -> Result<UpgradeAppState> {
    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    if track_visibility && declared_window_class.is_none() {
        return Err(Error::message(
            "Hidden restart requires a declared main window. No installation files were changed.",
        ));
    }
    let processes = scan_upgrade_processes(target)?;
    if processes.is_empty() {
        return Ok(UpgradeAppState::NotRunning);
    }
    let pids = processes
        .iter()
        .map(|process| process.pid)
        .collect::<Vec<_>>();
    let restart_state = if let Some(class) = declared_window_class {
        request_declared_upgrade_close(&processes, class, track_visibility)?
    } else {
        request_graceful_close(&pids);
        UpgradeAppState::VisibleOrLegacy
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let mut all_exited = true;
        for process in &processes {
            match unsafe { WaitForSingleObject(process.handle, 0) } {
                WAIT_OBJECT_0 => {}
                WAIT_TIMEOUT => all_exited = false,
                _ => {
                    return Err(Error::message(
                        "Could not confirm application exit; close it before updating",
                    ))
                }
            }
        }
        if all_exited {
            if scan_upgrade_processes(target)?.is_empty() {
                return Ok(restart_state);
            }
            return Err(Error::message(
                "The application restarted before the update; close it and try again",
            ));
        }
        if Instant::now() >= deadline {
            return Err(Error::message("The application is still running. Some windows may have closed; save your work, close the remaining app windows and run Setup again. No installation files were changed."));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

pub(crate) fn upgrade_entry_is_running(target: &Path) -> Result<bool> {
    Ok(!scan_upgrade_processes(target)?.is_empty())
}

pub fn run_powershell(
    script: &Path,
    arguments: &[String],
    timeout: Duration,
) -> Result<ProcessResult> {
    let mut args = vec![
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-ExecutionPolicy".into(),
        "Bypass".into(),
        "-File".into(),
        script.to_string_lossy().into_owned(),
    ];
    args.extend(arguments.iter().cloned());
    run_process(
        system_exe("powershell.exe"),
        &args,
        script.parent().unwrap_or(Path::new(".")),
        timeout,
    )
}

pub fn run_powershell_text(
    script: &str,
    arguments: &[String],
    timeout: Duration,
) -> Result<ProcessResult> {
    let directory = std::env::temp_dir().join("AppWrap").join("scripts");
    fs::create_dir_all(&directory).context(&directory)?;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = directory.join(format!("appwrap-{}-{unique}.ps1", std::process::id()));
    let mut file = fs::File::create(&path).context(&path)?;
    file.write_all(script.as_bytes()).context(&path)?;
    // Windows PowerShell opens the script for reading without sharing
    // writes. Close our writer before starting the child.
    drop(file);
    let result = run_powershell(&path, arguments, timeout);
    let _ = fs::remove_file(&path);
    result
}

#[derive(Debug, Clone)]
pub struct ProcessResult {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

/// Maximum bytes of combined child output retained in memory. Output beyond
/// the cap is discarded rather than buffered without bound.
const MAX_CAPTURED_LOG_BYTES: usize = 1024 * 1024;
/// How long to wait for reader threads to drain after the child exits.
const READER_JOIN_GRACE: Duration = Duration::from_secs(2);

fn read_pipe_capped(
    pipe: impl std::io::Read + Send + 'static,
) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = [0u8; 8192];
        let mut pipe = pipe;
        loop {
            match std::io::Read::read(&mut pipe, &mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let remaining = MAX_CAPTURED_LOG_BYTES.saturating_sub(kept.len());
                    kept.extend_from_slice(&buffer[..count.min(remaining)]);
                }
                Err(_) => break,
            }
        }
        let _ = sender.send(kept);
    });
    receiver
}

/// Console-free constructor for background installer helpers. This does not
/// suppress genuine GUI applications or Windows elevation consent.
pub(crate) fn background_command(executable: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(executable);
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    command
}
pub fn run_process(
    executable: impl AsRef<OsStr>,
    arguments: &[String],
    working_dir: &Path,
    timeout: Duration,
) -> Result<ProcessResult> {
    let executable = executable.as_ref();
    let mut child = background_command(executable)
        .args(arguments)
        .current_dir(working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| Error::Io {
            path: PathBuf::from(executable),
            source,
        })?;
    let stdout = child.stdout.take().map(read_pipe_capped);
    let stderr = child.stderr.take().map(read_pipe_capped);
    let started = Instant::now();
    loop {
        match child.try_wait().context("wait for process")? {
            Some(status) => {
                let take = |receiver: Option<std::sync::mpsc::Receiver<Vec<u8>>>| {
                    receiver
                        .and_then(|receiver| receiver.recv_timeout(READER_JOIN_GRACE).ok())
                        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                        .unwrap_or_else(|| "[output unavailable: reader did not drain]".to_owned())
                };
                return Ok(ProcessResult {
                    status,
                    stdout: take(stdout),
                    stderr: take(stderr),
                });
            }
            None => {
                if started.elapsed() >= timeout {
                    kill_process_tree(&mut child);
                    let _ = child.wait();
                    return Err(Error::message(format!(
                        "Process timed out after {} seconds",
                        timeout.as_secs()
                    )));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Terminates the child and its descendants. `taskkill /T` walks the process
/// tree; `Child::kill` is the fallback when taskkill is unavailable.
fn kill_process_tree(child: &mut std::process::Child) {
    let pid = child.id();
    let taskkill = system_exe("taskkill.exe");
    let killed_tree = if taskkill.is_file() {
        Command::new(taskkill)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    } else {
        false
    };
    if !killed_tree {
        // `taskkill` can be absent, denied, or race with process exit. Always
        // terminate owned root process so timeout handling stays bounded.
        let _ = child.kill();
    }
}

/// Resolves a built-in Windows helper from the system directory instead of
/// relying on the caller's `PATH`. Falls back to the bare name only when no
/// `SystemRoot` is configured (non-Windows hosts and tests).
pub fn system_exe(name: &str) -> PathBuf {
    let system_root = match std::env::var_os("SystemRoot") {
        Some(root) => PathBuf::from(root),
        None => return PathBuf::from(name),
    };
    if name.eq_ignore_ascii_case("explorer.exe") {
        return system_root.join(name);
    }
    if name.eq_ignore_ascii_case("powershell.exe") {
        return system_root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join(name);
    }
    system_root.join("System32").join(name)
}

/// Expands the AppWrap target tokens (`{app}`, `{version}`, `{arch}`,
/// `{localappdata}`, `{programdata}`, `{programfiles}`) and confines the
/// result to the roots allowed for the tokens present in the original
/// string. Absolute paths, drive-relative paths, UNC paths, alternate data
/// streams, and `..` traversal are rejected unless they stay inside one of
/// the allowed roots.
pub fn resolve_target(
    root: &Path,
    target: &str,
    version: &Version,
    arch: Architecture,
) -> Result<PathBuf> {
    if target.trim().is_empty() {
        return Err(Error::Validation("target must not be empty".into()));
    }
    if target.contains(':') {
        return Err(Error::Validation(
            "target must not contain drive letters, URLs, or alternate data streams".into(),
        ));
    }
    if target.starts_with("\\") || target.starts_with("//") {
        return Err(Error::Validation("target must not be a UNC path".into()));
    }
    let expanded = appwrap_core::paths::expand_tokens(target, root, version, arch);
    let mut allowed: Vec<PathBuf> = Vec::new();
    allowed.push(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()));
    let canonicalize_root = |path: PathBuf| path.canonicalize().unwrap_or(path);
    if target.contains("{localappdata}") {
        if let Ok(path) = appwrap_core::paths::local_app_data() {
            allowed.push(canonicalize_root(path));
        }
    }
    if target.contains("{programdata}") {
        if let Ok(path) = appwrap_core::paths::program_data() {
            allowed.push(canonicalize_root(path));
        }
    }
    if target.contains("{programfiles}") {
        if let Ok(path) = appwrap_core::paths::program_files() {
            allowed.push(canonicalize_root(path));
        }
    }
    let path = PathBuf::from(&expanded);
    let candidate = if path.is_absolute() {
        path.canonicalize().context(path.as_path())?
    } else {
        let root = allowed[0].clone();
        let joined = root.join(&path);
        joined.canonicalize().context(joined.as_path())?
    };
    if !allowed.iter().any(|prefix| candidate.starts_with(prefix)) {
        return Err(Error::Validation(
            "target escapes the installation root".into(),
        ));
    }
    Ok(candidate)
}

pub fn quote_windows_arguments(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|argument| {
            if !argument.contains([' ', '\t', '"']) {
                return argument.clone();
            }
            let mut output = String::from("\"");
            let mut slashes = 0usize;
            for character in argument.chars() {
                match character {
                    '\\' => slashes += 1,
                    '"' => {
                        output.push_str(&"\\".repeat(slashes * 2 + 1));
                        output.push('"');
                        slashes = 0;
                    }
                    _ => {
                        output.push_str(&"\\".repeat(slashes));
                        slashes = 0;
                        output.push(character);
                    }
                }
            }
            output.push_str(&"\\".repeat(slashes * 2));
            output.push('"');
            output
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn join_windows_arguments(arguments: &[String]) -> String {
    quote_windows_arguments(arguments)
}

pub fn wide_null(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn backup_integration(path: &Path, values: &BTreeMap<String, String>) -> Result<()> {
    appwrap_core::journal::atomic_write_json(path, values)
}

pub fn restore_integration(_path: &Path) -> Result<()> {
    Err(Error::message(
        "Integration rollback requires the Windows installer transaction context",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_argument_quoting_round_trips_spaces_and_quotes() {
        assert_eq!(
            quote_windows_arguments(&["a b".into(), "c\"d".into()]),
            "\"a b\" \"c\\\"d\""
        );
    }

    #[test]
    fn normalize_image_path_trims_prefix_and_case() {
        assert_eq!(
            normalize_image_path(Path::new("\\\\?\\C:\\Apps\\Demo\\Demo.exe")),
            "c:\\apps\\demo\\demo.exe"
        );
        assert_eq!(
            normalize_image_path(Path::new("C:/Apps/Demo/Demo.exe/")),
            "c:\\apps\\demo\\demo.exe"
        );
        assert_eq!(
            normalize_image_path(Path::new("\\\\?\\UNC\\Server\\Share\\App\\App.exe")),
            "\\\\server\\share\\app\\app.exe"
        );
    }

    #[test]
    fn normalize_image_path_distinguishes_portable_copies() {
        // A portable copy beside another install must not normalize onto
        // the installed image path.
        assert_ne!(
            normalize_image_path(Path::new("D:\\portable\\Demo\\Demo.exe")),
            normalize_image_path(Path::new("C:\\Program Files\\Demo\\Demo.exe")),
        );
    }

    #[test]
    fn shortcut_names_are_single_ordinary_windows_leaves() {
        assert!(valid_shortcut_name("AppWrap"));
        assert!(valid_shortcut_name("Sean's App 2"));
        for name in [
            "",
            "Bad/Name",
            r"..\Outside",
            "A:B",
            "NUL.txt",
            "LPT¹",
            "Name.",
            "Name ",
        ] {
            assert!(!valid_shortcut_name(name), "{name}");
        }
    }

    #[test]
    fn shortcut_shell_paths_strip_only_a_safe_verbatim_local_drive() {
        let ordinary = Path::new(r"C:\Program Files\Example\Example.exe");
        assert_eq!(shortcut_local_path(ordinary).unwrap(), ordinary);
        assert_eq!(
            shortcut_local_path(Path::new(r"\\?\C:\Program Files\Example\Example.exe")).unwrap(),
            ordinary
        );
        for value in [
            r"C:Relative.exe",
            r"\\server\share\Example.exe",
            r"\\?\UNC\server\share\Example.exe",
            r"\\?\C:\Terminal dot.\Example.exe",
            r"C:\Folder\Example.exe:stream",
            r"C:\Folder\..\Example.exe",
        ] {
            assert!(shortcut_local_path(Path::new(value)).is_err(), "{value}");
        }
    }

    #[test]
    fn progress_upgrade_scan_verifies_own_image_and_excludes_other_locations() {
        // Read-only native proof on this test process. No installed app or
        // arbitrary process is stopped, signalled or relaunched by this check.
        let current = std::env::current_exe().unwrap();
        let matching = scan_upgrade_processes(&current).unwrap();
        assert!(matching.iter().any(|item| item.pid == std::process::id()));
        let alternate = std::env::temp_dir()
            .join("AppWrap-nonexistent-alternate-image")
            .join(current.file_name().unwrap());
        assert!(scan_upgrade_processes(&alternate).unwrap().is_empty());
    }

    #[test]
    fn progress_upgrade_scan_ignores_exited_process_with_retained_handle() {
        use std::os::windows::io::AsRawHandle;
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        let directory = std::env::temp_dir().join(format!(
            "appwrap-exited-fixture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let target = directory.join("appwrap-exited-fixture.exe");
        fs::copy(std::env::current_exe().unwrap(), &target).unwrap();
        let mut child = std::process::Command::new(&target)
            .arg("--list")
            .creation_flags(0x08000000)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("launch an inert copy of the test binary");
        assert!(child.wait().unwrap().success());
        // The Child deliberately remains alive so Windows retains its handle.
        assert_eq!(
            unsafe { WaitForSingleObject(child.as_raw_handle().cast(), 0) },
            WAIT_OBJECT_0
        );
        let observed = scan_upgrade_processes(&target);
        drop(child);
        fs::remove_file(&target).unwrap();
        fs::remove_dir(&directory).unwrap();
        assert!(observed.unwrap().is_empty());
    }

    #[test]
    fn declared_upgrade_close_enumerates_unique_hidden_unowned_class() {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };
        // Use a built-in Win32 class and only hidden test windows, so no
        // installed process or actual user's desktop window is signalled.
        struct FixtureWindow(HWND);
        impl Drop for FixtureWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        let create = |name: &str, owner: HWND| {
            let class: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let caption: Vec<u16> = "AppWrap synthetic hidden close test"
                .encode_utf16()
                .chain([0])
                .collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    caption.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    100,
                    100,
                    owner,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            FixtureWindow(hwnd)
        };
        let root = create("Static", std::ptr::null_mut());
        let owned = create("Static", root.0);
        let unrelated = create("Button", std::ptr::null_mut());
        let pid = std::process::id();
        let class: Vec<u16> = "Static".encode_utf16().collect();
        assert!(matches_upgrade_close_window(root.0, pid, &class));
        assert!(!matches_upgrade_close_window(owned.0, pid, &class));
        assert!(!matches_upgrade_close_window(unrelated.0, pid, &class));
        assert!(!matches_upgrade_close_window(root.0, 0, &class));
        let candidates = collect_upgrade_close_windows(&[pid], "Static").unwrap();
        assert_eq!(candidates.found, vec![(pid, root.0)]);
        let ambiguous = create("Static", std::ptr::null_mut());
        let candidates = collect_upgrade_close_windows(&[pid], "Static").unwrap();
        assert_eq!(candidates.found.len(), 2);
        assert!(candidates.found.contains(&(pid, ambiguous.0)));
        assert!(collect_upgrade_close_windows(&[pid], "StaticWrong")
            .unwrap()
            .found
            .is_empty());
    }

    #[test]
    fn explicit_uncheck_removes_only_the_verified_shortcut_object() {
        let directory = std::env::temp_dir().join(format!(
            "appwrap-shortcut-removal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let app = directory.join("Fixture.exe");
        let other = directory.join("Foreign.exe");
        let link = directory.join("fixture.lnk");
        let backup = directory.join("saved.lnk");
        fs::copy(std::env::current_exe().unwrap(), &app).unwrap();
        fs::copy(&app, &other).unwrap();
        let create = |path: &Path, target: &Path, arguments: &str| {
            let request = hex::encode(
                serde_json::to_vec(&serde_json::json!({
                    "pending": path, "target": target, "arguments": arguments,
                    "working_dir": &directory, "icon": target,
                }))
                .unwrap(),
            );
            let outcome = run_powershell_text(
                include_str!("write-shortcut.ps1"),
                &[request],
                Duration::from_secs(30),
            )
            .unwrap();
            assert!(outcome.status.success(), "{}", outcome.stderr);
        };
        let definition: ShortcutDefinition = serde_json::from_value(serde_json::json!({
            "name": "fixture", "target": "{app}/Fixture.exe", "location": "startup", "arguments": "--tray",
        })).unwrap();
        let version = Version::parse("1.0.0").unwrap();
        create(&link, &app, "--tray");
        let plan = plan_owned_shortcut_at(&directory, &definition, &version, link.clone())
            .unwrap()
            .expect("exact owned link");
        assert_eq!(
            guarded_pending_command(&directory, &definition, &version, &link).unwrap(),
            plan.identity
        );
        assert!(verify_guarded_shortcut_command(
            &directory,
            &definition,
            &version,
            &link,
            Some(&plan.identity)
        )
        .unwrap());

        fs::write(&backup, &plan.bytes).unwrap();
        // Replace the verified file with a genuine same-name foreign link.
        fs::remove_file(&link).unwrap();
        create(&link, &other, "--tray");
        let foreign_bytes = fs::read(&link).unwrap();
        assert!(guarded_pending_command(&directory, &definition, &version, &link).is_err());
        assert!(verify_guarded_shortcut_command(
            &directory,
            &definition,
            &version,
            &link,
            Some(&plan.identity)
        )
        .is_err());
        assert!(remove_verified_shortcut(&link, &plan.identity).is_err());
        assert!(
            plan_owned_shortcut_at(&directory, &definition, &version, link.clone())
                .unwrap()
                .is_none()
        );
        assert!(restore_verified_shortcut(&link, &backup, &plan.identity).is_err());
        assert_eq!(fs::read(&link).unwrap(), foreign_bytes);
        // Same target but customized arguments are not the original command.
        fs::remove_file(&link).unwrap();
        create(&link, &app, "--customized");
        let customized_bytes = fs::read(&link).unwrap();
        assert!(guarded_pending_command(&directory, &definition, &version, &link).is_err());
        assert!(
            plan_owned_shortcut_at(&directory, &definition, &version, link.clone())
                .unwrap()
                .is_none()
        );
        assert_eq!(fs::read(&link).unwrap(), customized_bytes);
        // Recreate the matching link and prove a fresh identity before removal.
        fs::remove_file(&link).unwrap();
        create(&link, &app, "--tray");
        let plan = plan_owned_shortcut_at(&directory, &definition, &version, link.clone())
            .unwrap()
            .expect("reverified owned link");
        fs::write(&backup, &plan.bytes).unwrap();
        remove_verified_shortcut(&link, &plan.identity).unwrap();
        assert!(!link.exists());
        restore_verified_shortcut(&link, &backup, &plan.identity).unwrap();
        assert_eq!(fs::read(&link).unwrap(), plan.bytes);
        for path in [&link, &backup, &app, &other] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(&directory).unwrap();
    }
    #[test]
    fn guarded_alias_customized_old_command_is_not_owned() {
        let directory = std::env::temp_dir().join(format!(
            "appwrap-alias-owner-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let app = directory.join("Fixture.exe");
        let foreign = directory.join("Foreign.exe");
        let link = directory.join("Old.lnk");
        fs::copy(std::env::current_exe().unwrap(), &app).unwrap();
        fs::copy(&app, &foreign).unwrap();
        let request=hex::encode(serde_json::to_vec(&serde_json::json!({"pending":&link,"target":&foreign,"arguments":"","working_dir":&directory,"icon":&foreign})).unwrap());
        let outcome = run_powershell_text(
            include_str!("write-shortcut.ps1"),
            &[request],
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(outcome.status.success(), "{}", outcome.stderr);
        let definition: ShortcutDefinition = serde_json::from_value(
            serde_json::json!({"name":"Old","target":"{app}/Fixture.exe","location":"desktop"}),
        )
        .unwrap();
        let bytes = fs::read(&link).unwrap();
        let version = Version::parse("1.0.0").unwrap();
        assert!(
            plan_owned_shortcut_at(&directory, &definition, &version, link.clone())
                .unwrap()
                .is_none()
        );
        assert_eq!(fs::read(&link).unwrap(), bytes);
        assert!(!directory.join("New.lnk").exists());
        for path in [&link, &app, &foreign] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(&directory).unwrap();
    }
    #[test]
    fn guarded_shortcut_rename_never_replaces_foreign_destination_and_roundtrips_identity() {
        let directory = std::env::temp_dir().join(format!(
            "appwrap-alias-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let old = directory.join("Old.lnk");
        let new = directory.join("New.lnk");
        // Inert synthetic bytes are sufficient to exercise held native file
        // identity and non-replacing rename (not Shell command verification).
        fs::write(&old, b"old owned").unwrap();
        let (_, identity, _) = locked_shortcut(&old, false).unwrap();
        fs::write(&new, b"foreign new").unwrap();
        assert!(rename_verified_shortcut(&old, &new, &identity).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"old owned");
        assert_eq!(fs::read(&new).unwrap(), b"foreign new");
        fs::remove_file(&new).unwrap();
        rename_verified_shortcut(&old, &new, &identity).unwrap();
        assert!(!old.exists());
        assert!(guarded_shortcut_creation_complete(&new, Some(&identity)).unwrap());
        fs::write(&old, b"foreign old").unwrap();
        assert!(rename_verified_shortcut(&new, &old, &identity).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"foreign old");
        fs::remove_file(&old).unwrap();
        rename_verified_shortcut(&new, &old, &identity).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"old owned");
        assert!(!new.exists());
        fs::write(&old, b"customized old").unwrap();
        assert!(rename_verified_shortcut(&old, &new, &identity).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"customized old");
        assert!(!new.exists());
        fs::remove_file(&old).unwrap();
        fs::remove_dir(&directory).unwrap();
    }

    #[test]
    fn guarded_fresh_publish_and_rollback_only_remove_exact_new_file() {
        let directory = std::env::temp_dir().join(format!(
            "appwrap-alias-create-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let stage = directory.join(".appwrap-shortcut-fixture");
        fs::create_dir(&stage).unwrap();
        let pending = stage.join("Pending.lnk");
        let dest = directory.join("New.lnk");
        fs::write(&pending, b"synthetic new").unwrap();
        let (_, identity, _) = locked_shortcut(&pending, false).unwrap();
        // No durable identity authorized publication; rollback must not touch a collision.
        fs::write(&dest, b"foreign").unwrap();
        restore_guarded_shortcut_create(&dest, None).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"foreign");
        assert!(publish_verified_shortcut(&pending, &dest, &identity, false).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"foreign");
        fs::remove_file(&dest).unwrap();
        publish_verified_shortcut(&pending, &dest, &identity, false).unwrap();
        assert!(guarded_shortcut_creation_complete(&dest, Some(&identity)).unwrap());
        restore_guarded_shortcut_create(&dest, Some(&identity)).unwrap();
        assert!(!dest.exists());
        fs::write(&dest, b"foreign replacement").unwrap();
        assert!(restore_guarded_shortcut_create(&dest, Some(&identity)).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"foreign replacement");
        fs::remove_file(&dest).unwrap();
        fs::remove_dir(&stage).unwrap();
        fs::remove_dir(&directory).unwrap();
    }
    #[test]
    fn automation_powershell_has_no_console_and_retains_output() {
        let result = run_process(
            system_exe("powershell.exe"),
            &[
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                r#"Add-Type -Namespace AppWrapTest -Name ConsoleProbe -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow();'; if ([AppWrapTest.ConsoleProbe]::GetConsoleWindow() -ne [IntPtr]::Zero) { exit 7 }; Write-Output 'no-console'; [Console]::Error.WriteLine('captured-stderr')"#.into(),
            ],
            std::env::temp_dir().as_path(),
            Duration::from_secs(30),
        )
        .expect("run inert PowerShell probe");
        assert!(result.status.success(), "{}", result.stderr);
        assert_eq!(result.stdout.trim(), "no-console");
        assert_eq!(result.stderr.trim(), "captured-stderr");
    }

    #[cfg(windows)]
    #[test]
    fn run_process_times_out_and_reaps_child() {
        // A direct child that would run for roughly a minute if the timeout
        // path failed to kill it. The timeout contract is: return an error
        // promptly instead of waiting for natural exit.
        // `ping` is addressed by its full System32 path so the test does not
        // depend on PATH (an empty or trimmed PATH made cmd fail to find it,
        // exit at once, and the test report a missing timeout). %SystemRoot%
        // never contains spaces, so the command line needs no quoting.
        let ping = system_exe("PING.EXE");
        assert!(ping.is_file(), "missing {}", ping.display());
        let started = std::time::Instant::now();
        let result = run_process(
            system_exe("cmd.exe"),
            &[
                "/d".into(),
                "/c".into(),
                format!("{} -n 60 127.0.0.1 >nul", ping.display()),
            ],
            std::env::temp_dir().as_path(),
            Duration::from_secs(2),
        );
        assert!(result.is_err(), "long-running process must time out");
        assert!(
            started.elapsed() < Duration::from_secs(12),
            "timeout must return promptly, not after the child exits naturally"
        );
    }
}

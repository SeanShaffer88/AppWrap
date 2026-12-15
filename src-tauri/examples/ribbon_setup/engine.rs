//! Native, process-exclusive Windows Installer bridge for the embedded Studio MSI.
//! The host verifies the payload and keeps its file and directory pinned until return.

use std::ffi::c_void;
use std::fs::{self, File};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::AsRawHandle;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

type Handler = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;

#[link(name = "msi")]
unsafe extern "system" {
    fn MsiSetInternalUI(level: u32, owner: *mut *mut c_void) -> u32;
    fn MsiSetExternalUIRecord(
        handler: Option<Handler>,
        filter: u32,
        context: *mut c_void,
        previous: *mut Option<Handler>,
    ) -> u32;
    fn MsiInstallProductW(package: *const u16, properties: *const u16) -> u32;
    fn MsiConfigureProductExW(
        product: *const u16,
        level: i32,
        state: i32,
        properties: *const u16,
    ) -> u32;
    fn MsiGetProductInfoExW(
        product: *const u16,
        sid: *const u16,
        context: u32,
        property: *const u16,
        value: *mut u16,
        length: *mut u32,
    ) -> u32;
    fn MsiRecordGetInteger(record: u32, field: u32) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct FileStandardInfo {
    allocation_size: i64,
    end_of_file: i64,
    number_of_links: u32,
    delete_pending: u8,
    directory: u8,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetFileInformationByHandleEx(
        file: *mut c_void,
        class: u32,
        info: *mut FileStandardInfo,
        size: u32,
    ) -> i32;
}

const REPARSE_POINT: u32 = 0x400;
const STAGE_ERROR: &str = "Setup needs a private, local AppWrap folder under LocalAppData\\Temp.";
const MSI_ERROR: &str = "The staged AppWrap MSI is missing, linked, or not a regular file.";

fn check_directory(dir: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(dir).map_err(|e| format!("{STAGE_ERROR} {e}"))?;
    if !metadata.is_dir() || metadata.file_attributes() & REPARSE_POINT != 0 {
        return Err(STAGE_ERROR.into());
    }
    Ok(())
}

/// Check before creating the private staging folder. Refuse network and device paths
/// before any filesystem probes, including those of paths supplied by the environment.
pub fn validate_root(path: &Path) -> Result<(), String> {
    let expected = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(STAGE_ERROR)?).join("Temp");
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(STAGE_ERROR.into());
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return Err(STAGE_ERROR.into());
    };
    if path.as_os_str() != expected.as_os_str() || parts.next() != Some(Component::RootDir) {
        return Err(STAGE_ERROR.into());
    }
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a complete, NUL-terminated drive designator.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        return Err("The setup workspace must be on a fixed local drive.".into());
    }
    let mut current = PathBuf::from(format!("{}:\\", char::from(drive)));
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(STAGE_ERROR.into());
        };
        let text = name.to_str().ok_or(STAGE_ERROR)?;
        if text.contains([':', '\0']) || text.ends_with([' ', '.']) {
            return Err(STAGE_ERROR.into());
        }
        current.push(name);
        check_directory(&current)?;
    }
    Ok(())
}

fn validate_package(path: &Path) -> Result<(), String> {
    let stage = path.parent().ok_or(STAGE_ERROR)?;
    let suffix = stage
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("AppWrap-"))
        .ok_or(STAGE_ERROR)?;
    if suffix.len() != 16
        || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        || path.file_name() != Some("AppWrap.msi".as_ref())
        || path.as_os_str().encode_wide().count() >= 260
    {
        return Err(STAGE_ERROR.into());
    }
    validate_root(stage.parent().ok_or(STAGE_ERROR)?)?;
    check_directory(stage)?;
    let metadata = fs::symlink_metadata(path).map_err(|e| format!("{MSI_ERROR} {e}"))?;
    if !metadata.is_file() || metadata.file_attributes() & REPARSE_POINT != 0 {
        return Err(MSI_ERROR.into());
    }
    let file = File::open(path).map_err(|e| format!("{MSI_ERROR} {e}"))?;
    let mut info = FileStandardInfo::default();
    // SAFETY: the handle is live and the buffer has the SDK's FILE_STANDARD_INFO layout.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            1, // FileStandardInfo
            &mut info,
            std::mem::size_of::<FileStandardInfo>() as u32,
        )
    };
    if ok == 0 || info.number_of_links != 1 || info.delete_pending != 0 || info.end_of_file <= 0 {
        return Err(MSI_ERROR.into());
    }
    Ok(())
}

// These are message classes (the high byte), not message box flags.
const ACTION_START: u32 = 8;
const ACTION_DATA: u32 = 9;
const PROGRESS: u32 = 10;
const COMMON_DATA: u32 = 11;
const FILTER: u32 = (1 << ACTION_START) | (1 << ACTION_DATA) | (1 << PROGRESS) | (1 << COMMON_DATA);
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;
const USER_EXIT: u32 = 1602;

#[derive(Default)]
struct Gauge {
    total: i64,
    completed: i64,
    per_item: i64,
    cancel_disabled: bool,
    last: u32,
}

impl Gauge {
    fn advance(&mut self, ticks: i64) {
        self.completed = self.completed.saturating_add(ticks).clamp(0, self.total);
    }

    // Interpret MSI progress records without parsing localized action text.
    // Script generation is a separate pass. Only execution ticks drive the ribbon.
    fn message(&mut self, kind: u32, [op, n, flag, script]: [i32; 4]) -> Option<u32> {
        match kind {
            COMMON_DATA if op == 2 => self.cancel_disabled = n == 0,
            ACTION_START => self.per_item = 0,
            ACTION_DATA => self.advance(self.per_item),
            PROGRESS => match op {
                0 => {
                    self.total = if script == 1 { 0 } else { i64::from(n.max(0)) };
                    // On reset field 3 is the *drawing* direction. A backward
                    // native bar starts full, but has completed zero work. Count
                    // ticks in either direction and let the UI unwrap on removal.
                    self.completed = 0;
                    self.per_item = 0;
                }
                1 => self.per_item = if flag == 1 { i64::from(n.max(0)) } else { 0 },
                2 if n != i32::MIN => self.advance(i64::from(n)),
                3 if n > 0 && self.total > 0 => {
                    self.total = self.total.saturating_add(i64::from(n));
                }
                _ => return None,
            },
            _ => return None,
        }
        if self.total == 0 {
            return None;
        }
        // A new estimate or phase may reduce the fraction. Match the ribbon's
        // high-water mark. Only the transaction result confirms completion.
        let value = (self.completed.saturating_mul(100) / self.total).min(99) as u32;
        if value <= self.last {
            return None;
        }
        self.last = value;
        Some(value)
    }
}

// MSI UI hooks are process-global. Refuse concurrent or reentrant installs, and
// serialize callback access separately so the Windows Installer thread may differ.
static INSTALL: Mutex<()> = Mutex::new(());
static ACTIVE: Mutex<usize> = Mutex::new(0);

struct Session<'a> {
    gauge: Gauge,
    cancel: &'a AtomicBool,
    progress: &'a (dyn Fn(u32) + Send + Sync),
}

impl Session<'_> {
    fn handle(&mut self, kind: u32, fields: [i32; 4]) -> i32 {
        if let Some(value) = self.gauge.message(kind, fields) {
            (self.progress)(value);
        }
        if !self.gauge.cancel_disabled && self.cancel.load(Ordering::Acquire) {
            ID_CANCEL
        } else {
            ID_OK
        }
    }
}

unsafe extern "system" fn record(context: *mut c_void, message: u32, handle: u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if context.is_null() || *active != context as usize {
            return 0;
        }
        let kind = message >> 24;
        let fields = match kind {
            ACTION_START | ACTION_DATA => [0; 4],
            COMMON_DATA | PROGRESS if handle != 0 => {
                // SAFETY: MSI owns this record for the callback duration only.
                std::array::from_fn(|i| unsafe { MsiRecordGetInteger(handle, i as u32 + 1) })
            }
            _ => return 0,
        };
        // SAFETY: only the registered context passes the gate. The mutex covers
        // this entire use. Teardown waits for it before releasing the session.
        let session = unsafe { &mut *context.cast::<Session<'_>>() };
        session.handle(kind, fields)
    }))
    .unwrap_or(-1) // Windows Installer's external-handler error. Never unwind through MSI.
}

struct Hooks {
    level: u32,
    previous: Option<Handler>,
    registered: bool,
}

impl Drop for Hooks {
    fn drop(&mut self) {
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = 0;
        // SAFETY: Windows Installer retains the prior hook's filter and context.
        // Passing the saved handler and filter 0 restores it. A null owner leaves
        // the process's parent window alone. INSTALL is held until both calls finish.
        unsafe {
            if self.registered {
                MsiSetExternalUIRecord(self.previous, 0, ptr::null_mut(), ptr::null_mut());
            }
            MsiSetInternalUI(self.level, ptr::null_mut());
        }
    }
}

fn properties(desktop: bool) -> &'static str {
    // The package is authored per-user. Never set ALLUSERS or allow caller properties.
    if desktop {
        "REBOOT=ReallySuppress MSIRESTARTMANAGERCONTROL=DisableShutdown ADDLOCAL=Studio,DesktopShortcut"
    } else {
        "REBOOT=ReallySuppress MSIRESTARTMANAGERCONTROL=DisableShutdown ADDLOCAL=Studio REMOVE=DesktopShortcut"
    }
}

const USER_MANAGED: u32 = 1;
const USER_UNMANAGED: u32 = 2;
const MACHINE: u32 = 4;
const UNKNOWN_PRODUCT: u32 = 1605;
const WRONG_PRODUCT: &str =
    "This installation does not match this AppWrap Setup. Use Installed apps to manage it.";

fn guid(value: &str) -> bool {
    value.len() == 38
        && value.bytes().enumerate().all(|(i, byte)| match i {
            0 => byte == b'{',
            9 | 14 | 19 | 24 => byte == b'-',
            37 => byte == b'}',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn property(product: &[u16], context: u32, key: &str) -> Result<Option<String>, String> {
    let mut buffer = [0u16; 256];
    let mut length = buffer.len() as u32;
    // SAFETY: product and key are NUL-terminated, NULL SID selects the current
    // user or machine context. The capacity is specified in UTF-16 code units.
    let status = unsafe {
        MsiGetProductInfoExW(
            product.as_ptr(),
            ptr::null(),
            context,
            wide(key).as_ptr(),
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    match status {
        0 if (length as usize) < buffer.len() => String::from_utf16(&buffer[..length as usize])
            .map(Some)
            .map_err(|_| WRONG_PRODUCT.into()),
        UNKNOWN_PRODUCT => Ok(None),
        _ => Err(format!(
            "Windows Installer could not verify {key} ({status})."
        )),
    }
}

// ProductCode identifies a version. PackageCode distinguishes rebuilds of it.
// MsiConfigureProductEx has no SID/context parameter, so reject ambiguous scopes.
fn registration(
    package: &str,
    mut read: impl FnMut(u32, &str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    if read(MACHINE, "State")?.is_some() || read(USER_MANAGED, "State")?.is_some() {
        return Err(WRONG_PRODUCT.into());
    }
    match read(USER_UNMANAGED, "State")?.as_deref() {
        None => return Ok(false),
        Some("5") => {}
        _ => return Err(WRONG_PRODUCT.into()),
    }
    let installed_code = read(USER_UNMANAGED, "PackageCode")?.ok_or(WRONG_PRODUCT)?;
    if !package.eq_ignore_ascii_case(&installed_code)
        || read(USER_UNMANAGED, "InstalledProductName")?.as_deref() != Some("AppWrap")
        || read(USER_UNMANAGED, "Publisher")?.as_deref() != Some("Sean Shaffer")
    {
        return Err(WRONG_PRODUCT.into());
    }
    Ok(true)
}

pub fn is_installed(product_code: &str) -> Result<bool, String> {
    let package = option_env!("APPWRAP_SETUP_PACKAGE_CODE").ok_or(WRONG_PRODUCT)?;
    if !guid(product_code)
        || !guid(package)
        || Some(product_code) != option_env!("APPWRAP_SETUP_PRODUCT")
    {
        return Err(WRONG_PRODUCT.into());
    }
    let product = wide(product_code);
    registration(package, |scope, key| property(&product, scope, key))
}

/// Only the private payload extracted and locked by the launcher may enter here.
pub fn install(
    path: &Path,
    desktop: bool,
    cancel: &AtomicBool,
    progress: impl Fn(u32) + Send + Sync,
) -> Result<u32, String> {
    execute(cancel, progress, || {
        validate_package(path)?;
        let product = option_env!("APPWRAP_SETUP_PRODUCT").ok_or(WRONG_PRODUCT)?;
        if is_installed(product)? {
            return Err("AppWrap is already installed. Reopen Setup to manage it.".into());
        }
        if cancel.load(Ordering::Acquire) {
            return Ok(USER_EXIT);
        }
        let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: both UTF-16 strings remain live for the synchronous call.
        Ok(unsafe { MsiInstallProductW(path.as_ptr(), wide(properties(desktop)).as_ptr()) })
    })
}

pub fn uninstall(
    product_code: &str,
    cancel: &AtomicBool,
    progress: impl Fn(u32) + Send + Sync,
) -> Result<u32, String> {
    execute(cancel, progress, || {
        if !is_installed(product_code)? {
            return Err("This copy of AppWrap is no longer installed.".into());
        }
        if cancel.load(Ordering::Acquire) {
            return Ok(USER_EXIT);
        }
        let options = wide("REBOOT=ReallySuppress MSIRESTARTMANAGERCONTROL=DisableShutdown");
        // SAFETY: both strings are terminated. INSTALLLEVEL_DEFAULT and
        // INSTALLSTATE_ABSENT remove only the independently checked product.
        Ok(unsafe { MsiConfigureProductExW(wide(product_code).as_ptr(), 0, 2, options.as_ptr()) })
    })
}

/// Preserve the native status even if a late cancellation request raced commit.
fn execute(
    cancel: &AtomicBool,
    progress: impl Fn(u32) + Send + Sync,
    transaction: impl FnOnce() -> Result<u32, String>,
) -> Result<u32, String> {
    let _exclusive = INSTALL
        .try_lock()
        .map_err(|_| "A Windows Installer operation is already active in this process.")?;
    if cancel.load(Ordering::Acquire) {
        return Ok(USER_EXIT);
    }
    let mut session = Session {
        gauge: Gauge::default(),
        cancel,
        progress: &progress,
    };
    let context = ptr::from_mut(&mut session).cast::<c_void>();
    // SAFETY: INSTALLUILEVEL_NONE disables internal dialogs; no owner change.
    let level = unsafe { MsiSetInternalUI(2, ptr::null_mut()) };
    if level == 0 {
        return Err("Could not select Windows Installer silent mode.".into());
    }
    let mut hooks = Hooks {
        level,
        previous: None,
        registered: false,
    };
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = context as usize;
    // SAFETY: hooks drops before session on every exit. No reference to session
    // is used by this thread while Windows Installer can issue callbacks.
    let status =
        unsafe { MsiSetExternalUIRecord(Some(record), FILTER, context, &mut hooks.previous) };
    if status != 0 {
        return Err(format!(
            "Could not register Windows Installer progress ({status})."
        ));
    }
    hooks.registered = true;
    if cancel.load(Ordering::Acquire) {
        return Ok(USER_EXIT);
    }
    transaction()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_generation_and_invalid_ticks_cannot_finish_installation() {
        let mut g = Gauge::default();
        assert_eq!(g.message(PROGRESS, [0, 100, 0, 1]), None);
        assert_eq!(g.message(PROGRESS, [2, 100, 0, 0]), None);
        assert_eq!(g.message(PROGRESS, [0, 20, 0, 0]), None);
        assert_eq!(g.message(PROGRESS, [2, 10, 0, 0]), Some(50));
        assert_eq!(g.message(PROGRESS, [2, i32::MIN, 0, 0]), None);
        assert_eq!(g.message(PROGRESS, [3, 20, 0, 0]), None);
        assert_eq!(g.message(PROGRESS, [2, 14, 0, 0]), Some(60));
        assert_eq!(g.message(PROGRESS, [2, i32::MAX, 0, 0]), Some(99));
        assert_eq!(g.message(PROGRESS, [2, 1, 0, 0]), None);
    }

    #[test]
    fn action_data_stops_at_next_action_and_reset_does_not_jump() {
        let mut g = Gauge::default();
        g.message(PROGRESS, [0, 20, 0, 0]);
        g.message(PROGRESS, [1, 4, 1, 0]);
        assert_eq!(g.message(ACTION_DATA, [0; 4]), Some(20));
        g.message(ACTION_START, [0; 4]);
        assert_eq!(g.message(ACTION_DATA, [0; 4]), None);
        assert_eq!(g.message(PROGRESS, [0, 20, 1, 0]), None);
        assert_eq!(g.message(PROGRESS, [2, 2, 0, 0]), None);
        assert_eq!(g.message(PROGRESS, [2, 4, 0, 0]), Some(30));
    }

    #[test]
    fn reverse_gauge_counts_work_instead_of_starting_at_99() {
        let mut g = Gauge::default();
        assert_eq!(g.message(PROGRESS, [0, 20, 1, 0]), None);
        assert_eq!(g.message(PROGRESS, [2, 6, 0, 0]), Some(30));
        assert_eq!(g.message(PROGRESS, [3, 20, 0, 0]), None);
        assert_eq!(g.message(PROGRESS, [1, 10, 1, 0]), None);
        assert_eq!(g.message(ACTION_DATA, [0; 4]), Some(40));
        assert_eq!(g.message(PROGRESS, [2, 24, 0, 0]), Some(99));
    }

    #[test]
    fn cancellation_respects_transaction_boundaries() {
        let cancel = AtomicBool::new(false);
        let mut session = Session {
            gauge: Gauge::default(),
            cancel: &cancel,
            progress: &|_| {},
        };
        session.handle(COMMON_DATA, [2, 0, 0, 0]);
        cancel.store(true, Ordering::Release);
        assert_eq!(session.handle(ACTION_DATA, [0; 4]), ID_OK);
        assert_eq!(session.handle(COMMON_DATA, [2, 1, 0, 0]), ID_CANCEL);
    }

    #[test]
    fn cancellation_before_install_never_enters_msi() {
        let cancel = AtomicBool::new(true);
        let result = install(Path::new("unused"), false, &cancel, |_| {
            panic!("unexpected progress")
        });
        assert_eq!(result, Ok(USER_EXIT));
        assert_eq!(uninstall("unused", &cancel, |_| {}), Ok(USER_EXIT));
    }

    #[test]
    fn only_an_unambiguous_per_user_package_is_removable() {
        let code = "{865B9E61-26D8-4688-B889-1BD8E46D88A1}";
        assert!(guid(code));
        assert!(!guid(&format!("{code} REMOVE=ALL")));
        assert!(!guid("{865B9E61-26D8-4688-B889-1BD8E46D88A!}"));
        let query = |scope, state: &str, stored: &str| {
            registration(code, |context, name| {
                if context != scope {
                    return Ok(None);
                }
                Ok(Some(
                    match name {
                        "State" => state,
                        "PackageCode" => stored,
                        "InstalledProductName" => "AppWrap",
                        "Publisher" => "Sean Shaffer",
                        _ => unreachable!(),
                    }
                    .to_string(),
                ))
            })
        };
        assert_eq!(query(0, "", ""), Ok(false));
        assert_eq!(query(USER_UNMANAGED, "5", code), Ok(true));
        assert!(query(USER_UNMANAGED, "5", "other-package").is_err());
        assert!(query(USER_UNMANAGED, "1", code).is_err());
        assert!(query(USER_MANAGED, "5", code).is_err());
        assert!(query(MACHINE, "5", code).is_err());
        assert!(registration(code, |_, _| Err("unreadable".into())).is_err());
    }

    #[test]
    fn rejects_invalid_staging_without_invoking_windows_installer() {
        for name in [
            "AppWrap.msi",
            r"\\server\share\Temp",
            r"\\?\C:\Temp",
            r"C:\Temp\AppWrap-0123456789abcdef\AppWrap.msi:stream",
        ] {
            assert!(validate_root(Path::new(name)).is_err());
            assert!(validate_package(Path::new(name)).is_err());
        }
        assert!(properties(true).contains("ADDLOCAL=Studio,DesktopShortcut"));
        assert!(properties(false).contains("REMOVE=DesktopShortcut"));
        for desktop in [true, false] {
            assert!(properties(desktop).contains("REBOOT=ReallySuppress"));
            assert!(!properties(desktop).contains("ALLUSERS"));
        }
    }
}

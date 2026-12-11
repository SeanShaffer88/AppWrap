//! Ownership and DACL hardening for per-machine AppWrap state.
//!
//! Per-machine installs keep their journal, receipt, staging payload, and
//! rollback backups under `%ProgramData%\AppWrap\State\<app-id>`. The default
//! `%ProgramData%` ACL lets standard users create folders there, and those
//! folders are owned by (and therefore writable by) the creating user. An
//! elevated installer that executes staged scripts, executables, or plugins
//! out of such a folder would run attacker-controlled code as an
//! administrator, and a forged receipt could point uninstall at any folder.
//!
//! This adapter closes that hole:
//!
//! * every directory from the anchor (`%ProgramData%\AppWrap`) down to the
//!   app's state folder is created with, or reset to, a protected DACL that
//!   grants full control only to SYSTEM, Administrators, and the elevated
//!   user running AppWrap, and read/execute to Users;
//! * an existing directory is accepted only if it is a real directory (not a
//!   junction, symlink, or other reparse point) owned by SYSTEM,
//!   Administrators, TrustedInstaller, or the elevated user running AppWrap;
//! * every entry already inside the state folder must pass the same checks
//!   (files must also have a single hard link) and is reset to the same
//!   protected DACL.
//!
//! All checks and DACL writes go through handles opened with
//! `FILE_FLAG_OPEN_REPARSE_POINT`, so nothing here ever follows a link.
//! Anything that fails a check aborts the operation with an actionable error
//! instead of being "repaired", because a non-admin owner can always rewrite
//! the DACL of what it owns.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path};

use appwrap_core::{Error, Result};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, IsWellKnownSid, SetKernelObjectSecurity, TokenUser,
    WinBuiltinAdministratorsSid, WinLocalSystemSid, DACL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Protected DACL: SYSTEM, Administrators, and the (elevated) user running
/// AppWrap get full control; Users get read/execute. Directories pass the
/// grants on to new files and subfolders.
fn protected_sddl(user_sid: &str, directory: bool) -> String {
    let flags = if directory { "OICI" } else { "" };
    format!(
        "D:P(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)(A;{flags};FA;;;{user_sid})(A;{flags};0x1200a9;;;BU)"
    )
}
const TRUSTED_INSTALLER_SID: &str =
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// Creates or re-secures every directory from `anchor` down to `state`, then
/// verifies and re-secures everything already inside `state`.
///
/// `anchor`'s parent must already exist and be trusted (it is
/// `%ProgramData%` in production). `state` must be a plain descendant of
/// `anchor`.
pub fn secure_machine_state(anchor: &Path, state: &Path) -> Result<()> {
    let relative = state.strip_prefix(anchor).map_err(|_| {
        Error::Integrity(format!(
            "per-machine state folder '{}' is outside '{}'",
            state.display(),
            anchor.display()
        ))
    })?;
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(Error::Integrity(format!(
            "per-machine state folder '{}' is not a plain descendant of '{}'",
            state.display(),
            anchor.display()
        )));
    }
    let policy = OwnerPolicy::current()?;
    let directory_sd = SecurityDescriptor::from_sddl(&protected_sddl(&policy.user_sid, true))?;
    let file_sd = SecurityDescriptor::from_sddl(&protected_sddl(&policy.user_sid, false))?;
    let mut current = anchor.to_path_buf();
    secure_directory(&current, &policy, &directory_sd)?;
    for component in relative.components() {
        current.push(component.as_os_str());
        secure_directory(&current, &policy, &directory_sd)?;
    }
    walk(state, &policy, Some((&directory_sd, &file_sd)))
}

/// Read-only check that `root` and everything below it are real (non-link)
/// entries owned by a trusted principal. Used right before staged content is
/// executed, to catch anything swapped in after [`secure_machine_state`].
pub fn verify_machine_tree(root: &Path) -> Result<()> {
    let policy = OwnerPolicy::current()?;
    let handle = open_entry(root, false)?;
    check_entry(root, &handle, &policy, true)?;
    walk(root, &policy, None)
}

fn secure_directory(
    path: &Path,
    policy: &OwnerPolicy,
    descriptor: &SecurityDescriptor,
) -> Result<()> {
    let wide = wide_path(path);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // Creating with the descriptor is atomic: there is no window in which
    // the new folder carries the weak inherited %ProgramData% ACL.
    if unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) } != 0 {
        return Ok(());
    }
    let error = unsafe { GetLastError() };
    if error != ERROR_ALREADY_EXISTS {
        return Err(Error::Io {
            path: path.to_path_buf(),
            source: std::io::Error::from_raw_os_error(error as i32),
        });
    }
    let handle = open_entry(path, true)?;
    check_entry(path, &handle, policy, true)?;
    set_dacl(path, &handle, descriptor)
}

/// Depth-first walk below `root`. With `secure` set, every entry is also
/// reset to the protected DACL.
fn walk(
    root: &Path,
    policy: &OwnerPolicy,
    secure: Option<(&SecurityDescriptor, &SecurityDescriptor)>,
) -> Result<()> {
    let entries = std::fs::read_dir(root).map_err(|source| Error::Io {
        path: root.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| Error::Io {
            path: root.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let handle = open_entry(&path, secure.is_some())?;
        let is_directory = check_entry(&path, &handle, policy, false)?;
        if let Some((directory_sd, file_sd)) = secure {
            let descriptor = if is_directory { directory_sd } else { file_sd };
            set_dacl(&path, &handle, descriptor)?;
        }
        drop(handle);
        if is_directory {
            walk(&path, policy, secure)?;
        }
    }
    Ok(())
}

/// Validates one entry through its handle and returns whether it is a
/// directory. `require_directory` rejects plain files.
fn check_entry(
    path: &Path,
    handle: &OwnedHandle,
    policy: &OwnerPolicy,
    require_directory: bool,
) -> Result<bool> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(handle.0, &mut info) } == 0 {
        return Err(last_io_error(path));
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(untrusted(
            path,
            "is a junction, symlink, or other reparse point",
        ));
    }
    let is_directory = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    if require_directory && !is_directory {
        return Err(untrusted(path, "is not a directory"));
    }
    if !is_directory && info.nNumberOfLinks != 1 {
        return Err(untrusted(path, "has additional hard links"));
    }
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            handle.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(Error::Io {
            path: path.to_path_buf(),
            source: std::io::Error::from_raw_os_error(status as i32),
        });
    }
    let descriptor = SecurityDescriptor(descriptor);
    let trusted = policy.trusts(owner);
    drop(descriptor);
    if !trusted {
        return Err(untrusted(
            path,
            "is not owned by SYSTEM, Administrators, or TrustedInstaller",
        ));
    }
    Ok(is_directory)
}

fn set_dacl(path: &Path, handle: &OwnedHandle, descriptor: &SecurityDescriptor) -> Result<()> {
    // SetKernelObjectSecurity changes exactly this object and never walks
    // children, so it cannot be steered through a link elsewhere in the tree.
    if unsafe { SetKernelObjectSecurity(handle.0, DACL_SECURITY_INFORMATION, descriptor.0) } == 0 {
        return Err(last_io_error(path));
    }
    Ok(())
}

fn open_entry(path: &Path, write_dac: bool) -> Result<OwnedHandle> {
    let wide = wide_path(path);
    let access = READ_CONTROL | FILE_READ_ATTRIBUTES | if write_dac { WRITE_DAC } else { 0 };
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(last_io_error(path));
    }
    Ok(OwnedHandle(handle))
}

fn untrusted(path: &Path, reason: &str) -> Error {
    Error::Integrity(format!(
        "per-machine state entry '{}' {reason}; it may have been planted by another user. \
         Delete it from an elevated prompt and run the installer again",
        path.display()
    ))
}

fn last_io_error(path: &Path) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source: std::io::Error::last_os_error(),
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// A `LocalAlloc`ed security descriptor or SID.
struct SecurityDescriptor(*mut c_void);

impl SecurityDescriptor {
    fn from_sddl(sddl: &str) -> Result<Self> {
        let wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(Error::message(format!(
                "could not build the per-machine security descriptor: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(Self(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

/// Principals allowed to own per-machine state: SYSTEM, Administrators,
/// TrustedInstaller, and the user running this (elevated) process, which
/// owns what it creates when the "default owner" policy is "object creator".
struct OwnerPolicy {
    trusted_installer: SecurityDescriptor,
    /// Raw `TOKEN_USER`; its SID pointer points into this same allocation.
    token_user: Vec<u64>,
    user_sid: String,
}

impl OwnerPolicy {
    fn current() -> Result<Self> {
        let wide: Vec<u16> = TRUSTED_INSTALLER_SID
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut sid: PSID = std::ptr::null_mut();
        if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) } == 0 {
            return Err(Error::message("could not resolve the TrustedInstaller SID"));
        }
        let trusted_installer = SecurityDescriptor(sid);
        let token_user = current_token_user()?;
        let user_sid = sid_string(token_user_sid(&token_user))?;
        Ok(Self {
            trusted_installer,
            token_user,
            user_sid,
        })
    }

    fn trusts(&self, owner: PSID) -> bool {
        if owner.is_null() {
            return false;
        }
        unsafe {
            IsWellKnownSid(owner, WinLocalSystemSid) != 0
                || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
                || EqualSid(owner, self.trusted_installer.0) != 0
                || EqualSid(owner, token_user_sid(&self.token_user)) != 0
        }
    }
}

fn token_user_sid(buffer: &[u64]) -> PSID {
    let token_user = buffer.as_ptr() as *const TOKEN_USER;
    unsafe { (*token_user).User.Sid }
}

fn sid_string(sid: PSID) -> Result<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(Error::message("could not format the process user SID"));
    }
    let length = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
    let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
    unsafe { LocalFree(text.cast()) };
    Ok(value)
}

/// Returns the raw `TOKEN_USER` buffer for this process. The embedded SID
/// pointer points into the same heap allocation, which never moves.
fn current_token_user() -> Result<Vec<u64>> {
    let mut token: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(Error::message("could not open the process token"));
    }
    let token = OwnedHandle(token);
    let mut needed = 0u32;
    unsafe {
        GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return Err(Error::message("could not size the process token user"));
    }
    // u64 backing keeps the TOKEN_USER header suitably aligned.
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(Error::message("could not read the process token user"));
    }
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "appwrap-secure-dir-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn dacl_sddl(path: &Path) -> String {
        let handle = open_entry(path, false).unwrap();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let status = unsafe {
            GetSecurityInfo(
                handle.0,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, 0);
        let descriptor = SecurityDescriptor(descriptor);
        let mut text: *mut u16 = std::ptr::null_mut();
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0);
        let length = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
        let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
        unsafe { LocalFree(text.cast()) };
        value
    }

    fn junction(target: &Path, link: &Path) {
        let status = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
    }

    fn assert_only_protected_grants(path: &Path) {
        let sddl = dacl_sddl(path);
        assert!(sddl.starts_with("D:P"), "{}: {sddl}", path.display());
        // Exactly the four grants: no inherited Users write or CREATOR OWNER.
        assert_eq!(sddl.matches("(A;").count(), 4, "{}: {sddl}", path.display());
        assert!(
            !sddl.contains(";0x116;;;BU)") && !sddl.contains(";FA;;;BU)"),
            "{sddl}"
        );
        assert!(!sddl.contains(";;;CO)"), "{sddl}");
    }

    #[test]
    fn creates_chain_with_protected_dacl() {
        let temp = TempDir::new();
        let anchor = temp.path().join("AppWrap");
        let state = anchor.join("State").join("demo-app");
        secure_machine_state(&anchor, &state).unwrap();
        for path in [&anchor, &anchor.join("State"), &state] {
            assert!(path.is_dir());
            assert_only_protected_grants(path);
        }
        // Idempotent on re-run.
        secure_machine_state(&anchor, &state).unwrap();
    }

    #[test]
    fn resecures_existing_tree_contents() {
        let temp = TempDir::new();
        let anchor = temp.path().join("AppWrap");
        let state = anchor.join("State").join("demo-app");
        // Pre-existing folders carry the weak inherited ACL of their parent.
        std::fs::create_dir_all(state.join("Staging").join("bin")).unwrap();
        std::fs::write(
            state.join("Staging").join("bin").join("setup.cmd"),
            b"@echo",
        )
        .unwrap();
        std::fs::write(state.join("install-receipt.json"), b"{}").unwrap();
        secure_machine_state(&anchor, &state).unwrap();
        assert_only_protected_grants(&state.join("Staging"));
        assert_only_protected_grants(&state.join("Staging").join("bin"));
        assert_only_protected_grants(&state.join("Staging").join("bin").join("setup.cmd"));
        assert_only_protected_grants(&state.join("install-receipt.json"));
        verify_machine_tree(&state).unwrap();
    }

    #[test]
    fn rejects_junction_in_chain() {
        let temp = TempDir::new();
        let anchor = temp.path().join("AppWrap");
        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir_all(&anchor).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        junction(&elsewhere, &anchor.join("State"));
        let error = secure_machine_state(&anchor, &anchor.join("State").join("demo-app"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("reparse point"), "{error}");
        assert!(!elsewhere.join("demo-app").exists());
    }

    #[test]
    fn rejects_junction_inside_state() {
        let temp = TempDir::new();
        let anchor = temp.path().join("AppWrap");
        let state = anchor.join("State").join("demo-app");
        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        junction(&elsewhere, &state.join("Staging"));
        assert!(secure_machine_state(&anchor, &state).is_err());
        assert!(verify_machine_tree(&state).is_err());
        // The junction target's DACL was never touched.
        assert!(!dacl_sddl(&elsewhere).starts_with("D:P"));
    }

    #[test]
    fn rejects_hard_linked_file() {
        let temp = TempDir::new();
        let anchor = temp.path().join("AppWrap");
        let state = anchor.join("State").join("demo-app");
        std::fs::create_dir_all(&state).unwrap();
        let outside = temp.path().join("victim.txt");
        std::fs::write(&outside, b"data").unwrap();
        std::fs::hard_link(&outside, state.join("install-journal.json")).unwrap();
        let error = secure_machine_state(&anchor, &state)
            .unwrap_err()
            .to_string();
        assert!(error.contains("hard links"), "{error}");
    }

    #[test]
    fn owner_policy_trusts_only_admin_principals() {
        let policy = OwnerPolicy::current().unwrap();
        let sid = |text: &str| {
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            let mut sid: PSID = std::ptr::null_mut();
            assert_ne!(
                unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) },
                0
            );
            SecurityDescriptor(sid)
        };
        for trusted in ["S-1-5-18", "S-1-5-32-544", TRUSTED_INSTALLER_SID] {
            assert!(policy.trusts(sid(trusted).0), "{trusted}");
        }
        assert!(policy.trusts(token_user_sid(&policy.token_user)));
        // Everyone, Users, Authenticated Users, and an arbitrary domain user.
        for untrusted in ["S-1-1-0", "S-1-5-32-545", "S-1-5-11", "S-1-5-21-1-2-3-1001"] {
            assert!(!policy.trusts(sid(untrusted).0), "{untrusted}");
        }
        assert!(!policy.trusts(std::ptr::null_mut()));
    }

    #[test]
    fn rejects_state_outside_anchor() {
        let temp = TempDir::new();
        let anchor = temp.path().join("AppWrap");
        assert!(secure_machine_state(&anchor, &temp.path().join("Other")).is_err());
        assert!(secure_machine_state(&anchor, &anchor.join("..").join("x")).is_err());
    }
}

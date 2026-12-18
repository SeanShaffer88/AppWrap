#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! PortableApps.com-format launcher with package-local state and exit cleanup.
//!
//! The child receives a package-local environment instead of host AppData,
//! ProgramData, temporary, profile, and WebView2 paths. No host registry values
//! are changed, so none need restoring. A Windows cleanup job owns the complete
//! child process tree, and ephemeral state is removed when the last portable
//! session exits. Interrupted sessions are recovered on the next run.

mod platform;

#[cfg(any(windows, test))]
use std::fs;

#[cfg(not(windows))]
fn main() {
    eprintln!("AppWrapPortable is supported only on Windows.");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    std::process::exit(run());
}

#[cfg(windows)]
fn run() -> i32 {
    match run_inner() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("AppWrap Portable: {error}");
            1
        }
    }
}

#[cfg(windows)]
fn run_inner() -> std::io::Result<i32> {
    use std::collections::BTreeMap;
    use std::env;
    use std::ffi::OsString;

    use platform::{ProcessJob, SessionMutex, SpawnOptions};

    let executable = env::current_exe()?;
    let root = executable
        .parent()
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "launcher has no parent directory",
            )
        })?
        .to_path_buf();
    let root = fs::canonicalize(&root)?;
    let app_dir = root.join("App");
    let app = app_dir.join("AppWrap.exe");
    if !app.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("missing application file: {}", app.display()),
        ));
    }

    let data = root.join("Data");
    let profile = prepare_portable_profile(&data)?;
    let sessions = data.join("portable-sessions");
    fs::create_dir_all(&sessions)?;
    let job = ProcessJob::new()?;
    let mutex_name = format!("AppWrapPortable.{:016x}", session_name_hash(&root));
    let mutex = SessionMutex::acquire(&mutex_name)?;

    // Recover only markers belonging to this package and no running process.
    // An abandoned mutex is safe: the OS releases it when its owner exits.
    remove_stale_sessions(&sessions)?;
    if active_session_count(&sessions)? == 0 {
        let _ = cleanup_ephemeral(&data);
    }

    let roaming = data.join("AppData").join("Roaming");
    let local = data.join("AppData").join("Local");
    let program_data = data.join("ProgramData");
    let temporary = data.join("Temp");
    let webview = data.join("WebView2");
    for directory in [&roaming, &local, &program_data, &temporary, &webview] {
        fs::create_dir_all(directory)?;
    }

    let own_session = Session::create(&sessions)?;
    let mut guard = CleanupGuard {
        data,
        sessions,
        marker: own_session.path,
        job: Some(job),
        complete: false,
    };

    let environment = BTreeMap::from([
        ("APPDATA".to_string(), roaming.into_os_string()),
        ("LOCALAPPDATA".to_string(), local.into_os_string()),
        ("PROGRAMDATA".to_string(), program_data.into_os_string()),
        ("TEMP".to_string(), temporary.clone().into_os_string()),
        ("TMP".to_string(), temporary.clone().into_os_string()),
        (
            "WEBVIEW2_USER_DATA_FOLDER".to_string(),
            webview.into_os_string(),
        ),
        ("USERPROFILE".to_string(), profile.clone().into_os_string()),
        ("HOME".to_string(), profile.into_os_string()),
        ("APPWRAP_PORTABLE".to_string(), OsString::from("1")),
        ("APPWRAP_PORTABLE_ROOT".to_string(), root.into_os_string()),
        (
            "PORTABLE_EXECUTABLE_DIR".to_string(),
            app_dir.clone().into_os_string(),
        ),
    ]);
    let options = SpawnOptions {
        application: app,
        arguments: env::args_os().skip(1).collect(),
        current_directory: app_dir,
        environment,
    };
    let mut child = match guard.job.as_ref().unwrap().spawn(&options) {
        Ok(child) => child,
        Err(error) => {
            let _ = guard.finish();
            return Err(error);
        }
    };
    drop(mutex);
    let code = match child.wait() {
        Ok(code) => code,
        Err(error) => {
            let _ = guard.finish();
            return Err(error);
        }
    };
    let code = i32::try_from(code).unwrap_or(1);
    let cleanup_failed = guard.finish().is_err();
    Ok(if cleanup_failed && code == 0 { 1 } else { code })
}

/// WinForms file dialogs ask the Windows Shell for the per-user Desktop even
/// when the dialog remembers a different directory. Our child USERPROFILE
/// is package-local, so supply that directory before starting the child.
#[cfg(any(windows, test))]
fn prepare_portable_profile(data: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    ensure_plain_directory(data)?;
    let profile = data.join("Profile");
    ensure_plain_directory(&profile)?;
    ensure_plain_directory(&profile.join("Desktop"))?;
    Ok(profile)
}

#[cfg(any(windows, test))]
fn ensure_plain_directory(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};

    // Create no deeper path until the preceding component is checked. Never
    // replace a user's file or create a Desktop through a profile junction.
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(path)?;
    let is_link = metadata.file_type().is_symlink();
    #[cfg(windows)]
    let is_link = {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        is_link || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    if !metadata.is_dir() || is_link {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!(
                "portable profile needs an ordinary directory: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
struct Session {
    path: std::path::PathBuf,
}

#[cfg(any(windows, test))]
impl Session {
    fn create(directory: &std::path::Path) -> std::io::Result<Self> {
        let (created, running) = platform::process_identity(std::process::id())
            .ok_or_else(|| std::io::Error::other("cannot identify portable launcher process"))?;
        if !running {
            return Err(std::io::Error::other("portable launcher is not running"));
        }
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let path = directory.join(format!("{}-{started}.session", std::process::id()));
        let temporary = path.with_extension("tmp");
        let contents = format!(
            "pid={}\ncreated={created}\nstarted={started}\n",
            std::process::id()
        );
        fs::write(&temporary, contents)?;
        fs::rename(&temporary, &path)?;
        Ok(Self { path })
    }
}

#[cfg(windows)]
struct CleanupGuard {
    data: std::path::PathBuf,
    sessions: std::path::PathBuf,
    marker: std::path::PathBuf,
    job: Option<platform::ProcessJob>,
    complete: bool,
}

#[cfg(windows)]
impl CleanupGuard {
    fn finish(&mut self) -> std::io::Result<()> {
        if self.complete {
            return Ok(());
        }
        let process_result = self
            .job
            .as_ref()
            .ok_or_else(|| std::io::Error::other("portable cleanup job is unavailable"))?
            .terminate_descendants();
        let mutex_name = format!(
            "AppWrapPortable.{:016x}",
            session_name_hash(self.data.parent().unwrap_or(&self.data))
        );
        let result = (|| {
            let _mutex = platform::SessionMutex::acquire(&mutex_name)?;
            let _ = fs::remove_file(&self.marker);
            remove_stale_sessions(&self.sessions)?;
            if active_session_count(&self.sessions)? == 0 {
                cleanup_ephemeral(&self.data)?;
            }
            Ok(())
        })();
        self.complete = true;
        process_result.and(result)
    }
}

#[cfg(windows)]
impl Drop for CleanupGuard {
    fn drop(&mut self) {
        if !self.complete {
            // Best effort for early errors. The job's kill-on-close setting is
            // the final safety net if this process is terminated abruptly.
            if let Some(job) = &self.job {
                let _ = job.terminate_descendants();
            }
            let mutex_name = format!(
                "AppWrapPortable.{:016x}",
                session_name_hash(self.data.parent().unwrap_or(&self.data))
            );
            if let Ok(_mutex) = platform::SessionMutex::acquire(&mutex_name) {
                let _ = fs::remove_file(&self.marker);
                if remove_stale_sessions(&self.sessions).is_ok()
                    && active_session_count(&self.sessions).unwrap_or(1) == 0
                {
                    let _ = cleanup_ephemeral(&self.data);
                }
            }
        }
    }
}

#[cfg(any(windows, test))]
fn active_session_count(directory: &std::path::Path) -> std::io::Result<usize> {
    Ok(fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|value| value == "session")
        })
        .count())
}

#[cfg(any(windows, test))]
fn remove_stale_sessions(directory: &std::path::Path) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|value| value != "session") {
            continue;
        }
        let contents = fs::read_to_string(&path).unwrap_or_default();
        let pid = value(&contents, "pid").and_then(|value| value.parse::<u32>().ok());
        let created = value(&contents, "created").and_then(|value| value.parse::<u64>().ok());
        let live = match (pid, created) {
            (Some(pid), Some(created)) => platform::process_identity(pid)
                .is_some_and(|(actual, running)| actual == created && running),
            _ => false,
        };
        if !live {
            fs::remove_file(&path)?;
            append_log(
                &directory
                    .parent()
                    .unwrap_or(directory)
                    .join("portable-launcher.log"),
                "recovered interrupted portable session",
            )?;
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn value<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    contents.lines().find_map(|line| {
        line.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix('='))
    })
}

#[cfg(any(windows, test))]
fn cleanup_ephemeral(data: &std::path::Path) -> std::io::Result<()> {
    let mut failure = None;
    for relative in [
        "Temp",
        "WebView2",
        "AppData/Local/Temp",
        "AppData/Roaming/Temp",
    ] {
        let path = data.join(relative);
        match remove_ephemeral_dir_with_backoff(|| fs::remove_dir_all(&path), std::thread::sleep) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                if failure.is_none() {
                    failure = Some(std::io::Error::new(
                        error.kind(),
                        format!("{relative}: {error}"),
                    ));
                }
            }
        }
    }
    if let Some(error) = failure {
        let _ = fs::write(data.join(".cleanup-pending"), error.to_string());
        let _ = append_log(
            &data.join("portable-launcher.log"),
            &format!("cleanup deferred until next launch: {error}"),
        );
        return Err(error);
    }
    let _ = fs::remove_file(data.join(".cleanup-pending"));
    append_log(
        &data.join("portable-launcher.log"),
        "portable session cleanup complete",
    )
}

// A just-closed WebView can still hold its profile or temp files after the
// owning job is stopped. Retry only these package-local, disposable paths.
// The caller holds the session mutex; another launch cannot enter mid-cleanup.
#[cfg(any(windows, test))]
fn remove_ephemeral_dir_with_backoff(
    mut remove: impl FnMut() -> std::io::Result<()>,
    mut sleep: impl FnMut(std::time::Duration),
) -> std::io::Result<()> {
    use std::io::ErrorKind;
    const DELAYS_MS: [u64; 7] = [25, 50, 100, 200, 400, 600, 625];

    for delay in DELAYS_MS.into_iter().map(Some).chain([None]) {
        match remove() {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            // Windows ERROR_SHARING_VIOLATION or ERROR_LOCK_VIOLATION.
            Err(error) if matches!(error.raw_os_error(), Some(32 | 33)) => {
                if let Some(delay_ms) = delay {
                    sleep(std::time::Duration::from_millis(delay_ms));
                } else {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("the final removal attempt always returns");
}

#[cfg(any(windows, test))]
fn append_log(path: &std::path::Path, message: &str) -> std::io::Result<()> {
    use std::io::Write;
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{timestamp} {message}")
}

#[cfg(any(windows, test))]
fn session_name_hash(root: &std::path::Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut hasher);
    hasher.finish()
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn mutable_directories_are_package_relative() {
        let root = PathBuf::from("C:\\AppWrapPortable");
        let data = root.join("Data");
        assert!(data.join("AppData").join("Roaming").starts_with(&root));
        assert!(data.join("WebView2").starts_with(&root));
        assert!(data.join("Profile").starts_with(&root));
    }

    #[test]
    fn cleanup_removes_ephemeral_state_but_preserves_user_data() {
        let root = test_directory();
        let data = root.join("Data");
        for relative in ["Temp/cache", "WebView2/profile", "AppData/Local/Temp"] {
            let directory = data.join(relative);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("temporary.txt"), "discard").unwrap();
        }
        let settings = data.join("AppData/Roaming/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, "keep").unwrap();
        cleanup_ephemeral(&data).unwrap();
        for relative in ["Temp", "WebView2", "AppData/Local/Temp"] {
            assert!(!data.join(relative).exists());
        }
        assert_eq!(fs::read_to_string(settings).unwrap(), "keep");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_sessions_are_removed_without_touching_live_sessions() {
        let root = test_directory();
        let sessions = root.join("Data/portable-sessions");
        fs::create_dir_all(&sessions).unwrap();
        let stale = sessions.join("stale.session");
        fs::write(&stale, "pid=4294967295\ncreated=1\nstarted=2\n").unwrap();
        fs::set_permissions(&stale, fs::Permissions::from_mode(0o444)).unwrap();
        let live = Session::create(&sessions).unwrap();
        remove_stale_sessions(&sessions).unwrap();
        assert!(!stale.exists());
        assert!(live.path.exists());
        assert_eq!(active_session_count(&sessions).unwrap(), 1);
        fs::remove_file(live.path).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    fn test_directory() -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "appwrap-portable-test-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn session_values_round_trip_without_json_dependencies() {
        let contents = "pid=42\ncreated=1234\nstarted=5678\n";
        assert_eq!(value(contents, "pid"), Some("42"));
        assert_eq!(value(contents, "created"), Some("1234"));
        assert_eq!(value(contents, "started"), Some("5678"));
        assert_eq!(value(contents, "missing"), None);
    }
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "appwrap-profile-test-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn cleanup_retries_closed_webview_locks_then_stops() {
        let mut attempts = 0;
        let mut slept = Vec::new();
        remove_ephemeral_dir_with_backoff(
            || {
                attempts += 1;
                match attempts {
                    1 => Err(std::io::Error::from_raw_os_error(32)),
                    2 => Err(std::io::Error::from_raw_os_error(33)),
                    _ => Ok(()),
                }
            },
            |delay| slept.push(delay.as_millis()),
        )
        .unwrap();
        assert_eq!(attempts, 3);
        assert_eq!(slept, [25, 50]);

        let mut budget = 0;
        let blocked = remove_ephemeral_dir_with_backoff(
            || Err(std::io::Error::from_raw_os_error(32)),
            |delay| budget += delay.as_millis(),
        )
        .unwrap_err();
        assert_eq!(blocked.raw_os_error(), Some(32));
        assert_eq!(budget, 2000);

        let permanent = remove_ephemeral_dir_with_backoff(
            || {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "not a lock",
                ))
            },
            |_| panic!("permanent failure must not be retried"),
        )
        .unwrap_err();
        assert_eq!(permanent.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_recovers_a_real_windows_sharing_violation() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = root();
        let cache = root.join("WebView2");
        fs::create_dir_all(&cache).unwrap();
        let file = cache.join("locked.tmp");
        fs::write(&file, "disposable").unwrap();
        let mut lock = Some(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(1) // FILE_SHARE_READ, no delete sharing
                .open(&file)
                .unwrap(),
        );
        let mut retries = 0;
        remove_ephemeral_dir_with_backoff(
            || fs::remove_dir_all(&cache),
            |_| {
                retries += 1;
                drop(lock.take());
            },
        )
        .unwrap();
        assert_eq!(retries, 1);
        assert!(!cache.exists());
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn fresh_profile_creates_local_desktop_and_preserves_existing_files() {
        let root = root();
        let data = root.join("Data");
        let profile = prepare_portable_profile(&data).unwrap();
        let desktop = profile.join("Desktop");
        assert_eq!(profile, data.join("Profile"));
        assert!(desktop.is_dir());

        let project = desktop.join("example.awproj");
        fs::write(&project, "preserve").unwrap();
        assert_eq!(prepare_portable_profile(&data).unwrap(), profile);
        cleanup_ephemeral(&data).unwrap();
        assert_eq!(fs::read_to_string(&project).unwrap(), "preserve");

        fs::remove_file(project).unwrap();
        fs::remove_file(data.join("portable-launcher.log")).unwrap();
        fs::remove_dir(desktop).unwrap();
        fs::remove_dir(profile).unwrap();
        fs::remove_dir(data).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn conflicting_desktop_file_is_not_replaced() {
        let root = root();
        let data = root.join("Data");
        let profile = data.join("Profile");
        fs::create_dir_all(&profile).unwrap();
        let desktop = profile.join("Desktop");
        fs::write(&desktop, "preserve the colliding file").unwrap();
        assert!(prepare_portable_profile(&data).is_err());
        assert_eq!(
            fs::read_to_string(&desktop).unwrap(),
            "preserve the colliding file"
        );
        fs::remove_file(desktop).unwrap();
        fs::remove_dir(profile).unwrap();
        fs::remove_dir(data).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn redirected_profile_does_not_provision_external_desktop() {
        use std::os::unix::fs::symlink;

        let root = root();
        let data = root.join("Data");
        let profile = data.join("Profile");
        let outside = root.join("Other");
        fs::create_dir(&data).unwrap();
        fs::create_dir(&outside).unwrap();
        symlink(&outside, &profile).unwrap();
        assert!(prepare_portable_profile(&data).is_err());
        assert!(!outside.join("Desktop").exists());
        fs::remove_file(profile).unwrap();
        fs::remove_dir(outside).unwrap();
        fs::remove_dir(data).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

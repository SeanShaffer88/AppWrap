//! WebView2 preflight performed before Tauri creates a WebView. This allows a
//! generated installer to use an explicitly bundled offline runtime or installer
//! instead of failing with an opaque WebView2 loader error.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use appwrap_core::archive::{asset_archive_path, ArchiveReader};
use appwrap_core::error::IoContext;
use appwrap_core::manifest::WebView2Options;
use appwrap_core::{Error, Result};

use crate::installer::load_installer;
use crate::platform;

pub fn ensure_webview2(installer: &Path) -> Result<Option<PathBuf>> {
    if platform::webview2_available() {
        return Ok(None);
    }
    let loaded = load_installer(installer, &[])?;
    if loaded.manifest.security.require_payload_signature && !loaded.trusted {
        return Err(Error::Validation("WebView2 is missing and the installer payload is not trusted; install WebView2 or pin the publisher key".into()));
    }
    let options = loaded
        .manifest
        .install
        .webview2
        .clone()
        .unwrap_or(WebView2Options {
            required: true,
            bundle: None,
            fixed_runtime: None,
            allow_install_bundle: false,
        });
    if !options.required {
        return Err(Error::message(
            "WebView2 is required for the installer UI but the package marked it optional",
        ));
    }
    let state = appwrap_core::paths::local_app_data()?
        .join("AppWrap")
        .join("WebView2")
        .join(&loaded.manifest.package.id);
    fs::create_dir_all(&state).context(&state)?;

    if let Some(relative) = &options.fixed_runtime {
        let executable = state.join("msedgewebview2.exe");
        if !executable.is_file() {
            let overlay = appwrap_core::archive::read_overlay(installer)?;
            let reader = ArchiveReader::open_overlay(installer, &overlay)?;
            let archive_path = asset_archive_path(relative)?;
            let unique = format!(
                "webview-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            );
            let temporary = state.join(unique);
            reader.extract(&temporary, None, |path| path == archive_path, None)?;
            let archive = appwrap_core::archive::safe_join(&temporary, &archive_path)?;
            extract_zip(&archive, &state)?;
            let _ = fs::remove_dir_all(&temporary);
        }
        if !state.join("msedgewebview2.exe").is_file() {
            return Err(Error::message(
                "the bundled WebView2 fixed runtime does not contain msedgewebview2.exe",
            ));
        }
        std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &state);
        return Ok(Some(state));
    }

    if let Some(relative) = &options.bundle {
        if !options.allow_install_bundle {
            return Err(Error::Validation(
                "the package bundles WebView2 but does not allow installing it".into(),
            ));
        }
        let overlay = appwrap_core::archive::read_overlay(installer)?;
        let reader = ArchiveReader::open_overlay(installer, &overlay)?;
        let archive_path = asset_archive_path(relative)?;
        let unique = format!(
            "webview-bootstrapper-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let temporary = state.join(unique);
        reader.extract(&temporary, None, |path| path == archive_path, None)?;
        let bootstrapper = appwrap_core::archive::safe_join(&temporary, &archive_path)?;
        let status = Command::new(&bootstrapper)
            .args(["/silent", "/install"])
            .status()
            .map_err(|source| Error::Io {
                path: bootstrapper.clone(),
                source,
            })?;
        let _ = fs::remove_dir_all(&temporary);
        if !status.success() || !platform::webview2_available() {
            return Err(Error::message(
                "the bundled WebView2 installer did not complete successfully",
            ));
        }
        return Ok(None);
    }

    Err(Error::message(
        "WebView2 is not installed and no offline bundle or fixed runtime is configured",
    ))
}

/// Resource ceilings for extracting the fixed WebView2 runtime. Archives can
/// only come from the package publisher, but a malicious or corrupt archive
/// must not be able to exhaust disk or CPU on the host.
const MAX_ZIP_ENTRIES: usize = 4096;
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Uncompressed size divided by compressed size, per entry.
const MAX_COMPRESSION_RATIO: u64 = 1000;

fn extract_zip(archive_path: &Path, destination: &Path) -> Result<()> {
    let file = File::open(archive_path).context(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| Error::Format(format!("invalid WebView2 archive: {error}")))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(Error::Validation(format!(
            "WebView2 archive contains more than {MAX_ZIP_ENTRIES} entries"
        )));
    }
    fs::create_dir_all(destination).context(destination)?;
    let root = destination.canonicalize().context(destination)?;
    let mut total_bytes: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| {
            Error::Format(format!("could not read WebView2 archive entry: {error}"))
        })?;
        let size = entry.size();
        let compressed = entry.compressed_size();
        if size > MAX_ENTRY_BYTES {
            return Err(Error::Validation(format!(
                "WebView2 archive entry '{index}' is larger than the per-file limit"
            )));
        }
        total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| Error::Format("WebView2 archive size accounting overflowed".into()))?;
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(Error::Validation(
                "WebView2 archive exceeds the total extraction limit".into(),
            ));
        }
        if size > 0 && (compressed == 0 || size / compressed > MAX_COMPRESSION_RATIO) {
            return Err(Error::Validation(format!(
                "WebView2 archive entry '{index}' exceeds the compression ratio limit"
            )));
        }
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| Error::Validation("WebView2 archive contains an unsafe path".into()))?;
        let output = appwrap_core::archive::safe_join(
            &root,
            &relative.to_string_lossy().replace('\\', "/"),
        )?;
        if entry.is_dir() {
            fs::create_dir_all(&output).context(&output)?;
            continue;
        }
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent).context(parent)?;
        }
        let mut writer = File::create(&output).context(&output)?;
        io::copy(&mut entry, &mut writer).context(&output)?;
        writer.flush().context(&output)?;
        let written = writer.metadata().context(&output)?.len();
        if written > size {
            return Err(Error::Format(
                "WebView2 archive entry wrote more bytes than declared".into(),
            ));
        }
    }
    Ok(())
}

pub fn show_native_error(message: &str) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let text = message
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let caption = "AppWrap"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
}

//! Immutable registered Setup slots shared by installation, recovery, and removal.

use crate::install_journal::reject_linked_path;
use crate::sink::InstallerExecutor;
use appwrap_core::archive::{read_overlay, OverlayInfo};
use appwrap_core::error::IoContext;
use appwrap_core::{Error, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn path(state: &Path, overlay: &OverlayInfo) -> PathBuf {
    // A same-version rebuild is a different package, even with the same
    // signing key. The signed message includes runtime, archive, and manifest.
    let mut identity = overlay.signature_message();
    identity.extend_from_slice(overlay.public_key.as_bytes());
    identity.extend_from_slice(&overlay.signature.to_bytes());
    identity.extend_from_slice(overlay.key_id.as_bytes());
    let hash = appwrap_core::integrity::sha256(&identity);
    state.join(format!("uninstall-{}.exe", hex::encode(&hash[..16])))
}

fn wrong_image() -> Error {
    Error::Validation(
        "This is not the recorded uninstaller for this installation. Use Installed Apps to remove it. No files were removed.".into(),
    )
}

/// Before opening a path sourced from a receipt, enforce the exact
/// containing directory and the supported registered filename form.
pub(crate) fn verify_slot_shape(state: &Path, recorded: &Path) -> Result<()> {
    let Some(identity) = recorded
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("uninstall-"))
        .and_then(|name| name.strip_suffix(".exe"))
    else {
        return Err(wrong_image());
    };
    if recorded.parent() != Some(state)
        || identity.len() != 32
        || !identity
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(wrong_image());
    }
    reject_linked_path(recorded)?;
    Ok(())
}

pub(crate) fn verify_slot(state: &Path, recorded: &Path, overlay: &OverlayInfo) -> Result<()> {
    let expected = path(state, overlay);
    if recorded != expected {
        return Err(wrong_image());
    }
    reject_linked_path(&expected)?;
    if !fs::symlink_metadata(&expected)
        .map_err(|_| wrong_image())?
        .is_file()
    {
        return Err(wrong_image());
    }
    Ok(())
}

pub(crate) fn verify_running(
    running: &Path,
    state: &Path,
    recorded: &Path,
    overlay: &OverlayInfo,
) -> Result<()> {
    verify_slot(state, recorded, overlay)?;
    if fs::canonicalize(running).map_err(|_| wrong_image())?
        != fs::canonicalize(recorded).map_err(|_| wrong_image())?
    {
        return Err(wrong_image());
    }
    Ok(())
}

pub(crate) fn ensure(
    executor: &dyn InstallerExecutor,
    state: &Path,
    installer: &Path,
    expected: &OverlayInfo,
) -> Result<PathBuf> {
    // Keep the prior receipt's image intact even for a same-version rebuild.
    // Reuse only after checking the complete signed identity.
    let destination = path(state, expected);
    reject_linked_path(&destination)?;
    if executor.mode().is_dry_run() {
        executor.copy_file(installer, &destination)?;
        return Ok(destination);
    }

    let matches_package = |path: &Path| -> Result<()> {
        let actual = read_overlay(path)?;
        if actual.runtime_hash != expected.runtime_hash
            || actual.archive_hash != expected.archive_hash
            || actual.manifest_hash != expected.manifest_hash
            || actual.public_key != expected.public_key
            || actual.signature != expected.signature
            || actual.key_id != expected.key_id
        {
            return Err(Error::Integrity(
                "The uninstaller copy does not match the verified installer package.".into(),
            ));
        }
        Ok(())
    };
    let verified_existing = || -> Result<bool> {
        use std::os::windows::fs::MetadataExt;

        match fs::symlink_metadata(&destination) {
            Ok(metadata) => {
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                if !metadata.is_file()
                    || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                {
                    return Err(Error::Validation(
                        "An existing uninstaller is not a regular file.".into(),
                    ));
                }
                matches_package(&destination)?;
                Ok(true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error).context(&destination),
        }
    };
    if verified_existing()? {
        return Ok(destination);
    }

    // The install mutex remains held across the check and publish. A failed
    // copy or verification cannot replace an image referenced by an old receipt.
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pending = state.join(format!(".uninstall-{}-{sequence}.exe", std::process::id()));
    reject_linked_path(&pending)?;
    executor.copy_file(installer, &pending)?;
    let publish = matches_package(&pending).and_then(|()| {
        if verified_existing()? {
            executor.remove_file(&pending)
        } else {
            executor.rename(&pending, &destination)
        }
    });
    if let Err(error) = publish {
        let _ = executor.remove_file(&pending);
        return Err(error);
    }
    Ok(destination)
}

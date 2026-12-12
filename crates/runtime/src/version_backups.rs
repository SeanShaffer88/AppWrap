//! Keep version identity separate from SemVer precedence. Backups are generations,
//! never overwritten in place. Only finished, identified copies are advertised.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use appwrap_core::error::IoContext;
use appwrap_core::integrity::{sha256, sha256_hex};
use appwrap_core::journal::InstallReceipt;
use appwrap_core::manifest::InstallScope;
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Error, Result, Version};

use crate::backup_metadata;
use crate::install_journal::{reject_linked_path, same_recorded_version};
use crate::sink::InstallerExecutor;

const MAX_ENTRIES: usize = 4096;

struct Published {
    generation: PathBuf,
    payload: PathBuf,
}

fn entries(path: &Path) -> Result<Vec<fs::DirEntry>> {
    reject_linked_path(path)?;
    let read = match fs::read_dir(path) {
        Ok(read) => read,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context(path),
    };
    let mut items = Vec::new();
    for item in read {
        if items.len() == MAX_ENTRIES {
            return Err(Error::Validation(
                "Too many backup entries to read safely. The existing backups were not changed."
                    .into(),
            ));
        }
        items.push(item.context(path)?);
    }
    Ok(items)
}

fn number(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    let number = u64::from_str_radix(name, 16).ok()?;
    (format!("{number:016x}") == name && number != 0).then_some(number)
}

pub(crate) fn reserve(
    executor: &dyn InstallerExecutor,
    paths: &InstallPaths,
    version: &Version,
) -> Result<PathBuf> {
    let bucket = paths.version_backup(version);
    reject_linked_path(&bucket)?;
    let bucket_entries = entries(&bucket)?;
    if bucket_entries.len() >= MAX_ENTRIES
        || (!bucket.exists() && entries(&paths.backup_generations())?.len() >= MAX_ENTRIES)
    {
        return Err(Error::Validation(
            "The backup folder is full. AppWrap kept the existing backups and did not start the upgrade.".into(),
        ));
    }
    let maximum = bucket_entries
        .iter()
        .filter_map(|entry| number(&entry.path()))
        .max()
        .unwrap_or(0);
    let next = maximum
        .checked_add(1)
        .ok_or_else(|| Error::Validation("The backup generation limit has been reached.".into()))?;
    let generation = bucket.join(format!("{next:016x}"));
    if !executor.mode().is_dry_run() {
        fs::create_dir_all(&bucket).context(&bucket)?;
        // Exclusive creation: never accept or overwrite a directory made
        // by another attempt. The per-app/scope mutex also serializes installs.
        fs::create_dir(&generation).context(&generation)?;
    }
    executor.write_bytes(
        &generation.join("version.json"),
        &serde_json::to_vec(version)?,
    )?;
    let payload = generation.join("payload");
    backup_metadata::mark_pending(executor, &payload)?;
    Ok(payload)
}

fn regular_bytes(path: &Path, max: u64) -> Result<Vec<u8>> {
    reject_linked_path(path)?;
    let meta = fs::symlink_metadata(path).context(path)?;
    if !meta.is_file() || meta.len() > max {
        return Err(Error::Validation(
            "A backup record is not a supported regular file.".into(),
        ));
    }
    fs::read(path).context(path)
}

pub(crate) fn publish(payload: &Path) -> Result<()> {
    // A copy without the signed predecessor proof remains available for
    // recovery, but is not a manual rollback choice.
    if backup_metadata::predecessor(payload).is_err() {
        return Ok(());
    }
    let generation = payload.parent().ok_or_else(|| {
        Error::Validation("The version backup does not name a generation.".into())
    })?;
    let marker = generation.join("complete");
    reject_linked_path(&marker)?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .context(&marker)?;
    Ok(())
}

fn newest_published(bucket: &Path) -> Result<Option<Published>> {
    let mut newest = None;
    for entry in entries(bucket)? {
        let generation = entry.path();
        let Some(index) = number(&generation) else {
            continue;
        };
        let marker = generation.join("complete");
        reject_linked_path(&marker)?;
        match fs::symlink_metadata(&marker) {
            // Do not discard a named completed generation on corruption;
            // the selector must refuse it rather than activate an older copy.
            Ok(_) if newest.as_ref().is_none_or(|(old, _)| index > *old) => {
                newest = Some((index, generation));
            }
            Ok(_) => (),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error).context(&marker),
        }
    }
    Ok(newest.map(|(_, generation)| Published {
        payload: generation.join("payload"),
        generation,
    }))
}

impl Published {
    fn version(&self) -> Result<Version> {
        regular_bytes(&self.generation.join("complete"), 0)?;
        let path = self.generation.join("version.json");
        Ok(serde_json::from_slice(&regular_bytes(&path, 512)?)?)
    }
}

fn saved_version(
    payload: &Path,
    root: &Path,
    app_id: &str,
    scope: InstallScope,
) -> Result<Version> {
    reject_linked_path(payload)?;
    if !fs::symlink_metadata(payload).context(payload)?.is_dir() {
        return Err(Error::Validation(
            "The version backup is not a directory.".into(),
        ));
    }
    let proof = backup_metadata::predecessor(payload)?;
    let folder = backup_metadata::metadata_dir(payload)?;
    let bytes = regular_bytes(&folder.join("prior-receipt.json"), 1024 * 1024)?;
    let receipt: InstallReceipt = serde_json::from_slice(&bytes)?;
    let image = folder.join("prior-installer.exe");
    reject_linked_path(&image)?;
    let image = fs::symlink_metadata(&image).context(&image)?;
    if sha256(&bytes) != proof.receipt_sha256
        || receipt.schema_version != 1
        || receipt.app_id != app_id
        || receipt.scope != scope.label()
        || receipt.install_root != root
        || !image.is_file()
        || image.len() == 0
        || image.len() > 512 * 1024 * 1024
    {
        return Err(Error::Validation(
            "The saved receipt or installer cannot identify this backup.".into(),
        ));
    }
    Ok(receipt.version)
}

fn legacy_name(version: &Version) -> Option<String> {
    let name = version.to_string().replace(['+', '-'], "_");
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
        .then_some(name)
}

fn named_legacy_version(
    payload: &Path,
    root: &Path,
    app_id: &str,
    scope: InstallScope,
) -> Option<Version> {
    let name = payload.file_name()?.to_str()?;
    // Do not interpret names like 1.2.3_rc.1. Learn the exact identity
    // from a digest-checked old receipt, or leave that generation alone.
    if !name.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let version = saved_version(payload, root, app_id, scope).ok()?;
    (legacy_name(&version).as_deref() == Some(name)).then_some(version)
}

pub(crate) fn select(
    paths: &InstallPaths,
    app_id: &str,
    scope: InstallScope,
    target: &Version,
) -> Result<PathBuf> {
    let missing = || {
        Error::Validation(
        "No complete backup with the exact requested version can be verified. AppWrap did not start rollback.".into()
    )
    };
    if let Some(published) = newest_published(&paths.version_backup(target))? {
        let version = published.version().map_err(|_| missing())?;
        if same_recorded_version(&version, target)
            && same_recorded_version(
                &saved_version(&published.payload, &paths.root, app_id, scope)
                    .map_err(|_| missing())?,
                target,
            )
        {
            return Ok(published.payload);
        }
        return Err(missing());
    }
    let name = legacy_name(target).ok_or_else(missing)?;
    for entry in entries(&paths.rollback)? {
        if entry.file_name().to_str() != Some(name.as_str()) {
            continue;
        }
        let path = entry.path();
        if named_legacy_version(&path, &paths.root, app_id, scope)
            .is_some_and(|version| same_recorded_version(&version, target))
        {
            return Ok(path);
        }
    }
    Err(missing())
}

pub(crate) fn rollback_target(target: &Version, current: &Version) -> bool {
    !target.is_newer_than(current) && !same_recorded_version(target, current)
}

pub(crate) fn list(
    paths: &InstallPaths,
    app_id: &str,
    scope: InstallScope,
    current: &Version,
) -> Result<Vec<Version>> {
    if scope != InstallScope::PerUser {
        return Ok(Vec::new());
    }
    let mut versions = Vec::new();
    for bucket in entries(&paths.backup_generations())? {
        let bucket = bucket.path();
        let Some(name) = bucket.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.len() != 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            continue;
        }
        let Ok(Some(published)) = newest_published(&bucket) else {
            continue;
        };
        let Ok(version) = published.version() else {
            continue;
        };
        if sha256_hex(version.to_string().as_bytes()) == name
            && rollback_target(&version, current)
            && saved_version(&published.payload, &paths.root, app_id, scope)
                .is_ok_and(|saved| same_recorded_version(&saved, &version))
        {
            versions.push(version);
        }
    }
    for entry in entries(&paths.rollback)? {
        if let Some(version) = named_legacy_version(&entry.path(), &paths.root, app_id, scope) {
            if rollback_target(&version, current)
                && newest_published(&paths.version_backup(&version))?.is_none()
            {
                versions.push(version);
            }
        }
    }
    // SemVer precedence can tie when exact recorded identities differ.
    versions.sort_by(|a, b| a.cmp(b).then_with(|| a.to_string().cmp(&b.to_string())));
    versions.dedup_by(|a, b| same_recorded_version(a, b));
    Ok(versions)
}

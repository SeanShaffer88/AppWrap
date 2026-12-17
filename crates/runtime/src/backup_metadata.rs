//! Recovery metadata stays next to a version backup, not inside its app files.

use std::fs;
use std::path::{Path, PathBuf};

use appwrap_core::error::IoContext;
use appwrap_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::install_journal::reject_linked_path;
use crate::sink::{write_json_atomic, InstallerExecutor};
use crate::transaction::IntegrationSnapshot;

#[derive(Serialize, Deserialize)]
struct Metadata<T> {
    schema_version: u32,
    /// None records that this is a new-layout backup still in preparation.
    /// A failed or interrupted write must not enable the legacy reader.
    snapshot: Option<T>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    predecessor: Option<PredecessorProof>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct PredecessorProof {
    pub(crate) receipt_sha256: [u8; 32],
    pub(crate) uninstall_sha256: [u8; 32],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) shortcut: Option<crate::shortcut_rollback::LinkIdentity>,
}

pub(crate) fn metadata_dir(backup: &Path) -> Result<PathBuf> {
    let mut name = backup
        .file_name()
        .ok_or_else(|| Error::Validation("the version backup does not name a folder".into()))?
        .to_os_string();
    name.push(".integration");
    Ok(backup.with_file_name(name))
}

pub(crate) fn mark_pending(executor: &dyn InstallerExecutor, backup: &Path) -> Result<()> {
    write_snapshot(executor, backup, None, None)
}

pub(crate) fn save(
    executor: &dyn InstallerExecutor,
    backup: &Path,
    snapshot: &IntegrationSnapshot,
    predecessor: Option<PredecessorProof>,
) -> Result<()> {
    write_snapshot(executor, backup, Some(snapshot), predecessor)
}

fn write_snapshot(
    executor: &dyn InstallerExecutor,
    backup: &Path,
    snapshot: Option<&IntegrationSnapshot>,
    predecessor: Option<PredecessorProof>,
) -> Result<()> {
    // This directory also marks the layout. Keep it in place when the
    // snapshot is replaced so a missing snapshot cannot enable fallback.
    let directory = metadata_dir(backup)?;
    let path = directory.join("snapshot.json");
    reject_linked_path(&path)?;
    executor.ensure_dir(&directory)?;
    write_json_atomic(
        executor,
        &path,
        &Metadata {
            schema_version: 1,
            snapshot,
            predecessor,
        },
    )
}

pub(crate) fn load(backup: &Path) -> Result<IntegrationSnapshot> {
    let directory = metadata_dir(backup)?;
    let sidecar = directory.join("snapshot.json");
    reject_linked_path(&sidecar)?;
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.is_dir() => (),
        Ok(_) => {
            return Err(Error::Validation(
                "The version backup metadata is not a directory.".into(),
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Older versions stored the snapshot here. Keep that recovery
            // path, but never delete this name from a restored app folder.
            // New backups have a sidecar marker before payload copy begins.
            let legacy = backup.join("integration.json");
            reject_linked_path(&legacy)?;
            return IntegrationSnapshot::load(&legacy);
        }
        Err(error) => return Err(error).context(&directory),
    }
    let incomplete = || {
        Error::Validation(
            "The version backup is not complete. AppWrap did not start rollback.".into(),
        )
    };
    let bytes = match fs::read(&sidecar) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(incomplete()),
        Err(error) => return Err(error).context(&sidecar),
    };
    let metadata: Metadata<IntegrationSnapshot> = serde_json::from_slice(&bytes)?;
    if metadata.schema_version != 1 {
        return Err(Error::Format("unsupported version backup metadata".into()));
    }
    metadata.snapshot.ok_or_else(incomplete)
}

/// The new manual rollback entry point never guesses a signed uninstall
/// identity from a legacy snapshot or a same-named file in the backup.
pub(crate) fn predecessor(backup: &Path) -> Result<PredecessorProof> {
    let path = metadata_dir(backup)?.join("snapshot.json");
    reject_linked_path(&path)?;
    let missing = || {
        Error::Validation(
        "The backup has no verified previous installer and receipt. AppWrap did not start rollback.".into(),
    )
    };
    let metadata = fs::symlink_metadata(&path).map_err(|_| missing())?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
        return Err(missing());
    }
    let value: Metadata<IntegrationSnapshot> =
        serde_json::from_slice(&fs::read(&path).context(&path)?)?;
    if value.schema_version != 1 || value.snapshot.is_none() {
        return Err(missing());
    }
    value.predecessor.ok_or_else(missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::{from_mode, ExecutionMode};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "appwrap-backup-metadata-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn backup(&self) -> PathBuf {
            self.0.join("1.0.0")
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn snapshot() -> IntegrationSnapshot {
        IntegrationSnapshot {
            registry: Default::default(),
            environment: Default::default(),
            associations: Default::default(),
            shortcuts: Vec::new(),
            services: Vec::new(),
            firewall: Vec::new(),
            arp: None,
        }
    }

    #[test]
    fn pending_marker_never_treats_a_payload_file_as_legacy_metadata() {
        let fixture = Fixture::new();
        let backup = fixture.backup();
        let executor = from_mode(ExecutionMode::Live);
        mark_pending(executor.as_ref(), &backup).unwrap();
        // Even parseable metadata in the app files is not trusted for a
        // backup that AppWrap never finished preparing.
        fs::create_dir(&backup).unwrap();
        let user_file = backup.join("integration.json");
        snapshot().save(executor.as_ref(), &user_file).unwrap();
        let old_file = fs::read(&user_file).unwrap();
        assert!(load(&backup)
            .unwrap_err()
            .to_string()
            .contains("not complete"));
        let metadata = metadata_dir(&backup).unwrap().join("snapshot.json");
        fs::remove_file(&metadata).unwrap();
        assert!(load(&backup)
            .unwrap_err()
            .to_string()
            .contains("not complete"));
        save(executor.as_ref(), &backup, &snapshot(), None).unwrap();
        assert!(load(&backup).is_ok());
        assert_eq!(fs::read(&user_file).unwrap(), old_file);
        assert!(metadata.is_file());
    }

    #[test]
    fn legacy_backup_remains_readable_without_a_sidecar() {
        let fixture = Fixture::new();
        let backup = fixture.backup();
        let executor = from_mode(ExecutionMode::Live);
        fs::create_dir(&backup).unwrap();
        let legacy = backup.join("integration.json");
        snapshot().save(executor.as_ref(), &legacy).unwrap();
        let original = fs::read(&legacy).unwrap();
        assert!(load(&backup).is_ok());
        assert_eq!(fs::read(&legacy).unwrap(), original);
        assert!(!metadata_dir(&backup).unwrap().exists());
    }

    #[test]
    fn damaged_sidecar_never_falls_back_to_an_app_file() {
        let fixture = Fixture::new();
        let backup = fixture.backup();
        let executor = from_mode(ExecutionMode::Live);
        fs::create_dir(&backup).unwrap();
        snapshot()
            .save(executor.as_ref(), &backup.join("integration.json"))
            .unwrap();
        mark_pending(executor.as_ref(), &backup).unwrap();
        fs::write(
            metadata_dir(&backup).unwrap().join("snapshot.json"),
            b"bad data",
        )
        .unwrap();
        assert!(load(&backup).is_err());
    }
}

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
}

fn sidecar_path(backup: &Path) -> Result<PathBuf> {
    let mut name = backup
        .file_name()
        .ok_or_else(|| Error::Validation("the version backup does not name a folder".into()))?
        .to_os_string();
    name.push(".integration.json");
    Ok(backup.with_file_name(name))
}

pub(crate) fn mark_pending(executor: &dyn InstallerExecutor, backup: &Path) -> Result<()> {
    write_snapshot(executor, backup, None)
}

pub(crate) fn save(
    executor: &dyn InstallerExecutor,
    backup: &Path,
    snapshot: &IntegrationSnapshot,
) -> Result<()> {
    write_snapshot(executor, backup, Some(snapshot))
}

fn write_snapshot(
    executor: &dyn InstallerExecutor,
    backup: &Path,
    snapshot: Option<&IntegrationSnapshot>,
) -> Result<()> {
    let path = sidecar_path(backup)?;
    reject_linked_path(&path)?;
    write_json_atomic(
        executor,
        &path,
        &Metadata {
            schema_version: 1,
            snapshot,
        },
    )
}

pub(crate) fn load(backup: &Path) -> Result<IntegrationSnapshot> {
    let sidecar = sidecar_path(backup)?;
    reject_linked_path(&sidecar)?;
    match fs::read(&sidecar) {
        Ok(bytes) => {
            let metadata: Metadata<IntegrationSnapshot> = serde_json::from_slice(&bytes)?;
            if metadata.schema_version != 1 {
                return Err(Error::Format("unsupported version backup metadata".into()));
            }
            metadata.snapshot.ok_or_else(|| {
                Error::Validation(
                    "The version backup is not complete. AppWrap did not start rollback.".into(),
                )
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Older versions stored the snapshot here. Keep that recovery
            // path, but never delete this name from a restored app folder.
            // New backups have a sidecar marker before payload copy begins.
            let legacy = backup.join("integration.json");
            reject_linked_path(&legacy)?;
            IntegrationSnapshot::load(&legacy)
        }
        Err(error) => Err(error).context(&sidecar),
    }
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
        save(executor.as_ref(), &backup, &snapshot()).unwrap();
        assert!(load(&backup).is_ok());
        assert_eq!(fs::read(&user_file).unwrap(), old_file);
        assert!(fixture.0.join("1.0.0.integration.json").is_file());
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
        assert!(!fixture.0.join("1.0.0.integration.json").exists());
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
        fs::write(sidecar_path(&backup).unwrap(), b"bad data").unwrap();
        assert!(load(&backup).is_err());
    }
}

//! Recovery metadata stays next to a version backup, not inside its app files.

use std::fs;
use std::path::{Path, PathBuf};

use appwrap_core::error::IoContext;
use appwrap_core::integrity::sha256_file;
use appwrap_core::journal::InstallReceipt;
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

fn metadata_dir(backup: &Path) -> Result<PathBuf> {
    let mut name = backup
        .file_name()
        .ok_or_else(|| Error::Validation("the version backup does not name a folder".into()))?
        .to_os_string();
    name.push(".integration");
    Ok(backup.with_file_name(name))
}

/// An older AppWrap rollback entrypoint may ignore a failed installation
/// journal and use an earlier ordinary backup. Do not start an alias
/// transaction while such a target exists. Read only: no backup is retired,
/// renamed, deleted or converted. An existing same-version backup must also
/// never be replaced by an alias transaction.
pub(crate) fn admit_guarded_alias_history(
    versions: &Path,
    reserved_new_backup: Option<&Path>,
) -> Result<()> {
    admit_alias_history(versions, reserved_new_backup, None)
}

/// Called only after the exact published TrayPad predecessor is authenticated
/// and the caller will hold its known older-runtime fence before mutation.
pub(crate) fn admit_fenced_traypad_history(
    versions: &Path,
    reserved_new_backup: Option<&Path>,
    current: &InstallReceipt,
) -> Result<()> {
    admit_alias_history(versions, reserved_new_backup, Some(current))
}

fn admit_alias_history(
    versions: &Path,
    reserved_new_backup: Option<&Path>,
    fenced_prior: Option<&InstallReceipt>,
) -> Result<()> {
    let refuse = || {
        Error::Validation(
        "Shortcut migration cannot safely preserve earlier ordinary or unverified rollback backups with this installed runtime. No backup was changed. Keep the existing installation until a compatible migration is available.".into())
    };
    if let Some(reserved) = reserved_new_backup {
        if reserved.parent() != Some(versions)
            || !reserved
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.is_ascii()
                        && !name.ends_with([' ', '.'])
                        && !name.ends_with(".integration")
                })
        {
            return Err(refuse());
        }
    }
    reject_linked_path(versions)?;
    match fs::symlink_metadata(versions) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context(versions),
        Ok(metadata) if metadata.is_dir() => (),
        Ok(_) => return Err(refuse()),
    }
    let mut entries = std::collections::BTreeSet::new();
    let mut seen = std::collections::BTreeSet::new();
    for entry in fs::read_dir(versions).context(versions)? {
        let entry = entry.context(versions)?;
        let path = entry.path();
        reject_linked_path(&path)?;
        let metadata = fs::symlink_metadata(&path).context(&path)?;
        if !metadata.is_dir() {
            return Err(refuse());
        }
        let name = entry.file_name().into_string().map_err(|_| refuse())?;
        if !name.is_ascii() || !seen.insert(name.to_ascii_lowercase()) {
            return Err(refuse());
        }
        entries.insert(path);
    }
    if reserved_new_backup.is_some_and(|reserved| {
        entries.iter().any(|path| {
            path.to_string_lossy()
                .eq_ignore_ascii_case(&reserved.to_string_lossy())
                || metadata_dir(reserved).is_ok_and(|sidecar| {
                    path.to_string_lossy()
                        .eq_ignore_ascii_case(&sidecar.to_string_lossy())
                })
        })
    }) {
        return Err(refuse());
    }
    let mut matched = std::collections::BTreeSet::new();
    for path in &entries {
        // Sidecars are admitted only as the exact pair of a real payload.
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".integration"))
        {
            continue;
        }
        let sidecar = metadata_dir(path)?;
        if !entries.contains(&sidecar) {
            return Err(refuse());
        }
        // load requires schema 2 for guarded snapshots, refuses legacy
        // guarded fallback, and fails on missing/corrupted metadata.
        let snapshot = load(path).map_err(|_| refuse())?;
        if !snapshot.has_guarded_shortcuts() {
            let current = fenced_prior.ok_or_else(refuse)?;
            let state = versions.parent().ok_or_else(refuse)?;
            load_predecessor_checked(path, |prior| {
                let expected_path =
                    versions.join(prior.version.to_string().replace(['+', '-'], "_"));
                expected_path == *path
                    && prior.version < current.version
                    && prior.app_id == current.app_id
                    && prior.scope == current.scope
                    && prior.install_root == current.install_root
                    && prior.name == current.name
                    && prior.publisher == current.publisher
                    && prior.uninstaller.parent() == Some(state)
                    && prior
                        .uninstaller
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| {
                            name.starts_with("uninstall-") && name.ends_with(".exe")
                        })
                    && snapshot.arp.as_ref().is_some_and(|saved| {
                        saved.app_id == prior.app_id
                            && saved.scope == prior.scope
                            && saved.install_root == prior.install_root
                            && saved.uninstaller == prior.uninstaller
                            && crate::install_journal::same_recorded_version(
                                &saved.version,
                                &prior.version,
                            )
                    })
            })
            .map_err(|_| refuse())?;
        } else if !snapshot.guarded_alias_contract || snapshot.guarded_alias_choices.is_empty() {
            return Err(refuse());
        }
        matched.insert(path.clone());
        matched.insert(sidecar);
    }
    if matched != entries {
        return Err(refuse());
    }
    Ok(())
}

/// Reserve both alias backup directories with create-new semantics. Publish
/// the guarded schema marker before copying any payload; old runtimes refuse
/// either the marker without a snapshot or completed schema-two metadata.
pub(crate) fn reserve_guarded_pending(
    executor: &dyn InstallerExecutor,
    backup: &Path,
) -> Result<()> {
    use std::io::Write;
    if executor.mode().is_dry_run() {
        return mark_pending(executor, backup);
    }
    let parent = backup
        .parent()
        .ok_or_else(|| Error::Validation("version backup parent missing".into()))?;
    executor.ensure_dir(parent)?;
    reject_linked_path(parent)?;
    let directory = metadata_dir(backup)?;
    reject_linked_path(&directory)?;
    reject_linked_path(backup)?;
    // Reserve the payload first: an existing historical payload must
    // never receive a new sidecar that changes its legacy lookup behavior.
    for path in [backup, directory.as_path()] {
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error).context(path),
            Ok(_) => {
                return Err(Error::Validation(
                    "An existing backup or sidecar was preserved".into(),
                ))
            }
        }
    }
    // create_dir cannot replace even an empty existing directory. A failed
    // reservation preserves any newly created empty directory for review.
    fs::create_dir(backup).context(backup)?;
    fs::create_dir(&directory).context(&directory)?;
    let path = directory.join("snapshot.json");
    let bytes = serde_json::to_vec_pretty(&Metadata::<IntegrationSnapshot> {
        schema_version: 2,
        snapshot: None,
    })?;
    let mut marker = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .context(&path)?;
    marker.write_all(&bytes).context(&path)?;
    marker.sync_all().context(&path)?;
    Ok(())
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
            schema_version: if snapshot.is_some_and(|s| s.has_guarded_shortcuts()) {
                2
            } else {
                1
            },
            snapshot,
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
            let snapshot = IntegrationSnapshot::load(&legacy)?;
            if snapshot.has_guarded_shortcuts() {
                return Err(Error::Validation(
                    "Guarded shortcut rollback metadata is missing; legacy fallback refused".into(),
                ));
            }
            return Ok(snapshot);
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
    if !matches!(metadata.schema_version, 1 | 2)
        || metadata
            .snapshot
            .as_ref()
            .is_some_and(|s| (s.has_guarded_shortcuts()) != (metadata.schema_version == 2))
    {
        return Err(Error::Format("unsupported version backup metadata".into()));
    }
    metadata.snapshot.ok_or_else(incomplete)
}

/// The receipt an upgrade replaced, and the uninstaller that receipt named.
#[derive(Serialize, Deserialize)]
struct Predecessor {
    receipt: Vec<u8>,
    uninstaller_sha256: [u8; 32],
}

pub(crate) fn save_predecessor(
    executor: &dyn InstallerExecutor,
    backup: &Path,
    receipt: &[u8],
    uninstaller: &Path,
) -> Result<()> {
    reject_linked_path(uninstaller)?;
    // Without the uninstaller there is nothing to prove later. The upgrade
    // still goes ahead; manual rollback of this backup is then refused.
    if !uninstaller.is_file() {
        return Ok(());
    }
    let path = metadata_dir(backup)?.join("predecessor.json");
    reject_linked_path(&path)?;
    write_json_atomic(
        executor,
        &path,
        &Predecessor {
            receipt: receipt.to_vec(),
            uninstaller_sha256: sha256_file(uninstaller)?,
        },
    )
}

/// The exact earlier receipt, only while its uninstaller is unchanged.
pub(crate) fn load_predecessor(backup: &Path) -> Result<(InstallReceipt, Vec<u8>)> {
    load_predecessor_checked(backup, |_| true)
}

pub(crate) fn load_predecessor_checked(
    backup: &Path,
    check: impl FnOnce(&InstallReceipt) -> bool,
) -> Result<(InstallReceipt, Vec<u8>)> {
    let refusal = || {
        Error::Validation(
            "AppWrap cannot restore the earlier receipt and uninstaller for this backup. AppWrap did not start rollback."
                .into(),
        )
    };
    let path = metadata_dir(backup)?.join("predecessor.json");
    reject_linked_path(&path)?;
    let bytes = fs::read(&path).map_err(|_| refusal())?;
    let saved: Predecessor = serde_json::from_slice(&bytes)?;
    let receipt: InstallReceipt = serde_json::from_slice(&saved.receipt)?;
    if !check(&receipt) {
        return Err(refusal());
    }
    reject_linked_path(&receipt.uninstaller)?;
    if sha256_file(&receipt.uninstaller).map_err(|_| refusal())? != saved.uninstaller_sha256 {
        return Err(refusal());
    }
    Ok((receipt, saved.receipt))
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
            guarded_renames: Vec::new(),
            guarded_alias_contract: false,
            guarded_alias_choices: std::collections::BTreeMap::new(),
            services: Vec::new(),
            firewall: Vec::new(),
            arp: None,
        }
    }

    #[test]
    fn fenced_history_only_admits_complete_matching_ordinary_predecessor_without_changes() {
        let fixture = Fixture::new();
        let executor = from_mode(ExecutionMode::Live);
        let versions = fixture.0.join("Versions");
        fs::create_dir(&versions).unwrap();
        let backup = versions.join("1.4.1");
        let reserved = versions.join("1.5.0");
        fs::create_dir(&backup).unwrap();
        let installer = fixture.0.join("uninstall-fixture.exe");
        fs::write(&installer, b"synthetic prior installer").unwrap();
        let root = fixture.0.join("TrayPad");
        let mut prior: InstallReceipt=serde_json::from_value(serde_json::json!({
            "schema_version":1,"app_id":"traypad","name":"TrayPad","version":"1.4.1","publisher":"Sean Shaffer",
            "install_root":&root,"scope":"per-user","installed_at":1,"uninstaller":&installer,"estimated_size":1,
            "component_ids":[],"rollback_available":false
        })).unwrap();
        fs::write(backup.join("owned.dat"), b"old content").unwrap();
        let mut before = snapshot();
        before.arp = Some(prior.clone());
        let old_bytes = serde_json::to_vec_pretty(&prior).unwrap();
        save(executor.as_ref(), &backup, &before).unwrap();
        save_predecessor(executor.as_ref(), &backup, &old_bytes, &installer).unwrap();
        let old_sidecar = metadata_dir(&backup).unwrap();
        let saved_snapshot = fs::read(old_sidecar.join("snapshot.json")).unwrap();
        let saved_predecessor = fs::read(old_sidecar.join("predecessor.json")).unwrap();
        prior.version = appwrap_core::Version::parse("1.5.0").unwrap();
        assert!(admit_guarded_alias_history(&versions, Some(&reserved)).is_err());
        assert!(admit_fenced_traypad_history(&versions, Some(&reserved), &prior).is_ok());
        let mut foreign = prior.clone();
        foreign.install_root = fixture.0.join("Different");
        assert!(admit_fenced_traypad_history(&versions, Some(&reserved), &foreign).is_err());
        assert!(admit_fenced_traypad_history(&versions, Some(&backup), &prior).is_err());
        assert!(!reserved.exists());
        assert_eq!(
            fs::read(old_sidecar.join("snapshot.json")).unwrap(),
            saved_snapshot
        );
        assert_eq!(
            fs::read(old_sidecar.join("predecessor.json")).unwrap(),
            saved_predecessor
        );
        assert_eq!(fs::read(backup.join("owned.dat")).unwrap(), b"old content");
        // A changed historical remover is not trusted merely by path.
        fs::write(&installer, b"changed").unwrap();
        assert!(admit_fenced_traypad_history(&versions, Some(&reserved), &prior).is_err());
    }

    #[test]
    fn guarded_history_refuses_earlier_ordinary_backup_and_never_replaces_reserved_pair() {
        let fixture = Fixture::new();
        let executor = from_mode(ExecutionMode::Live);
        let old = fixture.backup();
        let next = fixture.0.join("1.5.0");
        assert!(admit_guarded_alias_history(&fixture.0, Some(&next)).is_ok());
        fs::create_dir(&old).unwrap();
        fs::write(old.join("known.dat"), b"earlier ordinary payload").unwrap();
        save(executor.as_ref(), &old, &snapshot()).unwrap();
        let sidecar = metadata_dir(&old).unwrap().join("snapshot.json");
        let old_bytes = fs::read(&sidecar).unwrap();
        assert!(!load(&old).unwrap().has_guarded_shortcuts());
        assert!(admit_guarded_alias_history(&fixture.0, Some(&next)).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), old_bytes);
        assert_eq!(
            fs::read(old.join("known.dat")).unwrap(),
            b"earlier ordinary payload"
        );
        assert!(!next.exists());
        let legacy = fixture.0.join("0.9.0");
        fs::create_dir(&legacy).unwrap();
        fs::write(
            legacy.join("integration.json"),
            serde_json::to_vec(&snapshot()).unwrap(),
        )
        .unwrap();
        let legacy_bytes = fs::read(legacy.join("integration.json")).unwrap();
        assert!(reserve_guarded_pending(executor.as_ref(), &legacy).is_err());
        assert!(!metadata_dir(&legacy).unwrap().exists());
        assert_eq!(
            fs::read(legacy.join("integration.json")).unwrap(),
            legacy_bytes
        );
        // An independent fixture proves the accepted guarded history shape;
        // do not erase or convert the ordinary history even in this test.
        let guarded = Fixture::new();
        let prior = guarded.backup();
        let following = guarded.0.join("1.5.0");
        reserve_guarded_pending(executor.as_ref(), &prior).unwrap();
        let pending = metadata_dir(&prior).unwrap().join("snapshot.json");
        let pending_bytes = fs::read(&pending).unwrap();
        let observed: serde_json::Value = serde_json::from_slice(&pending_bytes).unwrap();
        assert_eq!(observed["schema_version"], 2);
        assert!(observed["snapshot"].is_null());
        assert!(admit_guarded_alias_history(&guarded.0, Some(&following)).is_err());
        assert!(reserve_guarded_pending(executor.as_ref(), &prior).is_err());
        assert_eq!(fs::read(&pending).unwrap(), pending_bytes);
        let mut guarded_snapshot = snapshot();
        guarded_snapshot.guarded_alias_contract = true;
        guarded_snapshot
            .guarded_alias_choices
            .insert("desktop:Fixture".into(), false);
        save(executor.as_ref(), &prior, &guarded_snapshot).unwrap();
        let committed = fs::read(&pending).unwrap();
        assert!(admit_guarded_alias_history(&guarded.0, Some(&following)).is_ok());
        assert!(admit_guarded_alias_history(&guarded.0, Some(&prior)).is_err());
        assert_eq!(fs::read(&pending).unwrap(), committed);
    }

    #[test]
    fn guarded_alias_backup_uses_schema_two_even_when_choice_was_off() {
        let fixture = Fixture::new();
        let executor = from_mode(ExecutionMode::Live);
        let backup = fixture.backup();
        let mut state = snapshot();
        state.guarded_alias_contract = true;
        save(executor.as_ref(), &backup, &state).unwrap();
        let metadata = metadata_dir(&backup).unwrap().join("snapshot.json");
        let bytes = fs::read(&metadata).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["schema_version"], 2);
        assert!(load(&backup).unwrap().guarded_alias_contract);
        value["schema_version"] = serde_json::json!(1);
        fs::write(&metadata, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(load(&backup).is_err());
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
        save(executor.as_ref(), &backup, &snapshot()).unwrap();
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

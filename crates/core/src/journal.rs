use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::IoContext;
use crate::{Error, Result, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalStage {
    Prepared,
    Extracting,
    Integrating,
    Actions,
    Finishing,
    Complete,
    RolledBack,
    Failed,
}

/// Written when automatic recovery after an installer failure could not
/// fully restore the previous state. The existence of this record on a
/// `Failed` journal means "do not trust the install root; use the backup".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryRecord {
    /// Plain-English explanation of what is wrong.
    pub reason: String,
    /// The backup of the previous installation, when one was made. It is
    /// never deleted automatically while a recovery record exists.
    pub backup_path: Option<PathBuf>,
    /// The specific restore steps that failed.
    pub failed_steps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallJournal {
    pub schema_version: u32,
    pub app_id: String,
    pub version: Version,
    pub previous_version: Option<Version>,
    pub stage: JournalStage,
    pub install_root: PathBuf,
    pub staging_root: PathBuf,
    pub started_at: u64,
    pub updated_at: u64,
    pub completed_files: BTreeMap<String, String>,
    pub created_paths: Vec<PathBuf>,
    pub registry_backup: PathBuf,
    pub profile_path: Option<PathBuf>,
    /// Set only when automatic recovery failed; see [`RecoveryRecord`].
    /// A journal without this field on a `RolledBack` stage is fully healthy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<RecoveryRecord>,
}

impl InstallJournal {
    pub fn new(
        app_id: &str,
        version: Version,
        previous_version: Option<Version>,
        install_root: PathBuf,
        staging_root: PathBuf,
        registry_backup: PathBuf,
    ) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Self {
            schema_version: 1,
            app_id: app_id.into(),
            version,
            previous_version,
            stage: JournalStage::Prepared,
            install_root,
            staging_root,
            started_at: now,
            updated_at: now,
            completed_files: BTreeMap::new(),
            created_paths: Vec::new(),
            registry_backup,
            profile_path: None,
            recovery: None,
        }
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Option<Self>> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(path).context(path)?;
        let journal = serde_json::from_slice::<Self>(&bytes)?;
        if journal.schema_version != 1 {
            return Err(Error::Format("unsupported install journal version".into()));
        }
        Ok(Some(journal))
    }

    pub fn save(&mut self, path: impl AsRef<Path>) -> Result<()> {
        self.updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).context(parent)?;
        }
        atomic_write_bytes(path, &serde_json::to_vec_pretty(self)?)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallReceipt {
    pub schema_version: u32,
    pub app_id: String,
    /// A same-name legacy migration uses an independent Windows registration.
    #[serde(default, skip_serializing_if = "is_false")]
    pub namespaced_arp: bool,
    pub name: String,
    pub version: Version,
    pub publisher: String,
    pub install_root: PathBuf,
    pub scope: String,
    pub installed_at: u64,
    pub uninstaller: PathBuf,
    pub estimated_size: u64,
    pub component_ids: Vec<String>,
    pub previous_version: Option<Version>,
    pub rollback_available: bool,
    /// Whether the user accepted the package license during installation.
    #[serde(default)]
    pub license_accepted: bool,
    /// Explicit effective choices captured for the completed installation. Older
    /// receipts have no reliable choice history and must not invent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut_choices: Option<BTreeMap<String, bool>>,
    /// Identity of a guarded shortcut (None records an explicit unowned/off
    /// choice). A later installer must not infer ownership from its name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub guarded_shortcut_identities: BTreeMap<String, Option<ShortcutFileIdentity>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ShortcutFileIdentity {
    pub volume: u32,
    pub index: u64,
    pub sha256: String,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl InstallReceipt {
    pub fn arp_key_name(&self) -> String {
        uninstall_key_name(&self.app_id, self.namespaced_arp)
    }
}

/// A colon is not legal in a package ID. Keep the fallback namespace
/// disjoint from every historical AppWrap registration.
pub fn uninstall_key_name(app_id: &str, namespaced: bool) -> String {
    if namespaced {
        format!("AppWrap:{app_id}")
    } else {
        app_id.to_owned()
    }
}

pub fn atomic_write_json<T: Serialize>(path: impl AsRef<Path>, value: &T) -> Result<()> {
    atomic_write_bytes(path, &serde_json::to_vec_pretty(value)?)
}

/// Atomically replace `path` with `bytes` by writing a uniquely named
/// temporary file in the same directory and renaming it into place. The
/// temporary is removed if writing or renaming fails, so interrupted runs
/// never strand `.tmp` files next to the destination.
pub fn atomic_write_bytes(path: impl AsRef<Path>, bytes: &[u8]) -> Result<()> {
    static NEXT_TEMPORARY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).context(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_string());
    for _ in 0..100 {
        let sequence = NEXT_TEMPORARY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temporary = path.with_file_name(format!(
            ".{}.appwrap-{}-{}.tmp",
            file_name,
            std::process::id(),
            sequence
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut file = match options.open(&temporary) {
            Ok(file) => file,
            Err(source) if source.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(source) => return Err(source).context(&temporary),
        };
        let written = file.write_all(bytes).and_then(|_| file.sync_all());
        drop(file);
        if let Err(source) = written {
            let _ = fs::remove_file(&temporary);
            return Err(source).context(&temporary);
        }
        if let Err(source) = fs::rename(&temporary, path) {
            let _ = fs::remove_file(&temporary);
            return Err(source).context(path);
        }
        return Ok(());
    }
    Err(Error::message("could not allocate a temporary output file"))
}

#[cfg(test)]
mod receipt_tests {
    use super::*;

    #[test]
    fn older_receipts_keep_the_original_registration_name() {
        let fixture = serde_json::json!({
            "schema_version": 1, "app_id": "simple", "name": "Simple",
            "version": "1.0.0", "publisher": "Fixture", "install_root": "fixture",
            "scope": "per-user", "installed_at": 1, "uninstaller": "fixture.exe",
            "estimated_size": 1, "component_ids": [], "rollback_available": false
        });
        let old: InstallReceipt = serde_json::from_value(fixture).unwrap();
        assert_eq!(old.arp_key_name(), "simple");
        assert!(serde_json::to_value(&old)
            .unwrap()
            .get("namespaced_arp")
            .is_none());
        let migrated = InstallReceipt {
            namespaced_arp: true,
            ..old
        };
        let roundtrip: InstallReceipt =
            serde_json::from_value(serde_json::to_value(migrated).unwrap()).unwrap();
        assert_eq!(roundtrip.app_id, "simple");
        assert_eq!(roundtrip.arp_key_name(), "AppWrap:simple");
    }
}

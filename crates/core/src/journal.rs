use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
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
        let temporary = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&temporary, bytes).context(&temporary)?;
        fs::rename(&temporary, path).context(path)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallReceipt {
    pub schema_version: u32,
    pub app_id: String,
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
}

pub fn atomic_write_json<T: Serialize>(path: impl AsRef<Path>, value: &T) -> Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context(parent)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(value)?).context(&temporary)?;
    fs::rename(&temporary, path).context(path)?;
    Ok(())
}

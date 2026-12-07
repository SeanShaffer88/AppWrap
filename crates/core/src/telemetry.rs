use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::IoContext;
use crate::manifest::TelemetryOptions;
use crate::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryEvent {
    pub timestamp: u64,
    pub kind: String,
    pub fields: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct TelemetryStore {
    path: PathBuf,
    enabled: bool,
    retention_days: u8,
}

impl TelemetryStore {
    pub fn new(directory: impl AsRef<Path>, options: &TelemetryOptions) -> Result<Self> {
        let path = directory.as_ref().join("telemetry.jsonl");
        Ok(Self {
            path,
            enabled: options.opt_in && options.local_only,
            retention_days: options.retention_days,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn record(&self, kind: &str, fields: &[&str]) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let allowed = [
            "app_version",
            "installer_version",
            "os_version",
            "architecture",
            "scope",
            "duration_ms",
            "result",
            "component_count",
        ];
        let fields = fields
            .iter()
            .copied()
            .filter(|field| allowed.contains(field))
            .map(str::to_owned)
            .collect();
        let event = TelemetryEvent {
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            kind: kind.chars().take(64).collect(),
            fields,
        };
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).context(parent)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .context(&self.path)?;
        serde_json::to_writer(&mut file, &event).map_err(Error::from)?;
        file.write_all(b"\n").context(&self.path)?;
        self.prune()?;
        Ok(())
    }

    pub fn crash(&self, message: &str) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let digest = crate::integrity::sha256_hex(message.as_bytes());
        self.record("crash", &["installer_version", "result"])
            .and_then(|_| self.record_with_digest("crash_digest", &digest))
    }

    fn record_with_digest(&self, kind: &str, digest: &str) -> Result<()> {
        let event = TelemetryEvent {
            timestamp: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            kind: kind.into(),
            fields: ["digest".into()].into_iter().collect(),
        };
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .context(&self.path)?;
        serde_json::to_writer(&mut file, &event).map_err(Error::from)?;
        file.write_all(b"\n").context(&self.path)?;
        let _ = digest;
        Ok(())
    }

    fn prune(&self) -> Result<()> {
        let cutoff = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .saturating_sub(self.retention_days as u64 * 86400);
        let content = fs::read_to_string(&self.path).unwrap_or_default();
        let retained = content
            .lines()
            .filter_map(|line| serde_json::from_str::<TelemetryEvent>(line).ok())
            .filter(|event| event.timestamp >= cutoff)
            .collect::<Vec<_>>();
        if retained.len() == content.lines().count() {
            return Ok(());
        }
        let mut output = String::new();
        for event in retained {
            output.push_str(&serde_json::to_string(&event).map_err(Error::from)?);
            output.push('\n');
        }
        fs::write(&self.path, output).context(&self.path)
    }

    pub fn clear(&self) -> Result<()> {
        if self.path.exists() {
            fs::remove_file(&self.path).context(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_is_off_by_default() {
        let temp = tempfile::tempdir().unwrap();
        let store = TelemetryStore::new(temp.path(), &TelemetryOptions::default()).unwrap();
        store.record("install", &["app_version"]).unwrap();
        assert!(!store.path().exists());
    }
}

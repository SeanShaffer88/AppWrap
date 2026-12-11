use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::integrity::sha256_file;
use crate::manifest::{appwrap_plugin_abi_version, PluginDefinition};
use crate::{Error, Result};

pub const PLUGIN_ABI_VERSION: u32 = appwrap_plugin_abi_version();

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRequest {
    pub action: String,
    pub install_root: String,
    pub version: String,
    pub scope: String,
    pub arguments: serde_json::Value,
    pub approvals: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginResponse {
    pub success: bool,
    pub message: String,
    pub artifacts: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PluginApproval {
    pub id: String,
    pub sha256: String,
}

pub fn validate_plugin_file(
    definition: &PluginDefinition,
    path: impl AsRef<std::path::Path>,
) -> Result<()> {
    validate_plugin_digest(definition, &sha256_file(path.as_ref())?)
}

/// Checks an already-computed SHA-256 of the plugin image against the
/// manifest. Loaders hash through a locked handle and call this, so the bytes
/// that were verified are the bytes that get loaded.
pub fn validate_plugin_digest(definition: &PluginDefinition, actual: &[u8; 32]) -> Result<()> {
    if hex::encode(actual) != definition.sha256.to_ascii_lowercase() {
        return Err(Error::Integrity(format!(
            "plugin '{}' hash mismatch",
            definition.id
        )));
    }
    if definition.abi_version != PLUGIN_ABI_VERSION {
        return Err(Error::Validation(format!(
            "plugin '{}' ABI mismatch",
            definition.id
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_abi_is_stable_for_v1() {
        assert_eq!(PLUGIN_ABI_VERSION, 1);
    }
}

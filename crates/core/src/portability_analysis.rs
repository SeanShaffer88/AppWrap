//! Read-only portability-provider capability evidence.
//!
//! These types grant no process, sandbox, service, driver or registry mutation
//! authority. Finding Sandboxie does not establish that capture is supported.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SandboxieProbeRequest {
    /// An explicitly selected installation; otherwise only standard Program
    /// Files locations are inspected. No PATH search or recursive discovery.
    pub installation_directory: Option<String>,
    #[serde(default)]
    pub expected_files: Vec<SandboxieToolPin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SandboxieToolPin {
    /// Only Start.exe, SbieSvc.exe and SbieDll.dll are accepted.
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxieCapabilityStatus {
    Unavailable,
    Detected,
    /// All fixed binary names matched supplied SHA-256/length pins. This is a
    /// snapshot, not permission to execute or a service identity guarantee.
    IdentityVerified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxieToolEvidence {
    pub name: String,
    pub path: String,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    pub pin_matched: bool,
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxieServiceState {
    Missing,
    Stopped,
    Running,
    Transitioning,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxieCapability {
    pub provider: String,
    pub status: SandboxieCapabilityStatus,
    pub installation_directory: Option<String>,
    pub tools: Vec<SandboxieToolEvidence>,
    pub service_state: SandboxieServiceState,
    /// Querying the named service is not authentication of its running image.
    pub service_identity_verified: bool,
    pub execution_supported: bool,
    pub fallback: String,
    pub diagnostics: Vec<String>,
    pub limitations: Vec<String>,
}

impl SandboxieCapability {
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            provider: "Sandboxie-Plus".into(),
            status: SandboxieCapabilityStatus::Unavailable,
            installation_directory: None,
            tools: Vec::new(),
            service_state: SandboxieServiceState::Unknown,
            service_identity_verified: false,
            execution_supported: false,
            fallback: "dryRunAnalysis".into(),
            diagnostics: vec![message.into()],
            limitations: vec![
                "Read-only capability inspection; no application or sandbox was run.".into(),
                "File and registry changes were not observed; no portability rules were generated.".into(),
                "Dry-run package analysis describes declared effects only; it does not prove portability or host cleanup.".into(),
            ],
        }
    }
}

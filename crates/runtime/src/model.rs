use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use appwrap_core::condition::EvaluationContext;
use appwrap_core::health::HealthSnapshot;
use appwrap_core::manifest::{InstallScope, PackageManifest};
use appwrap_core::preview::PreviewResult;
use appwrap_core::profiler::ProfileReport;
use appwrap_core::Version;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct InstallRequest {
    pub installer: PathBuf,
    pub install_root: Option<PathBuf>,
    pub scope: Option<InstallScope>,
    pub components: Option<BTreeSet<String>>,
    pub shortcuts: BTreeMap<String, bool>,
    /// Actual checkbox interactions in the reviewed desktop wizard. Prefilled defaults are not consent to remove a previous shortcut.
    pub explicit_shortcut_changes: BTreeSet<String>,
    pub silent: bool,
    pub quiet: bool,
    pub update: bool,
    pub simulate: bool,
    pub resume: bool,
    pub retained_evidence: Option<PathBuf>,
    pub launch: bool,
    pub no_launch: bool,
    pub verbose: bool,
    pub approved_actions: BTreeSet<String>,
    pub approved_plugins: BTreeSet<String>,
    pub trusted_keys: Vec<[u8; 32]>,
    pub allow_untrusted: bool,
    /// The user accepted the package license shown by the installer or passed
    /// `--accept-license` on the command line. Required when the manifest
    /// declares `package.license.require_acceptance = true`.
    #[serde(default)]
    pub license_accepted: bool,
    pub hardware_secret: Option<String>,
    pub passthrough_arguments: Vec<String>,
}

impl Default for InstallRequest {
    fn default() -> Self {
        Self {
            installer: PathBuf::new(),
            install_root: None,
            scope: None,
            components: None,
            shortcuts: BTreeMap::new(),
            explicit_shortcut_changes: BTreeSet::new(),
            silent: false,
            quiet: false,
            update: false,
            simulate: false,
            resume: false,
            retained_evidence: None,
            launch: true,
            no_launch: false,
            verbose: false,
            approved_actions: BTreeSet::new(),
            approved_plugins: BTreeSet::new(),
            trusted_keys: Vec::new(),
            allow_untrusted: false,
            license_accepted: false,
            hardware_secret: None,
            passthrough_arguments: Vec::new(),
        }
    }
}

/// Shown by every user-facing surface while a dry-run is active so nobody
/// confuses a simulation with a real installation.
pub const DRY_RUN_BANNER: &str = "Simulation Mode — No Host Changes";

/// A single intended side effect recorded by the dry-run executor. Every
/// mutation the live pipeline would perform is captured here instead, with
/// the step it belongs to and the target it would have touched.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedAction {
    pub step: String,
    pub operation: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

impl std::fmt::Display for PlannedAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {} → {}", self.step, self.operation, self.target)?;
        if let Some(bytes) = self.bytes {
            write!(f, " ({bytes} bytes)")?;
        }
        if let Some(detail) = &self.detail {
            write!(f, " — {detail}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSummary {
    pub app_id: String,
    pub name: String,
    pub version: Version,
    pub previous_version: Option<Version>,
    pub install_root: PathBuf,
    pub scope: InstallScope,
    pub components: BTreeSet<String>,
    pub installed_files: usize,
    pub installed_bytes: u64,
    pub simulated: bool,
    /// True when the run was executed by the dry-run executor: every intended
    /// side effect is listed in `planned_actions` and the host was untouched.
    #[serde(default)]
    pub is_dry_run: bool,
    /// The recorded plan. Empty for live runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planned_actions: Vec<PlannedAction>,
    pub resumed: bool,
    pub profile: ProfileReport,
    pub preview: Option<PreviewResult>,
    pub health: HealthSnapshot,
    /// A successful progress-only update restores the previously running app,
    /// never a generic unsaved memory or command-line snapshot.
    #[serde(default)]
    pub restarted_previous_instance: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_warning: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
// Events are emitted a handful of times per run and serialized immediately,
// so boxing the large terminal variants would only add indirection.
#[allow(clippy::large_enum_variant)]
pub enum InstallEvent {
    Log {
        level: String,
        message: String,
    },
    Progress {
        stage: String,
        completed: u64,
        total: u64,
    },
    Health {
        snapshot: HealthSnapshot,
    },
    Prerequisite {
        id: String,
        status: String,
        message: String,
    },
    Trust {
        trusted: bool,
        key_id: String,
        public_key: String,
    },
    Complete {
        summary: InstallSummary,
    },
    StepStarted {
        step: String,
        label: String,
    },
    /// Emitted in dry-run mode by step handlers that loop over items. Live
    /// runs report the same stages through `Progress` instead.
    ItemSimulated {
        step: String,
        operation: String,
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<u64>,
    },
    StepCompleted {
        step: String,
    },
    Failed {
        message: String,
    },
}

pub trait EventSink: Send + Sync {
    fn emit(&self, event: InstallEvent);
}

#[derive(Debug, Default)]
pub struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _event: InstallEvent) {}
}

#[derive(Debug, Clone)]
pub struct RuntimeContext {
    pub evaluation: EvaluationContext,
    pub elevated: bool,
    pub system_theme: String,
    pub accent_color: String,
    pub webview2_available: bool,
}

impl Default for RuntimeContext {
    fn default() -> Self {
        Self {
            evaluation: EvaluationContext::default(),
            elevated: false,
            system_theme: "dark".into(),
            accent_color: "#88c0d0".into(),
            webview2_available: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoadedInstaller {
    pub path: PathBuf,
    pub manifest: PackageManifest,
    pub trusted: bool,
    pub key_id: String,
    pub public_key: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_request_uses_camel_case_and_defaults() {
        let request: InstallRequest = serde_json::from_str("{}").unwrap();
        assert!(request.installer.as_os_str().is_empty());
        assert!(request.install_root.is_none());
        assert!(request.launch);

        let request: InstallRequest = serde_json::from_str(
            r#"{"installRoot":"C:\\Apps\\Demo","approvedActions":["register"],"noLaunch":true}"#,
        )
        .unwrap();
        assert_eq!(request.install_root, Some(PathBuf::from("C:\\Apps\\Demo")));
        assert!(request.approved_actions.contains("register"));
        assert!(request.no_launch);
        let value = serde_json::to_value(request).unwrap();
        assert!(value.get("installRoot").is_some());
        assert!(value.get("approvedActions").is_some());
        assert!(value.get("noLaunch").is_some());
    }
}

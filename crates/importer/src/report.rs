//! The import report: a stable, machine-readable summary of what converted,
//! what changed meaning, and what needs a human.

use serde::{Deserialize, Serialize};

/// How severe a finding is. The import outcome is derived from the highest
/// severity present; `Info` never affects it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Notable, but not actionable or already handled safely.
    Info,
    /// Converted with changed meaning, or could not be converted without the
    /// user's review. Needs a human before shipping.
    Manual,
    /// Unsupported behavior that affects install, upgrade, or uninstall.
    /// Blocks a compatibility pass; it is never silently dropped.
    Blocked,
}

/// Where a finding came from. Always present for findings produced while
/// reading the project; absent for findings about the project as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    /// Project-relative file the entry came from (after `#include` resolution).
    pub file: String,
    /// 1-based line within that file.
    pub line: usize,
    /// INI section, e.g. `Files`.
    pub section: String,
    /// Entry key or setting name, e.g. `Source` or `Icons`. Absent for
    /// section-level findings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    /// Stable machine-readable code, e.g. `inno.code-section`, `inno.check-function`.
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<SourceLocation>,
}

impl Finding {
    pub fn new(
        severity: Severity,
        code: impl Into<String>,
        message: impl Into<String>,
        location: Option<SourceLocation>,
    ) -> Self {
        Self {
            severity,
            code: code.into(),
            message: message.into(),
            location,
        }
    }

    pub fn info(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Info, code, message, None)
    }

    pub fn manual(
        code: impl Into<String>,
        message: impl Into<String>,
        location: Option<SourceLocation>,
    ) -> Self {
        Self::new(Severity::Manual, code, message, location)
    }

    pub fn blocked(
        code: impl Into<String>,
        message: impl Into<String>,
        location: Option<SourceLocation>,
    ) -> Self {
        Self::new(Severity::Blocked, code, message, location)
    }
}

/// The three outcomes the import can produce. Consumers must treat anything
/// other than [`ImportOutcome::Ready`] as not shippable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportOutcome {
    /// Everything converted and the produced manifest passes validation.
    Ready,
    /// Converted, but with warnings or unmapped parts that need a human.
    ManualWork,
    /// Unsupported behavior that affects install, upgrade, or uninstall.
    /// The manifest, if written, is a starting point only and must not be
    /// shipped until the blockers are resolved.
    Blocked,
}

impl ImportOutcome {
    pub fn from_findings(findings: &[Finding]) -> Self {
        if findings
            .iter()
            .any(|finding| finding.severity == Severity::Blocked)
        {
            Self::Blocked
        } else if findings
            .iter()
            .any(|finding| finding.severity == Severity::Manual)
        {
            Self::ManualWork
        } else {
            Self::Ready
        }
    }

    /// Stable process exit code for scripts.
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Ready => 0,
            Self::ManualWork => 6,
            Self::Blocked => 7,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeCounts {
    pub info: usize,
    pub manual: usize,
    pub blocked: usize,
}

impl From<&[Finding]> for OutcomeCounts {
    fn from(findings: &[Finding]) -> Self {
        let mut counts = Self::default();
        for finding in findings {
            match finding.severity {
                Severity::Info => counts.info += 1,
                Severity::Manual => counts.manual += 1,
                Severity::Blocked => counts.blocked += 1,
            }
        }
        counts
    }
}

/// What the importer managed to convert.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvertedSummary {
    pub files: usize,
    pub shortcuts: usize,
    pub components: usize,
    pub registry: usize,
    pub environment: usize,
    pub associations: usize,
    pub finish_actions: usize,
    pub services: usize,
}

/// Identity recovered from the project (best effort). Never guessed: fields
/// that could not be read from the project are omitted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveredIdentity {
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// The `AppId` GUID, kept for the migration report only; AppWrap packages
    /// do not carry it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_id_hint: Option<String>,
}

/// Observed InstallForge project data; none of these files was opened.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallForgeReview {
    pub format_version: String,
    pub compiler_version: Option<String>,
    pub default_install_path: Option<String>,
    pub allow_path_edit: Option<bool>,
    pub files: Vec<SourceFileReference>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceFileReference {
    pub path: String,
    pub directory: bool,
    pub line: usize,
}

/// NSIS script declarations, not evaluated install behavior.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NsisReview {
    pub declared_install_dir: Option<String>,
    pub declared_out_file: Option<String>,
    pub requested_execution_level: Option<String>,
    pub files: Vec<NsisFileReference>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NsisFileReference {
    pub path: String,
    /// The adjacent setting before this reference, not an evaluated destination.
    pub preceding_out_path: Option<String>,
    pub line: usize,
}

/// One WiX source document's declarations, before preprocessor and linker work.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WixReview {
    pub declared_package_id: Option<String>,
    pub declared_scope: Option<String>,
    pub declared_upgrade_code: Option<String>,
    pub directories: Vec<WixDirectory>,
    pub features: Vec<WixFeature>,
    pub files: Vec<WixFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WixDirectory {
    pub id: String,
    pub name: Option<String>,
    pub parent_id: Option<String>,
    pub kind: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WixFeature {
    pub id: String,
    pub title: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WixFile {
    pub source: String,
    pub name: Option<String>,
    /// An authored directory ID, not a path resolved by Windows Installer.
    pub directory_id: Option<String>,
    pub line: usize,
}

/// Declarations in one Advanced Installer document, not evaluated MSI data.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AdvancedInstallerReview {
    pub format_version: String,
    pub declared_module: String,
    pub declared_upgrade_code: Option<String>,
    pub directories: Vec<AdvancedInstallerDirectory>,
    pub files: Vec<AdvancedInstallerFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdvancedInstallerDirectory {
    pub id: String,
    pub default_dir: Option<String>,
    pub parent_id: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdvancedInstallerFile {
    pub id: String,
    pub source: String,
    pub declared_name: Option<String>,
    /// Authored MSI component ID, not a resolved installation destination.
    pub component_id: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportReport {
    pub schema_version: u32,
    pub tool: String,
    /// Project file that was read (project-relative paths inside findings are
    /// relative to this file's directory).
    pub source: String,
    pub outcome: ImportOutcome,
    pub counts: OutcomeCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<RecoveredIdentity>,
    pub converted: ConvertedSummary,
    /// True when the produced manifest text passed AppWrap validation.
    pub manifest_valid: bool,
    /// TOML text of the produced manifest. Present only when a manifest was
    /// requested and produced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installforge_review: Option<InstallForgeReview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nsis_review: Option<NsisReview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wix_review: Option<WixReview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advanced_installer_review: Option<AdvancedInstallerReview>,
    pub findings: Vec<Finding>,
}

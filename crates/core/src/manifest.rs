use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Component as PathComponent, Path, PathBuf};

use crate::condition::{Architecture, Condition, EvaluationContext, RegistryHive};
use crate::{Error, Result, Version};

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

fn true_default() -> bool {
    true
}

fn default_condition() -> Condition {
    Condition::Always(true)
}

fn default_compression() -> CompressionAlgorithm {
    CompressionAlgorithm::Zstd
}

fn default_scope() -> InstallScope {
    InstallScope::PerUser
}

fn default_theme_mode() -> ThemeMode {
    ThemeMode::System
}

fn default_theme() -> String {
    "nord".into()
}

fn default_dir() -> String {
    "{localappdata}\\Programs\\{app.id}".into()
}

fn default_chunk_size() -> u32 {
    1024 * 1024
}

/// `[migration.crimson_install]` — opt-in declaration that this package
/// is the same application as an installation produced by CrimsonInstall.
/// When declared, the installer verifies the CrimsonInstall footprint
/// (uninstall registry entry + install.json + on-disk layout) and, only
/// if every identity check passes, adopts it in place instead of
/// installing a duplicate copy. Never used by default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrimsonInstallAdoption {
    /// The `program_name` the CrimsonInstall package was built with; also
    /// the Apps & Features uninstall key and the on-disk folder name.
    pub program_name: String,
    /// The main executable file name, verified against install.json and
    /// the install directory before adoption.
    pub exe_name: String,
    /// Optional publisher check; must match install.json and a non-empty
    /// registered `Publisher` when set.
    #[serde(default)]
    pub publisher: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MigrationSection {
    #[serde(default)]
    pub crimson_install: Option<CrimsonInstallAdoption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageManifest {
    pub schema_version: u32,
    pub package: PackageInfo,
    #[serde(default)]
    pub install: InstallOptions,
    #[serde(default)]
    pub compression: CompressionOptions,
    #[serde(default)]
    pub theme: ThemeOptions,
    #[serde(default)]
    pub branding: BrandingOptions,
    #[serde(default)]
    pub update: UpdateOptions,
    #[serde(default)]
    pub security: SecurityOptions,
    #[serde(default)]
    pub telemetry: TelemetryOptions,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub files: Vec<PackageFile>,
    #[serde(default)]
    pub prerequisites: Vec<Prerequisite>,
    #[serde(default)]
    pub registry: Vec<RegistryEntry>,
    #[serde(default)]
    pub associations: Vec<FileAssociation>,
    #[serde(default)]
    pub environment: Vec<EnvironmentVariable>,
    #[serde(default)]
    pub services: Vec<ServiceDefinition>,
    #[serde(default)]
    pub firewall: Vec<FirewallRule>,
    #[serde(default)]
    pub actions: Vec<CustomAction>,
    #[serde(default)]
    pub plugins: Vec<PluginDefinition>,
    #[serde(default)]
    pub finish: Vec<FinishAction>,
    #[serde(default)]
    pub migration: MigrationSection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageInfo {
    pub id: String,
    pub name: String,
    pub version: Version,
    pub publisher: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub copyright: String,
    #[serde(default)]
    pub license: LicenseInfo,
    #[serde(default)]
    pub main_executable: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LicenseInfo {
    pub name: String,
    /// Relative path to a UTF-8 text, Markdown, or HTML license file.
    pub file: Option<PathBuf>,
    #[serde(default = "true_default")]
    pub require_acceptance: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallOptions {
    #[serde(default = "default_scope")]
    pub default_scope: InstallScope,
    #[serde(default = "default_dir")]
    pub default_dir: String,
    #[serde(default = "true_default")]
    pub allow_path_edit: bool,
    #[serde(default)]
    pub allowed_roots: Vec<String>,
    #[serde(default)]
    pub architectures: Vec<Architecture>,
    #[serde(default)]
    pub min_windows: Option<Version>,
    #[serde(default)]
    pub shortcuts: Vec<ShortcutDefinition>,
    /// Signed, one-time current-user shortcut rename; never an arbitrary path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortcut_renames: Vec<ShortcutRename>,
    #[serde(default = "true_default")]
    pub launch_after_install: bool,
    #[serde(default)]
    pub finish: Vec<FinishAction>,
    #[serde(default)]
    pub webview2: Option<WebView2Options>,
    #[serde(default)]
    pub keep_previous_versions: u8,
    /// Top-level user directories the native uninstaller must not traverse.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retain_on_uninstall: Vec<String>,
    /// Explicit app contract for an existing main window that saves/exits on
    /// WM_CLOSE even when hidden. Used only for verified automatic upgrades.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_close_window_class: Option<String>,
    /// A single signed application flag that starts the main window hidden.
    /// Used only when an admitted automatic upgrade finds that exact root hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_hidden_restart_flag: Option<String>,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            default_scope: default_scope(),
            default_dir: default_dir(),
            allow_path_edit: true,
            allowed_roots: Vec::new(),
            architectures: Vec::new(),
            min_windows: None,
            shortcuts: Vec::new(),
            shortcut_renames: Vec::new(),
            launch_after_install: true,
            finish: Vec::new(),
            webview2: None,
            keep_previous_versions: 3,
            retain_on_uninstall: Vec::new(),
            upgrade_close_window_class: None,
            upgrade_hidden_restart_flag: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallScope {
    PerUser,
    PerMachine,
}

impl InstallScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::PerUser => "per-user",
            Self::PerMachine => "per-machine",
        }
    }

    /// Parses the scope label written into installation receipts.
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "per-user" => Some(Self::PerUser),
            "per-machine" => Some(Self::PerMachine),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressionAlgorithm {
    None,
    Zstd,
    Lz4,
}

impl CompressionAlgorithm {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Zstd => "zstd",
            Self::Lz4 => "lz4",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressionOptions {
    #[serde(default = "default_compression")]
    pub algorithm: CompressionAlgorithm,
    #[serde(default = "default_chunk_size")]
    pub chunk_size: u32,
    #[serde(default = "default_level")]
    pub level: i32,
    #[serde(default = "true_default")]
    pub parallel: bool,
}

fn default_level() -> i32 {
    9
}

impl Default for CompressionOptions {
    fn default() -> Self {
        Self {
            algorithm: default_compression(),
            chunk_size: default_chunk_size(),
            level: default_level(),
            parallel: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ThemeOptions {
    pub name: String,
    pub mode: ThemeMode,
    pub use_system_accent: bool,
    pub custom_json: Option<String>,
    pub custom_css: Option<String>,
}

impl Default for ThemeOptions {
    fn default() -> Self {
        Self {
            name: default_theme(),
            mode: default_theme_mode(),
            use_system_accent: true,
            custom_json: None,
            custom_css: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BrandingOptions {
    pub banner: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub publisher_url: Option<String>,
    pub support_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct UpdateOptions {
    pub enabled: bool,
    pub local_feed: Option<PathBuf>,
    pub channel: String,
    pub delta: bool,
    pub automatic_check: bool,
    pub installer_self_update: bool,
}

impl Default for UpdateOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            local_feed: None,
            channel: "stable".into(),
            delta: true,
            automatic_check: true,
            installer_self_update: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SecurityOptions {
    pub require_payload_signature: bool,
    pub trusted_public_keys: Vec<String>,
    pub key_id: String,
    pub hardware_binding: Option<HardwareBinding>,
    pub allow_unsigned_plugins: bool,
}

impl Default for SecurityOptions {
    fn default() -> Self {
        Self {
            require_payload_signature: true,
            trusted_public_keys: Vec::new(),
            key_id: "default".into(),
            hardware_binding: None,
            allow_unsigned_plugins: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareBinding {
    /// Hex-encoded 16-byte Argon2 salt.
    pub salt: String,
    #[serde(default)]
    pub require_secret: bool,
    #[serde(default = "default_argon_memory")]
    pub memory_kib: u32,
    #[serde(default = "default_argon_iterations")]
    pub iterations: u32,
}

fn default_argon_memory() -> u32 {
    64 * 1024
}

fn default_argon_iterations() -> u32 {
    3
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TelemetryOptions {
    pub opt_in: bool,
    pub local_only: bool,
    pub crash_reports: bool,
    pub retention_days: u8,
}

impl Default for TelemetryOptions {
    fn default() -> Self {
        Self {
            opt_in: false,
            local_only: true,
            crash_reports: true,
            retention_days: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "true_default")]
    pub default: bool,
    #[serde(default = "true_default")]
    pub required: bool,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub size_hint: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageFile {
    pub source: PathBuf,
    pub destination: String,
    #[serde(default)]
    pub component: Option<String>,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub executable: bool,
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prerequisite {
    pub id: String,
    pub name: String,
    pub kind: PrerequisiteKind,
    #[serde(default = "true_default")]
    pub required: bool,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub component: Option<String>,
    /// Optional offline installer bundled in the package.
    pub bundle: Option<PathBuf>,
    #[serde(default)]
    pub silent_args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PrerequisiteKind {
    DotNetDesktop {
        version: Version,
    },
    DotNetRuntime {
        version: Version,
    },
    VcRedist {
        architecture: Architecture,
        version: Version,
    },
    WebView2,
    Windows {
        version: Version,
    },
    File {
        path: String,
        minimum_version: Option<Version>,
    },
    Registry {
        hive: RegistryHive,
        path: String,
        name: String,
        expected: String,
    },
    Command {
        executable: String,
        arguments: Vec<String>,
        success_exit: i32,
    },
    PowerShell {
        script: PathBuf,
        arguments: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryEntry {
    pub id: String,
    pub hive: RegistryHive,
    pub path: String,
    pub name: String,
    pub value: RegistryValue,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub component: Option<String>,
    #[serde(default = "true_default")]
    pub delete_on_uninstall: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum RegistryValue {
    String(String),
    ExpandString(String),
    DWord(u32),
    QWord(u64),
    Binary(Vec<u8>),
    MultiString(Vec<String>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileAssociation {
    pub extension: String,
    pub prog_id: String,
    pub description: String,
    pub executable: String,
    #[serde(default)]
    pub arguments: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub component: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentVariable {
    pub name: String,
    pub value: String,
    pub scope: EnvironmentScope,
    pub operation: EnvironmentOperation,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub component: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentScope {
    User,
    Machine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentOperation {
    Set,
    Append,
    Prepend,
    Remove,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceDefinition {
    pub name: String,
    pub display_name: String,
    pub executable: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    pub start_type: ServiceStartType,
    #[serde(default = "default_service_account")]
    pub account: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub component: Option<String>,
    #[serde(default = "true_default")]
    pub delete_on_uninstall: bool,
}

fn default_service_account() -> String {
    "LocalSystem".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStartType {
    Automatic,
    Manual,
    Disabled,
    Boot,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirewallRule {
    pub name: String,
    pub program: String,
    pub action: FirewallAction,
    pub direction: FirewallDirection,
    pub protocol: FirewallProtocol,
    #[serde(default)]
    pub local_ports: Vec<String>,
    #[serde(default)]
    pub remote_addresses: Vec<String>,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub component: Option<String>,
    #[serde(default = "true_default")]
    pub delete_on_uninstall: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallAction {
    Allow,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallDirection {
    Inbound,
    Outbound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallProtocol {
    Tcp,
    Udp,
    Any,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomAction {
    pub id: String,
    pub name: String,
    pub kind: CustomActionKind,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default)]
    pub component: Option<String>,
    #[serde(default)]
    pub run_as: ActionRunAs,
    #[serde(default)]
    pub phase: ActionPhase,
    #[serde(default = "true_default")]
    pub require_approval: bool,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    pub rollback: Option<RollbackAction>,
}

fn default_timeout() -> u64 {
    300
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionPhase {
    #[default]
    Install,
    Uninstall,
    Both,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionRunAs {
    #[default]
    Invoker,
    Elevated,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CustomActionKind {
    PowerShell {
        script: PathBuf,
        arguments: Vec<String>,
    },
    Executable {
        path: PathBuf,
        arguments: Vec<String>,
        working_dir: Option<PathBuf>,
    },
    Plugin {
        plugin: String,
        action: String,
        arguments: serde_json::Value,
    },
    Delay {
        milliseconds: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RollbackAction {
    PowerShell {
        script: PathBuf,
        arguments: Vec<String>,
    },
    Executable {
        path: PathBuf,
        arguments: Vec<String>,
    },
    Plugin {
        plugin: String,
        action: String,
        arguments: serde_json::Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginDefinition {
    pub id: String,
    pub name: String,
    /// Relative path to a Windows x64 DLL implementing the AppWrap C ABI.
    pub path: PathBuf,
    pub sha256: String,
    pub abi_version: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default = "true_default")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutDefinition {
    pub name: String,
    pub target: String,
    pub location: ShortcutLocation,
    #[serde(default)]
    pub arguments: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default = "default_condition")]
    pub condition: Condition,
    #[serde(default = "true_default")]
    pub default_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutLocation {
    Desktop,
    StartMenu,
    Startup,
}

/// An explicit same-folder alias for a previously signed shortcut definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutRename {
    pub location: ShortcutLocation,
    pub previous_name: String,
    pub name: String,
}

/// Guarded shortcut commands must not depend on version/architecture tokens.
pub fn is_static_guarded_shortcut(shortcut: &ShortcutDefinition) -> bool {
    let stable_target = |v: &str| {
        v.strip_prefix("{app}/")
            .is_some_and(|tail| !tail.is_empty() && !tail.contains(['{', '}']))
    };
    let stable_optional = |v: &Option<String>| {
        v.as_deref()
            .is_none_or(|s| s == "{app}" || stable_target(s))
    };
    stable_target(&shortcut.target)
        && stable_optional(&shortcut.working_dir)
        && stable_optional(&shortcut.icon)
}

impl ShortcutRename {
    pub fn previous_key(&self) -> String {
        format!("{}:{}", self.location.choice_prefix(), self.previous_name)
    }
    pub fn key(&self) -> String {
        format!("{}:{}", self.location.choice_prefix(), self.name)
    }
}

impl ShortcutLocation {
    fn choice_prefix(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::StartMenu => "start_menu",
            Self::Startup => "startup",
        }
    }
}

impl ShortcutDefinition {
    /// Two shortcuts may share a name but live in different Windows folders.
    pub fn choice_key(&self) -> String {
        format!("{}:{}", self.location.choice_prefix(), self.name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FinishAction {
    Run {
        target: String,
        arguments: Vec<String>,
        description: String,
    },
    OpenUrl {
        url: String,
        description: String,
    },
    OpenFolder {
        path: String,
        description: String,
    },
    Rollback {
        description: String,
    },
    Custom {
        action: String,
        description: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebView2Options {
    pub required: bool,
    /// Relative path to an offline WebView2 Evergreen Standalone Installer.
    pub bundle: Option<PathBuf>,
    #[serde(default)]
    pub fixed_runtime: Option<PathBuf>,
    #[serde(default = "true_default")]
    pub allow_install_bundle: bool,
}

impl PackageManifest {
    pub fn parse(text: &str, format: ManifestFormat) -> Result<Self> {
        let manifest = match format {
            ManifestFormat::Json => serde_json::from_str::<Self>(text)?,
            ManifestFormat::Toml => toml::from_str::<Self>(text)?,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(Error::from)
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(Error::Validation(format!(
                "schema_version must be {MANIFEST_SCHEMA_VERSION}, found {}",
                self.schema_version
            )));
        }
        validate_id(&self.package.id, "package.id")?;
        validate_text(&self.package.name, "package.name", 1, 120)?;
        validate_text(&self.package.publisher, "package.publisher", 1, 120)?;
        if self.package.description.len() > 4096 || self.package.copyright.len() > 512 {
            return Err(Error::Validation(
                "package description or copyright is too long".into(),
            ));
        }
        if let Some(url) = non_empty(&self.package.homepage) {
            validate_url(url, "package.homepage")?;
        }
        if self.components.is_empty() && !self.files.is_empty() {
            return Err(Error::Validation(
                "files require at least one component".into(),
            ));
        }
        let component_ids = unique_ids(self.components.iter().map(|c| c.id.as_str()), "component")?;
        for component in &self.components {
            validate_id(&component.id, "component.id")?;
            validate_text(&component.name, "component.name", 1, 120)?;
            for dependency in &component.depends_on {
                if !component_ids.contains(dependency.as_str()) {
                    return Err(Error::Validation(format!(
                        "component '{}' depends on unknown component '{dependency}'",
                        component.id
                    )));
                }
            }
        }
        if let Some(class) = self.install.upgrade_close_window_class.as_deref() {
            if class.is_empty()
                || class.len() > 128
                || !class
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
                || self.install.default_scope != InstallScope::PerUser
                || !self.security.require_payload_signature
                || self
                    .package
                    .main_executable
                    .as_deref()
                    .is_none_or(str::is_empty)
            {
                return Err(Error::Validation("upgrade_close_window_class requires one literal ASCII window class, per-user default scope, a signed payload and a declared main executable".into()));
            }
        }
        if let Some(flag) = self.install.upgrade_hidden_restart_flag.as_deref() {
            let valid = flag.strip_prefix("--").is_some_and(|name| {
                !name.is_empty()
                    && name.len() <= 62
                    && name.as_bytes()[0].is_ascii_alphabetic()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            });
            if !valid || self.install.upgrade_close_window_class.is_none() {
                return Err(Error::Validation("upgrade_hidden_restart_flag requires an explicit upgrade_close_window_class and one literal --flag (ASCII letters, digits, '-' or '_')".into()));
            }
        }
        let retained = validate_retained_directories(&self.install.retain_on_uninstall)?;
        let mut destinations = BTreeSet::new();
        for file in &self.files {
            validate_relative(&file.source, "file.source")?;
            validate_destination(&file.destination)?;
            if !retained.is_empty() {
                let normalized = file.destination.replace('\\', "/");
                let local = normalized
                    .strip_prefix("{app}/")
                    .or_else(|| (!normalized.starts_with('{')).then_some(normalized.as_str()));
                if local.is_some_and(|path| {
                    retained.contains(&path.split('/').next().unwrap_or("").to_ascii_lowercase())
                }) {
                    return Err(Error::Validation(
                        "a package file overlaps a retained user directory".into(),
                    ));
                }
            }
            if let Some(component) = &file.component {
                if !component_ids.contains(component.as_str()) {
                    return Err(Error::Validation(format!(
                        "file references unknown component '{component}'"
                    )));
                }
            }
            if !destinations.insert(file.destination.to_ascii_lowercase()) {
                return Err(Error::Validation(format!(
                    "duplicate file destination '{}'",
                    file.destination
                )));
            }
            if let Some(hash) = &file.sha256 {
                validate_sha256(hash)?;
            }
        }
        let prerequisite_ids = unique_ids(
            self.prerequisites.iter().map(|p| p.id.as_str()),
            "prerequisite",
        )?;
        for prerequisite in &self.prerequisites {
            validate_id(&prerequisite.id, "prerequisite.id")?;
            validate_text(&prerequisite.name, "prerequisite.name", 1, 120)?;
            if let Some(component) = &prerequisite.component {
                if !component_ids.contains(component.as_str()) {
                    return Err(Error::Validation(format!(
                        "prerequisite references unknown component '{component}'"
                    )));
                }
            }
            if let Some(bundle) = &prerequisite.bundle {
                validate_relative(bundle, "prerequisite.bundle")?;
            }
            if let PrerequisiteKind::PowerShell { script, .. } = &prerequisite.kind {
                validate_relative(script, "prerequisite PowerShell script")?;
            }
        }
        let registry_ids = unique_ids(self.registry.iter().map(|r| r.id.as_str()), "registry")?;
        for registry in &self.registry {
            validate_id(&registry.id, "registry.id")?;
            validate_text(&registry.path, "registry.path", 1, 1024)?;
            validate_text(&registry.name, "registry.name", 1, 255)?;
        }
        let association_ids = unique_ids(
            self.associations.iter().map(|a| a.prog_id.as_str()),
            "association",
        )?;
        for association in &self.associations {
            validate_id(&association.prog_id, "association.prog_id")?;
            if !association.extension.starts_with('.') || association.extension.len() < 2 {
                return Err(Error::Validation(
                    "file association extension must begin with '.'".into(),
                ));
            }
        }
        for env in &self.environment {
            validate_text(&env.name, "environment.name", 1, 255)?;
            if env.name.contains(['=', ';']) || env.name.starts_with(char::is_whitespace) {
                return Err(Error::Validation(
                    "invalid environment variable name".into(),
                ));
            }
        }
        let service_names = unique_ids(self.services.iter().map(|s| s.name.as_str()), "service")?;
        for service in &self.services {
            validate_id(&service.name, "service.name")?;
            validate_text(&service.display_name, "service.display_name", 1, 256)?;
        }
        let firewall_names = unique_ids(
            self.firewall.iter().map(|r| r.name.as_str()),
            "firewall rule",
        )?;
        for rule in &self.firewall {
            validate_text(&rule.name, "firewall rule.name", 1, 240)?;
            validate_relative(Path::new(&rule.program), "firewall rule.program")?;
        }
        let action_ids = unique_ids(self.actions.iter().map(|a| a.id.as_str()), "action")?;
        for action in &self.actions {
            validate_id(&action.id, "action.id")?;
            validate_text(&action.name, "action.name", 1, 160)?;
            match &action.kind {
                CustomActionKind::PowerShell { script, .. } => {
                    validate_relative(script, "PowerShell script")?
                }
                CustomActionKind::Executable {
                    path, working_dir, ..
                } => {
                    validate_relative(path, "action executable")?;
                    if let Some(directory) = working_dir {
                        validate_relative(directory, "action working directory")?;
                    }
                }
                CustomActionKind::Plugin { plugin, .. } => {
                    if !self
                        .plugins
                        .iter()
                        .any(|definition| definition.id == *plugin)
                    {
                        return Err(Error::Validation(format!(
                            "action references unknown plugin '{plugin}'"
                        )));
                    }
                }
                CustomActionKind::Delay { .. } => {}
            }
            if let Some(rollback) = &action.rollback {
                match rollback {
                    RollbackAction::PowerShell { script, .. } => {
                        validate_relative(script, "rollback PowerShell script")?
                    }
                    RollbackAction::Executable { path, .. } => {
                        validate_relative(path, "rollback executable")?
                    }
                    RollbackAction::Plugin { plugin, .. } => {
                        if !self
                            .plugins
                            .iter()
                            .any(|definition| definition.id == *plugin)
                        {
                            return Err(Error::Validation(format!(
                                "rollback references unknown plugin '{plugin}'"
                            )));
                        }
                    }
                }
            }
        }
        validate_finish_actions(&self.finish, &action_ids, "finish")?;
        validate_finish_actions(&self.install.finish, &action_ids, "install.finish")?;
        validate_migration(&self.migration)?;
        let plugin_ids = unique_ids(self.plugins.iter().map(|p| p.id.as_str()), "plugin")?;
        for plugin in &self.plugins {
            validate_id(&plugin.id, "plugin.id")?;
            validate_relative(&plugin.path, "plugin.path")?;
            validate_sha256(&plugin.sha256)?;
            if plugin.abi_version != appwrap_plugin_abi_version() {
                return Err(Error::Validation(format!(
                    "plugin '{}' uses ABI {}, expected {}",
                    plugin.id,
                    plugin.abi_version,
                    appwrap_plugin_abi_version()
                )));
            }
        }
        for shortcut in &self.install.shortcuts {
            validate_text(&shortcut.name, "shortcut.name", 1, 160)?;
            validate_relative(Path::new(&shortcut.target), "shortcut.target")?;
        }
        if !self.install.shortcut_renames.is_empty() {
            // Narrow first contract: one literal Desktop/Start Menu rename,
            // signed per-user only. Empty field stays byte-compatible.
            if self.install.shortcut_renames.len() != 1
                || self.install.default_scope != InstallScope::PerUser
                || !self.security.require_payload_signature
            {
                return Err(Error::Validation(
                    "shortcut rename requires one signed current-user alias".into(),
                ));
            }
            let alias = &self.install.shortcut_renames[0];
            let valid_leaf = |name: &str| {
                !name.is_empty()
                    && name.len() <= 120
                    && !name.ends_with([' ', '.'])
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                    && !matches!(
                        name.to_ascii_uppercase().as_str(),
                        "CON"
                            | "PRN"
                            | "AUX"
                            | "NUL"
                            | "COM0"
                            | "COM1"
                            | "COM2"
                            | "COM3"
                            | "COM4"
                            | "COM5"
                            | "COM6"
                            | "COM7"
                            | "COM8"
                            | "COM9"
                            | "LPT0"
                            | "LPT1"
                            | "LPT2"
                            | "LPT3"
                            | "LPT4"
                            | "LPT5"
                            | "LPT6"
                            | "LPT7"
                            | "LPT8"
                            | "LPT9"
                    )
            };
            if alias.location == ShortcutLocation::Startup
                || !valid_leaf(&alias.name)
                || !valid_leaf(&alias.previous_name)
                || alias.name.eq_ignore_ascii_case(&alias.previous_name)
                || self.install.shortcuts.iter().any(|s| {
                    s.location == alias.location
                        && s.name.eq_ignore_ascii_case(&alias.previous_name)
                })
            {
                return Err(Error::Validation("shortcut rename requires distinct literal names in the same Desktop or Start Menu folder".into()));
            }
            let matching = self
                .install
                .shortcuts
                .iter()
                .filter(|s| {
                    s.location == alias.location && s.name.eq_ignore_ascii_case(&alias.name)
                })
                .collect::<Vec<_>>();
            if matching.len() != 1
                || matching[0].name != alias.name
                || matching[0].condition != Condition::Always(true)
                || !is_static_guarded_shortcut(matching[0])
            {
                return Err(Error::Validation(
                    "shortcut rename must identify one unconditional static incoming shortcut"
                        .into(),
                ));
            }
        }
        if let Some(binding) = &self.security.hardware_binding {
            let salt = hex::decode(&binding.salt)
                .map_err(|_| Error::Validation("hardware salt must be hex".into()))?;
            if salt.len() != 16 {
                return Err(Error::Validation(
                    "hardware salt must decode to 16 bytes".into(),
                ));
            }
            if !(16 * 1024..=1024 * 1024).contains(&binding.memory_kib)
                || !(1..=20).contains(&binding.iterations)
            {
                return Err(Error::Validation(
                    "hardware KDF parameters are outside safe bounds".into(),
                ));
            }
        }
        for key in &self.security.trusted_public_keys {
            validate_public_key(key)?;
        }
        if self.compression.chunk_size < 64 * 1024 || self.compression.chunk_size > 16 * 1024 * 1024
        {
            return Err(Error::Validation(
                "compression chunk_size must be between 64 KiB and 16 MiB".into(),
            ));
        }
        if !(-5..=22).contains(&self.compression.level) {
            return Err(Error::Validation(
                "compression level must be between -5 and 22".into(),
            ));
        }
        let _ = (
            prerequisite_ids,
            registry_ids,
            association_ids,
            service_names,
            firewall_names,
            action_ids,
            plugin_ids,
        );
        Ok(())
    }

    pub fn selected_components(&self, context: &EvaluationContext) -> Result<BTreeSet<String>> {
        let mut selected = BTreeSet::new();
        for component in &self.components {
            if component.required || (component.default && component.condition.evaluate(context)) {
                selected.insert(component.id.clone());
            }
        }
        loop {
            let mut changed = false;
            for component in &self.components {
                if selected.contains(&component.id)
                    && component.depends_on.iter().all(|id| selected.contains(id))
                {
                    continue;
                }
                if selected.contains(&component.id) {
                    for dependency in &component.depends_on {
                        changed |= selected.insert(dependency.clone());
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for component in &self.components {
            if selected.contains(&component.id) && !component.condition.evaluate(context) {
                return Err(Error::Validation(format!(
                    "required component '{}' is not compatible with this system: {}",
                    component.id,
                    component.condition.describe()
                )));
            }
        }
        Ok(selected)
    }

    pub fn file_is_selected(
        &self,
        file: &PackageFile,
        components: &BTreeSet<String>,
        context: &EvaluationContext,
    ) -> bool {
        file.condition.evaluate(context)
            && file
                .component
                .as_ref()
                .map(|id| components.contains(id))
                .unwrap_or(true)
    }

    pub fn virtual_files(
        &self,
        components: &BTreeSet<String>,
        context: &EvaluationContext,
    ) -> Vec<(String, String, u64)> {
        self.files
            .iter()
            .filter(|file| self.file_is_selected(file, components, context))
            .map(|file| {
                let destination = file
                    .destination
                    .replace("{app}", "{install.root}")
                    .replace('\\', "/");
                (
                    file.source.to_string_lossy().into_owned(),
                    destination,
                    file.size.unwrap_or(0),
                )
            })
            .collect()
    }

    pub fn all_relative_assets(&self) -> Vec<PathBuf> {
        let mut assets = Vec::new();
        if let Some(file) = &self.package.license.file {
            assets.push(file.clone());
        }
        for path in [
            &self.branding.banner,
            &self.branding.icon,
            &self.branding.logo,
        ]
        .into_iter()
        .flatten()
        {
            assets.push(path.clone());
        }
        for prerequisite in &self.prerequisites {
            if let Some(bundle) = &prerequisite.bundle {
                assets.push(bundle.clone());
            }
            if let PrerequisiteKind::PowerShell { script, .. } = &prerequisite.kind {
                assets.push(script.clone());
            }
        }
        for action in &self.actions {
            match &action.kind {
                CustomActionKind::PowerShell { script, .. } => assets.push(script.clone()),
                CustomActionKind::Executable { path, .. } => assets.push(path.clone()),
                CustomActionKind::Plugin { .. } | CustomActionKind::Delay { .. } => {}
            }
            if let Some(rollback) = &action.rollback {
                match rollback {
                    RollbackAction::PowerShell { script, .. } => assets.push(script.clone()),
                    RollbackAction::Executable { path, .. } => assets.push(path.clone()),
                    RollbackAction::Plugin { .. } => {}
                }
            }
        }
        for plugin in &self.plugins {
            assets.push(plugin.path.clone());
        }
        if let Some(webview2) = &self.install.webview2 {
            if let Some(bundle) = &webview2.bundle {
                assets.push(bundle.clone());
            }
            if let Some(runtime) = &webview2.fixed_runtime {
                assets.push(runtime.clone());
            }
        }
        assets
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestFormat {
    Json,
    Toml,
}

impl ManifestFormat {
    pub fn from_path(path: impl AsRef<Path>) -> Self {
        if path
            .as_ref()
            .extension()
            .and_then(|v| v.to_str())
            .map(|v| v.eq_ignore_ascii_case("toml"))
            .unwrap_or(false)
        {
            Self::Toml
        } else {
            Self::Json
        }
    }
}

pub const fn appwrap_plugin_abi_version() -> u32 {
    1
}

fn validate_migration(migration: &MigrationSection) -> Result<()> {
    let Some(adoption) = &migration.crimson_install else {
        return Ok(());
    };
    validate_text(
        &adoption.program_name,
        "migration.crimson_install.program_name",
        1,
        120,
    )?;
    if adoption.program_name.contains('\\') || adoption.program_name.contains('/') {
        return Err(Error::Validation(
            "migration.crimson_install.program_name must be a registry-safe folder name".into(),
        ));
    }
    validate_relative(
        Path::new(&adoption.exe_name),
        "migration.crimson_install.exe_name",
    )?;
    if let Some(publisher) = &adoption.publisher {
        validate_text(publisher, "migration.crimson_install.publisher", 1, 120)?;
    }
    Ok(())
}

fn validate_finish_actions(
    actions: &[FinishAction],
    action_ids: &BTreeSet<&str>,
    label: &str,
) -> Result<()> {
    for action in actions {
        match action {
            FinishAction::Run {
                target,
                arguments,
                description,
            } => {
                validate_finish_run_target(target, &format!("{label} run.target"))?;
                for argument in arguments {
                    if argument.len() > 1024 || argument.chars().any(char::is_control) {
                        return Err(Error::Validation(format!(
                            "{label} run.arguments entries must be at most 1024 printable characters"
                        )));
                    }
                }
                validate_text(description, &format!("{label} run.description"), 1, 200)?;
            }
            FinishAction::OpenUrl { url, description } => {
                validate_finish_url(url, &format!("{label} open_url.url"))?;
                validate_text(
                    description,
                    &format!("{label} open_url.description"),
                    1,
                    200,
                )?;
            }
            FinishAction::OpenFolder { path, description } => {
                validate_finish_folder(path, &format!("{label} open_folder.path"))?;
                validate_text(
                    description,
                    &format!("{label} open_folder.description"),
                    1,
                    200,
                )?;
            }
            FinishAction::Rollback { description } => {
                validate_text(
                    description,
                    &format!("{label} rollback.description"),
                    1,
                    200,
                )?;
            }
            FinishAction::Custom {
                action,
                description,
            } => {
                if !action_ids.contains(action.as_str()) {
                    return Err(Error::Validation(format!(
                        "{label} references unknown action '{action}'"
                    )));
                }
                validate_text(description, &format!("{label} custom.description"), 1, 200)?;
            }
        }
    }
    Ok(())
}

fn unique_ids<'a>(values: impl Iterator<Item = &'a str>, label: &str) -> Result<BTreeSet<&'a str>> {
    let mut result = BTreeSet::new();
    for value in values {
        if !result.insert(value) {
            return Err(Error::Validation(format!("duplicate {label} id '{value}'")));
        }
    }
    Ok(result)
}

fn non_empty(value: &str) -> Option<&str> {
    (!value.trim().is_empty()).then_some(value)
}

fn validate_id(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 80
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        || !value.bytes().next().unwrap().is_ascii_alphanumeric()
    {
        return Err(Error::Validation(format!(
            "{label} must be a safe identifier"
        )));
    }
    Ok(())
}

fn validate_text(value: &str, label: &str, min: usize, max: usize) -> Result<()> {
    if value.trim().len() < min || value.len() > max || value.chars().any(char::is_control) {
        return Err(Error::Validation(format!(
            "{label} must contain {min}–{max} printable characters"
        )));
    }
    Ok(())
}

fn validate_url(value: &str, label: &str) -> Result<()> {
    let url = url::Url::parse(value)
        .map_err(|_| Error::Validation(format!("{label} must be an absolute URL")))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
    {
        return Err(Error::Validation(format!(
            "{label} must be an http(s) URL without credentials"
        )));
    }
    Ok(())
}

fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Validation(
            "SHA-256 must be 64 hexadecimal characters".into(),
        ));
    }
    Ok(())
}

const FINISH_TARGET_TOKENS: [&str; 4] =
    ["{app}", "{localappdata}", "{programdata}", "{programfiles}"];

fn normalized_token_path(value: &str, label: &str) -> Result<String> {
    let normalized = value.replace('\\', "/");
    if normalized.is_empty()
        || normalized.len() > 1024
        || normalized.chars().any(char::is_control)
        || normalized.contains(':')
    {
        return Err(Error::Validation(format!(
            "{label} must be at most 1024 printable characters without drive letters or ADS"
        )));
    }
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Error::Validation(format!(
                "{label} must not contain empty, '.', or '..' path segments"
            )));
        }
    }
    Ok(normalized)
}

/// Splits a token-rooted or relative finish-action path into its root token
/// (if any) and the remaining relative remainder. Absolute paths, UNC paths,
/// device paths, and `..` traversal are rejected.
fn split_token_path<'a>(
    normalized: &'a str,
    label: &str,
) -> Result<(Option<&'static str>, &'a str)> {
    for token in FINISH_TARGET_TOKENS {
        if normalized == token {
            return Ok((Some(token), ""));
        }
        if let Some(rest) = normalized.strip_prefix(token) {
            if !rest.starts_with('/') {
                return Err(Error::Validation(format!(
                    "{label} has '{token}' without a following path separator"
                )));
            }
            return Ok((Some(token), rest.trim_start_matches('/')));
        }
    }
    if normalized.contains('{') {
        return Err(Error::Validation(format!(
            "{label} contains an unknown token"
        )));
    }
    if normalized.starts_with('/') || normalized.starts_with("//") {
        return Err(Error::Validation(format!(
            "{label} must not be an absolute or UNC path"
        )));
    }
    Ok((None, normalized))
}

/// Validates the `target` of a finish-action `run` entry: it must be a
/// relative path or a known token-rooted path that stays inside the
/// installation or a well-known per-user/per-machine root.
pub fn validate_finish_run_target(target: &str, label: &str) -> Result<()> {
    let normalized = normalized_token_path(target, label)?;
    let (token, rest) = split_token_path(&normalized, label)?;
    if token.is_some() && rest.is_empty() {
        return Err(Error::Validation(format!(
            "{label} must name a file below the token root"
        )));
    }
    if !rest.is_empty() {
        validate_relative(Path::new(rest), label)?;
    }
    Ok(())
}

/// Validates the `path` of a finish-action `open_folder` entry. The folder
/// may be the installation root itself or a token-rooted/relative location.
pub fn validate_finish_folder(path: &str, label: &str) -> Result<()> {
    let normalized = normalized_token_path(path, label)?;
    let (token, rest) = split_token_path(&normalized, label)?;
    if token.is_some() && rest.is_empty() {
        return Ok(());
    }
    if !rest.is_empty() {
        validate_relative(Path::new(rest), label)?;
    }
    Ok(())
}

/// Validates the `url` of a finish-action `open_url` entry. Only http(s)
/// URLs without embedded credentials are allowed.
pub fn validate_finish_url(url: &str, label: &str) -> Result<()> {
    if url.len() > 2048 {
        return Err(Error::Validation(format!(
            "{label} must be at most 2048 characters"
        )));
    }
    validate_url(url, label)
}

pub fn validate_public_key(value: &str) -> Result<()> {
    let bytes =
        hex::decode(value).map_err(|_| Error::Validation("public key must be hex".into()))?;
    if bytes.len() != 32 {
        return Err(Error::Validation(
            "Ed25519 public key must be 32 bytes".into(),
        ));
    }
    Ok(())
}

fn validate_relative(value: impl AsRef<Path>, label: &str) -> Result<()> {
    let value = value.as_ref();
    if value.as_os_str().is_empty()
        || value.is_absolute()
        || value.components().any(|component| {
            matches!(
                component,
                PathComponent::ParentDir | PathComponent::RootDir | PathComponent::Prefix(_)
            )
        })
    {
        return Err(Error::Validation(format!(
            "{label} must be a normalized relative path without '..'"
        )));
    }
    let normal = value.to_string_lossy().replace('\\', "/");
    if normal
        .split('/')
        .any(|part| part.is_empty() || part == "." || part.contains(':'))
    {
        return Err(Error::Validation(format!(
            "{label} contains an invalid path segment"
        )));
    }
    Ok(())
}

fn validate_retained_directories(values: &[String]) -> Result<BTreeSet<String>> {
    if values.len() > 16 {
        return Err(Error::Validation(
            "retain_on_uninstall allows at most 16 directories".into(),
        ));
    }
    let mut result = BTreeSet::new();
    for value in values {
        let lower = value.to_ascii_lowercase();
        let device = matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
            || (lower.len() == 4
                && (lower.starts_with("com") || lower.starts_with("lpt"))
                && lower.as_bytes()[3].is_ascii_digit());
        if value.is_empty()
            || value.len() > 48
            || device
            || !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            || !result.insert(lower)
        {
            return Err(Error::Validation(
                "retain_on_uninstall needs unique plain top-level directory names".into(),
            ));
        }
    }
    Ok(result)
}

fn validate_destination(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 1024
        || value.chars().any(char::is_control)
        || value.contains("..")
        || value.contains('{')
            && !value.starts_with("{app}")
            && !value.starts_with("{localappdata}")
            && !value.starts_with("{programdata}")
    {
        return Err(Error::Validation("invalid install destination".into()));
    }
    let normalized = value.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == ".." || part.contains(':'))
    {
        return Err(Error::Validation(
            "install destination must be relative and normalized".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn retention_refuses_names_that_are_not_plain_distinct_top_level_dirs() {
        use super::validate_retained_directories;
        assert_eq!(
            validate_retained_directories(&["Data".into()])
                .unwrap()
                .first()
                .unwrap(),
            "data"
        );
        for name in [
            "",
            "..",
            "data/child",
            "data\\child",
            "data:stream",
            "data.",
            "CON",
            "LPT1",
            "data ",
        ] {
            assert!(
                validate_retained_directories(&[name.into()]).is_err(),
                "{name}"
            );
        }
        assert!(validate_retained_directories(&["data".into(), "Data".into()]).is_err());
    }

    use super::*;

    const SAMPLE: &str = r#"
schema_version = 1
[package]
id = "demo"
name = "Demo App"
version = "1.2.3"
publisher = "Example"
[package.license]
name = "MIT"
require_acceptance = true
[[components]]
id = "core"
name = "Core"
[[files]]
source = "bin/Demo.exe"
destination = "{app}/Demo.exe"
component = "core"
"#;

    #[test]
    fn parses_and_validates_toml() {
        let manifest = PackageManifest::parse(SAMPLE, ManifestFormat::Toml).unwrap();
        assert_eq!(manifest.package.id, "demo");
        assert_eq!(manifest.components.len(), 1);
        assert!(PackageManifest::parse(&manifest.to_json().unwrap(), ManifestFormat::Json).is_ok());
    }

    #[test]
    fn hidden_upgrade_window_contract_is_explicit_and_narrow() {
        let mut manifest = PackageManifest::parse(SAMPLE, ManifestFormat::Toml).unwrap();
        assert!(manifest.install.upgrade_close_window_class.is_none());
        assert!(!manifest
            .to_json()
            .unwrap()
            .contains("upgrade_close_window_class"));
        manifest.install.upgrade_close_window_class = Some("TrayPadWindow".into());
        assert!(manifest.validate().is_err(), "missing main executable");
        manifest.package.main_executable = Some("Demo.exe".into());
        assert!(manifest.validate().is_ok());
        let encoded = manifest.to_json().unwrap();
        assert_eq!(
            PackageManifest::parse(&encoded, ManifestFormat::Json)
                .unwrap()
                .install
                .upgrade_close_window_class
                .as_deref(),
            Some("TrayPadWindow")
        );
        for name in ["", "*", "Tray Pad", "Tray?", "Tray\nWindow", "Tray/Window"] {
            manifest.install.upgrade_close_window_class = Some(name.into());
            assert!(manifest.validate().is_err(), "{name:?}");
        }
        manifest.install.upgrade_close_window_class = Some("TrayPadWindow".into());
        manifest.install.default_scope = InstallScope::PerMachine;
        assert!(manifest.validate().is_err());
        manifest.install.default_scope = InstallScope::PerUser;
        manifest.security.require_payload_signature = false;
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn hidden_restart_flag_is_explicit_and_one_literal_argument() {
        let mut manifest = PackageManifest::parse(SAMPLE, ManifestFormat::Toml).unwrap();
        assert!(manifest.install.upgrade_hidden_restart_flag.is_none());
        assert!(!manifest
            .to_json()
            .unwrap()
            .contains("upgrade_hidden_restart_flag"));
        manifest.package.main_executable = Some("Demo.exe".into());
        manifest.install.upgrade_hidden_restart_flag = Some("--tray".into());
        assert!(manifest.validate().is_err());
        manifest.install.upgrade_close_window_class = Some("TrayPadWindow".into());
        assert!(manifest.validate().is_ok());
        let decoded =
            PackageManifest::parse(&manifest.to_json().unwrap(), ManifestFormat::Json).unwrap();
        assert_eq!(
            decoded.install.upgrade_hidden_restart_flag.as_deref(),
            Some("--tray")
        );
        for flag in [
            "",
            "--",
            "-tray",
            "--1",
            "--tray --other",
            "--tray=1",
            "--tray\\path",
            "--tray\n",
            "--tray;whoami",
            "--{app}",
        ] {
            manifest.install.upgrade_hidden_restart_flag = Some(flag.into());
            assert!(manifest.validate().is_err(), "{flag:?}");
        }
    }

    #[test]
    fn signed_shortcut_alias_is_narrow_and_keeps_empty_manifest_compatible() {
        let mut m = PackageManifest::parse(SAMPLE, ManifestFormat::Toml).unwrap();
        assert!(!m.to_json().unwrap().contains("shortcut_renames"));
        m.install.default_scope = InstallScope::PerUser;
        m.security.require_payload_signature = true;
        let desktop: ShortcutDefinition = serde_json::from_value(
            serde_json::json!({"name":"TrayPad","target":"{app}/App.exe","location":"desktop"}),
        )
        .unwrap();
        let mut menu = desktop.clone();
        menu.location = ShortcutLocation::StartMenu;
        m.install.shortcuts = vec![desktop.clone(), menu];
        let alias = ShortcutRename {
            location: ShortcutLocation::Desktop,
            previous_name: "TrayPad Desktop".into(),
            name: "TrayPad".into(),
        };
        m.install.shortcut_renames = vec![alias.clone()];
        assert!(m.validate().is_ok());
        let round = PackageManifest::parse(&m.to_json().unwrap(), ManifestFormat::Json).unwrap();
        assert_eq!(round.install.shortcut_renames, vec![alias.clone()]);
        assert_eq!(alias.previous_key(), "desktop:TrayPad Desktop");
        assert_eq!(alias.key(), "desktop:TrayPad");
        for previous in ["traypad", "..", "a/b", "a\\b", "a:", "a."] {
            let mut invalid = m.clone();
            invalid.install.shortcut_renames[0].previous_name = previous.into();
            assert!(invalid.validate().is_err(), "{previous}");
        }
        let mut invalid = m.clone();
        invalid.install.shortcut_renames.push(alias.clone());
        assert!(invalid.validate().is_err());
        let mut invalid = m.clone();
        invalid.install.shortcut_renames[0].location = ShortcutLocation::Startup;
        assert!(invalid.validate().is_err());
        let mut invalid = m.clone();
        invalid.security.require_payload_signature = false;
        assert!(invalid.validate().is_err());
        let mut invalid = m.clone();
        invalid.install.default_scope = InstallScope::PerMachine;
        assert!(invalid.validate().is_err());
        let mut invalid = m.clone();
        let mut old = desktop.clone();
        old.name = alias.previous_name.clone();
        invalid.install.shortcuts.push(old);
        assert!(invalid.validate().is_err());
        let mut invalid = m.clone();
        invalid.install.shortcuts[0].condition = Condition::Always(false);
        assert!(invalid.validate().is_err());
        for field in ["target", "working_dir", "icon"] {
            let mut invalid = m.clone();
            match field {
                "target" => invalid.install.shortcuts[0].target = "{app}/{version}/App.exe".into(),
                "working_dir" => {
                    invalid.install.shortcuts[0].working_dir = Some("{app}/{arch}".into())
                }
                _ => invalid.install.shortcuts[0].icon = Some("{app}/{version}/App.ico".into()),
            }
            assert!(invalid.validate().is_err(), "{field}");
        }
    }
    #[test]
    fn rejects_duplicate_destinations() {
        let mut manifest = PackageManifest::parse(SAMPLE, ManifestFormat::Toml).unwrap();
        manifest.files.push(manifest.files[0].clone());
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn finish_run_target_validation() {
        assert!(validate_finish_run_target("{app}/AppWrap.exe", "finish.run.target").is_ok());
        assert!(validate_finish_run_target("tools/helper.exe", "finish.run.target").is_ok());
        assert!(validate_finish_run_target("{app}", "finish.run.target").is_err());
        assert!(
            validate_finish_run_target("C:/Windows/System32/x.exe", "finish.run.target").is_err()
        );
        assert!(validate_finish_run_target("../outside.exe", "finish.run.target").is_err());
        assert!(validate_finish_run_target(r"\\server\share\x.exe", "finish.run.target").is_err());
        assert!(validate_finish_run_target("{unknown}/x.exe", "finish.run.target").is_err());
        assert!(validate_finish_run_target("{app}/../escape.exe", "finish.run.target").is_err());
    }

    #[test]
    fn finish_folder_validation() {
        assert!(validate_finish_folder("{app}", "finish.folder").is_ok());
        assert!(validate_finish_folder("{localappdata}/Demo", "finish.folder").is_ok());
        assert!(validate_finish_folder("", "finish.folder").is_err());
        assert!(validate_finish_folder("C:/Demo", "finish.folder").is_err());
        assert!(validate_finish_folder("..", "finish.folder").is_err());
    }

    #[test]
    fn finish_url_validation() {
        assert!(validate_finish_url("https://example.com/download", "finish.url").is_ok());
        assert!(validate_finish_url("http://example.com", "finish.url").is_ok());
        assert!(validate_finish_url("javascript:alert(1)", "finish.url").is_err());
        assert!(validate_finish_url("file:///C:/Windows/system32/x", "finish.url").is_err());
        assert!(validate_finish_url("https://user:secret@example.com", "finish.url").is_err());
    }

    #[test]
    fn shipped_examples_validate() {
        for example in [
            include_str!("../../../ui/examples/minimal.toml"),
            include_str!("../../../ui/examples/advanced.toml"),
        ] {
            let manifest = PackageManifest::parse(example, ManifestFormat::Toml).unwrap();
            assert!(!manifest.package.id.is_empty());
            assert!(!manifest.files.is_empty());
        }
    }
}

//! Execution-mode configuration and the single side-effect boundary of the
//! installer runtime.
//!
//! Every host-touching operation the pipeline performs — filesystem writes,
//! archive extraction, registry and environment mutations, shortcut and
//! association registration, process creation, and rollback/cleanup — funnels
//! through [`InstallerExecutor`]. Wizard and UI code never sees this trait:
//! they read only the read-only [`ExecutionMode::is_dry_run`] metadata (and the
//! `isDryRun` flag / `plannedActions` list on `InstallSummary`) to draw a
//! banner.
//!
//! Two backends implement the contract:
//!
//! * [`SystemExecutor`] — real Windows / filesystem / registry operations.
//! * [`DryRunExecutor`] — performs **zero** host mutations. Every op validates
//!   its inputs in memory, appends a structured [`PlannedAction`] to the
//!   session trace, paces itself briefly so progress UIs animate realistically,
//!   and returns simulated success. A bug in a step handler cannot leak a
//!   write: this type contains no code path that opens any file outside its
//!   own (empty, self-removing) temp scratch directory, and any target whose
//!   path traverses outside its root is rejected outright.
use std::cell::RefCell;
#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use appwrap_core::archive::{ArchiveCipher, ArchiveReader, ProgressCallback, ASSET_PREFIX};
use appwrap_core::condition::RegistryHive;
use appwrap_core::journal::InstallReceipt;
use appwrap_core::manifest::{
    EnvironmentOperation, EnvironmentScope, FileAssociation, FirewallRule, InstallScope,
    PluginDefinition, RegistryValue, ServiceDefinition, ShortcutDefinition,
};
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Architecture, Error, Result, Version};
use serde::Serialize;

use appwrap_core::error::IoContext;

use crate::model::{PlannedAction, DRY_RUN_BANNER};
use crate::platform;
use crate::transaction;

/// How the runtime may affect the host. `Live` performs real operations;
/// `DryRun` records every intended effect and touches nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionMode {
    Live,
    DryRun { label: String, record_trace: bool },
}

impl ExecutionMode {
    /// Read-only: wizard and UI may branch on nothing else.
    pub fn is_dry_run(&self) -> bool {
        matches!(self, Self::DryRun { .. })
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Live => "Live",
            Self::DryRun { label, .. } => label,
        }
    }

    pub fn wants_trace(&self) -> bool {
        matches!(
            self,
            Self::DryRun {
                record_trace: true,
                ..
            }
        )
    }

    pub fn banner(&self) -> Option<&'static str> {
        self.is_dry_run().then_some(DRY_RUN_BANNER)
    }

    /// A request-level simulate flag yields a dry-run; standard builds never
    /// default to one. Binaries built with the `demo-dry-run` cargo feature
    /// default to dry-run and *cannot* be talked back into live mode by a
    /// request flag — the sample is safe to hand to anyone.
    pub fn for_request(simulate: bool) -> Self {
        if cfg!(feature = "demo-dry-run") || simulate {
            Self::DryRun {
                label: DRY_RUN_BANNER.to_owned(),
                record_trace: true,
            }
        } else {
            Self::Live
        }
    }
}

/// Creates the executor for the mode. This is the only place a backend is
/// chosen; pipeline code receives `&dyn InstallerExecutor` and cannot tell
/// which one it holds.
pub fn from_mode(mode: ExecutionMode) -> Box<dyn InstallerExecutor> {
    match mode {
        ExecutionMode::Live => Box::new(SystemExecutor {
            mode: ExecutionMode::Live,
        }),
        mode @ ExecutionMode::DryRun { .. } => Box::new(DryRunExecutor::new(mode)),
    }
}

/// Result of a spawned process, expressed without `ExitStatus` so the dry-run
/// backend can fabricate realistic success without a real child process.
#[derive(Debug, Clone)]
pub struct ProcessOutcome {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl ProcessOutcome {
    fn simulated() -> Self {
        Self {
            success: true,
            code: Some(0),
            stdout: String::new(),
            stderr: "[dry-run] process was not started".into(),
        }
    }
}

/// The side-effect sink. Every mutation flows through here; read-only
/// environment probes (elevation, hardware id, webview availability) stay
/// direct by design because they change nothing and the pipeline needs them
/// to make validation decisions.
pub trait InstallerExecutor {
    fn mode(&self) -> &ExecutionMode;
    /// Records a banner for the current step; subsequent PlannedActions
    /// carry it. Live executors ignore this.
    fn set_step(&self, step: &str);
    /// The effects recorded so far. Live executors always return an empty
    /// vector.
    fn planned_actions(&self) -> Vec<PlannedAction>;

    // -- filesystem ----------------------------------------------------------
    fn ensure_dir(&self, path: &Path) -> Result<()>;
    fn write_bytes(&self, path: &Path, bytes: &[u8]) -> Result<()>;
    fn copy_file(&self, source: &Path, destination: &Path) -> Result<()>;
    fn copy_tree(&self, source: &Path, destination: &Path) -> Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> Result<()>;
    fn remove_empty_dir(&self, path: &Path) -> Result<()>;
    fn remove_dir_all(&self, path: &Path) -> Result<()>;
    fn remove_file(&self, path: &Path) -> Result<()>;
    /// Reports whether a live delete actually happened. Simulation records
    /// the existing action and reports false.
    fn remove_file_with_status(&self, path: &Path) -> Result<bool> {
        self.remove_file(path).map(|()| false)
    }
    /// Creates or locks down per-machine state (`%ProgramData%\AppWrap\State\<id>`)
    /// so only SYSTEM and Administrators can write it, and refuses state that
    /// another user could have planted. Must run before any journal, receipt,
    /// backup, or staged file is read. A no-op for per-user installs.
    fn secure_state(&self, paths: &InstallPaths) -> Result<()>;
    /// Re-verifies per-machine staging right before staged scripts,
    /// executables, or plugins can run. A no-op for per-user installs.
    fn verify_staging(&self, paths: &InstallPaths) -> Result<()>;
    /// Extracts the payload archive. `on_progress` is invoked with
    /// `(completed_entries, total_entries)` so both backends drive the same
    /// progress UI.
    fn extract_archive(
        &self,
        staging: &Path,
        reader: &ArchiveReader,
        cipher: Option<&ArchiveCipher>,
        selected: &BTreeSet<String>,
        on_progress: &ProgressCallback<'_>,
    ) -> Result<Vec<PathBuf>>;

    // -- registry / configuration --------------------------------------------
    fn write_registry(
        &self,
        hive: RegistryHive,
        path: &str,
        name: &str,
        value: &RegistryValue,
    ) -> Result<()>;
    fn delete_registry(&self, hive: RegistryHive, path: &str, name: &str) -> Result<()>;
    /// Read probes are allowed in dry-run runs but return `Ok(None)` so a
    /// snapshot taken mid-simulation never claims knowledge it does not have.
    fn read_registry_value(
        &self,
        hive: RegistryHive,
        path: &str,
        name: &str,
    ) -> Result<Option<RegistryValue>>;
    fn apply_environment(
        &self,
        name: &str,
        value: &str,
        scope: EnvironmentScope,
        operation: EnvironmentOperation,
    ) -> Result<()>;
    fn apply_association(
        &self,
        root: &Path,
        association: &FileAssociation,
        version: &Version,
        arch: Architecture,
    ) -> Result<()>;
    fn remove_association(&self, association: &FileAssociation) -> Result<()>;
    fn apply_service(
        &self,
        root: &Path,
        service: &ServiceDefinition,
        version: &Version,
        arch: Architecture,
    ) -> Result<()>;
    fn remove_service(&self, service: &ServiceDefinition) -> Result<()>;
    fn service_exists(&self, service: &ServiceDefinition) -> bool;
    fn apply_firewall(
        &self,
        root: &Path,
        rule: &FirewallRule,
        version: &Version,
        arch: Architecture,
    ) -> Result<()>;
    fn remove_firewall(&self, rule: &FirewallRule) -> Result<()>;
    fn firewall_rule_exists(&self, rule: &FirewallRule) -> bool;
    fn create_shortcut(
        &self,
        root: &Path,
        shortcut: &ShortcutDefinition,
        scope: InstallScope,
        version: &Version,
        arch: Architecture,
    ) -> Result<PathBuf>;
    fn remove_shortcut(&self, path: &Path) -> Result<()>;
    fn remove_verified_shortcut(
        &self,
        path: &Path,
        identity: &platform::ShortcutIdentity,
    ) -> Result<()>;
    fn restore_verified_shortcut(
        &self,
        path: &Path,
        backup: &Path,
        identity: &platform::ShortcutIdentity,
    ) -> Result<()>;
    fn register_arp(&self, receipt: &InstallReceipt) -> Result<()>;
    fn remove_arp(&self, app_id: &str, scope: InstallScope) -> Result<()>;
    /// Deletes an Apps & Features uninstall key wherever it lives; a
    /// missing key is not an error. Used to retire a superseded entry
    /// during a same-app migration, never for user data.
    fn delete_uninstall_key(&self, key_name: &str, scope: InstallScope) -> Result<()>;

    // -- processes / shell ----------------------------------------------------
    fn run_powershell(
        &self,
        script: &Path,
        arguments: &[String],
        timeout: Duration,
    ) -> Result<ProcessOutcome>;
    fn run_process(
        &self,
        path: &Path,
        arguments: &[String],
        working_dir: &Path,
        timeout: Duration,
    ) -> Result<ProcessOutcome>;
    fn run_plugin(
        &self,
        definition: &PluginDefinition,
        path: &Path,
        request: appwrap_core::plugin::PluginRequest,
        approved: bool,
    ) -> Result<()>;
    fn launch_application(
        &self,
        root: &Path,
        executable: &str,
        arguments: &[String],
        version: &Version,
        arch: Architecture,
    ) -> Result<()>;
    fn open_url(&self, url: &str) -> Result<()>;
    fn open_folder(&self, path: &Path) -> Result<()>;
    fn stop_application_processes(&self, executable: &str, install_root: &Path) -> Result<()>;
}

/// Serializes `value` and routes the bytes through the executor, so journal
/// and receipt persistence flows through the same boundary as everything
/// else. Live runs keep their atomic write semantics via the byte path.
pub(crate) fn write_json_atomic(
    executor: &dyn InstallerExecutor,
    path: &Path,
    value: &impl Serialize,
) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(Error::from)?;
    executor.write_bytes(path, &bytes)
}

/// Validate a target path lexically without touching the filesystem. Any
/// `..` component is refused outright: a buggy step handler cannot smuggle
/// `C:\Root\..\Windows\System32` past the dry-run boundary. This is the
/// assertion the spec's scratch-buffer rule is built on — combined with the
/// fact that the dry-run backend performs no writes at all, no path can
/// escape.
fn plan_path(path: &Path) -> Result<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err(Error::Validation(format!(
                    "dry-run refused a target that traverses outside its root: {}",
                    path.display()
                )))
            }
            Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    Ok(normalized)
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn truncate(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        value.to_owned()
    } else {
        let mut truncated: String = value.chars().take(limit).collect();
        truncated.push('…');
        truncated
    }
}

fn value_preview(value: &RegistryValue) -> String {
    match value {
        RegistryValue::String(text) | RegistryValue::ExpandString(text) => truncate(text, 128),
        other => truncate(&format!("{other:?}"), 128),
    }
}

/// Live backend. Thin delegation to the real platform helpers; nothing here
/// is new machinery, so reviewing the live path means reviewing what was
/// already there.
pub struct SystemExecutor {
    mode: ExecutionMode,
}

impl InstallerExecutor for SystemExecutor {
    fn mode(&self) -> &ExecutionMode {
        &self.mode
    }

    fn set_step(&self, _step: &str) {}

    fn planned_actions(&self) -> Vec<PlannedAction> {
        Vec::new()
    }

    fn ensure_dir(&self, path: &Path) -> Result<()> {
        fs::create_dir_all(path).context(path)?;
        Ok(())
    }

    fn write_bytes(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        transaction::write_bytes_atomic(path, bytes)
    }

    fn copy_file(&self, source: &Path, destination: &Path) -> Result<()> {
        transaction::copy_file(source, destination)
    }

    fn copy_tree(&self, source: &Path, destination: &Path) -> Result<()> {
        transaction::copy_tree(source, destination)
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        fs::rename(from, to).context(to)?;
        Ok(())
    }

    fn remove_empty_dir(&self, path: &Path) -> Result<()> {
        match fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context(path),
        }
    }

    fn remove_dir_all(&self, path: &Path) -> Result<()> {
        if path.exists() {
            fs::remove_dir_all(path).context(path)?;
        }
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> Result<()> {
        self.remove_file_with_status(path).map(|_| ())
    }

    fn remove_file_with_status(&self, path: &Path) -> Result<bool> {
        if path.exists() {
            fs::remove_file(path).context(path)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn secure_state(&self, paths: &InstallPaths) -> Result<()> {
        if !paths.per_machine {
            return Ok(());
        }
        // Only an administrator may write per-machine state; fail with the
        // structured elevation error instead of an access-denied I/O error.
        if !crate::platform::is_elevated() {
            return Err(Error::ElevationRequired);
        }
        let anchor = appwrap_core::paths::program_data()?.join("AppWrap");
        crate::platform::secure_machine_state(&anchor, &paths.state)
    }

    fn verify_staging(&self, paths: &InstallPaths) -> Result<()> {
        if !paths.per_machine {
            return Ok(());
        }
        crate::platform::verify_machine_tree(&paths.staging)
    }

    fn extract_archive(
        &self,
        staging: &Path,
        reader: &ArchiveReader,
        cipher: Option<&ArchiveCipher>,
        selected: &BTreeSet<String>,
        on_progress: &ProgressCallback<'_>,
    ) -> Result<Vec<PathBuf>> {
        if staging.exists() {
            fs::remove_dir_all(staging).context(staging)?;
        }
        fs::create_dir_all(staging).context(staging)?;
        reader.extract(
            staging,
            cipher,
            |path| path.starts_with(ASSET_PREFIX) || selected.contains(path),
            Some(on_progress),
        )
    }

    fn write_registry(
        &self,
        hive: RegistryHive,
        path: &str,
        name: &str,
        value: &RegistryValue,
    ) -> Result<()> {
        platform::write_registry(hive, path, name, value)
    }

    fn delete_registry(&self, hive: RegistryHive, path: &str, name: &str) -> Result<()> {
        platform::delete_registry(hive, path, name)
    }

    fn read_registry_value(
        &self,
        hive: RegistryHive,
        path: &str,
        name: &str,
    ) -> Result<Option<RegistryValue>> {
        platform::read_registry_value(hive, path, name)
    }

    fn apply_environment(
        &self,
        name: &str,
        value: &str,
        scope: EnvironmentScope,
        operation: EnvironmentOperation,
    ) -> Result<()> {
        platform::apply_environment(name, value, scope, operation)
    }

    fn apply_association(
        &self,
        root: &Path,
        association: &FileAssociation,
        version: &Version,
        arch: Architecture,
    ) -> Result<()> {
        platform::apply_association(root, association, version, arch)
    }

    fn remove_association(&self, association: &FileAssociation) -> Result<()> {
        platform::remove_association(association)
    }

    fn apply_service(
        &self,
        root: &Path,
        service: &ServiceDefinition,
        version: &Version,
        arch: Architecture,
    ) -> Result<()> {
        platform::apply_service(root, service, version, arch)
    }

    fn remove_service(&self, service: &ServiceDefinition) -> Result<()> {
        platform::remove_service(service)
    }

    fn service_exists(&self, service: &ServiceDefinition) -> bool {
        platform::service_exists(service)
    }

    fn apply_firewall(
        &self,
        root: &Path,
        rule: &FirewallRule,
        version: &Version,
        arch: Architecture,
    ) -> Result<()> {
        platform::apply_firewall(root, rule, version, arch)
    }

    fn remove_firewall(&self, rule: &FirewallRule) -> Result<()> {
        platform::remove_firewall(rule)
    }

    fn firewall_rule_exists(&self, rule: &FirewallRule) -> bool {
        platform::firewall_rule_exists(rule)
    }

    fn create_shortcut(
        &self,
        root: &Path,
        shortcut: &ShortcutDefinition,
        scope: InstallScope,
        version: &Version,
        arch: Architecture,
    ) -> Result<PathBuf> {
        platform::create_shortcut(root, shortcut, scope, version, arch)
    }

    fn remove_shortcut(&self, path: &Path) -> Result<()> {
        platform::remove_shortcut(path)
    }

    fn remove_verified_shortcut(
        &self,
        path: &Path,
        identity: &platform::ShortcutIdentity,
    ) -> Result<()> {
        platform::remove_verified_shortcut(path, identity)
    }

    fn restore_verified_shortcut(
        &self,
        path: &Path,
        backup: &Path,
        identity: &platform::ShortcutIdentity,
    ) -> Result<()> {
        platform::restore_verified_shortcut(path, backup, identity)
    }

    fn register_arp(&self, receipt: &InstallReceipt) -> Result<()> {
        platform::register_arp(receipt)
    }

    fn remove_arp(&self, app_id: &str, scope: InstallScope) -> Result<()> {
        platform::remove_arp(app_id, scope)
    }

    fn delete_uninstall_key(&self, key_name: &str, scope: InstallScope) -> Result<()> {
        let (hive, base) = if scope == InstallScope::PerMachine {
            (
                appwrap_core::condition::RegistryHive::Hklm,
                "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            )
        } else {
            (
                appwrap_core::condition::RegistryHive::Hkcu,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            )
        };
        platform::delete_registry_key(hive, &format!("{base}\\{key_name}"))
    }

    fn run_powershell(
        &self,
        script: &Path,
        arguments: &[String],
        timeout: Duration,
    ) -> Result<ProcessOutcome> {
        platform::run_powershell(script, arguments, timeout).map(process_outcome)
    }

    fn run_process(
        &self,
        path: &Path,
        arguments: &[String],
        working_dir: &Path,
        timeout: Duration,
    ) -> Result<ProcessOutcome> {
        platform::run_process(path, arguments, working_dir, timeout).map(process_outcome)
    }

    fn run_plugin(
        &self,
        definition: &PluginDefinition,
        path: &Path,
        request: appwrap_core::plugin::PluginRequest,
        approved: bool,
    ) -> Result<()> {
        crate::plugin_host::execute_plugin(definition, path, request, approved)?;
        Ok(())
    }

    fn launch_application(
        &self,
        root: &Path,
        executable: &str,
        arguments: &[String],
        version: &Version,
        arch: Architecture,
    ) -> Result<()> {
        platform::launch_application(root, executable, arguments, version, arch)
    }

    fn open_url(&self, url: &str) -> Result<()> {
        platform::open_url(url)
    }

    fn open_folder(&self, path: &Path) -> Result<()> {
        platform::open_folder(path)
    }

    fn stop_application_processes(&self, executable: &str, install_root: &Path) -> Result<()> {
        platform::stop_application_processes(executable, install_root)
    }
}

fn process_outcome(result: platform::ProcessResult) -> ProcessOutcome {
    ProcessOutcome {
        success: result.status.success(),
        code: result.status.code(),
        stdout: result.stdout,
        stderr: result.stderr,
    }
}

const PACING_PER_ACTION: Duration = Duration::from_millis(5);
const PACING_PER_ENTRY: Duration = Duration::from_millis(1);
/// Upper bound on how long per-entry pacing may sleep in total, so packages
/// with tens of thousands of files still simulate in seconds.
const PACING_ENTRY_BUDGET: Duration = Duration::from_millis(600);

/// Dry-run backend. Contains no code path that opens files outside its own
/// (empty, self-removing) temp scratch directory. Inputs are validated
/// lexically, effects are recorded as [`PlannedAction`]s, and every op
/// returns simulated success after a short pacing delay.
pub struct DryRunExecutor {
    mode: ExecutionMode,
    scratch: PathBuf,
    actions: RefCell<Vec<PlannedAction>>,
    current_step: RefCell<String>,
    /// Cap on cumulative per-entry sleep so large payloads stay fast.
    pacing_spent: RefCell<Duration>,
    /// Test-only scripted registry reads: `key` is `hive\u{1f}path\u{1f}name`.
    #[cfg(test)]
    scripted_reads: RefCell<BTreeMap<String, Option<RegistryValue>>>,
    /// Test-only injected failures: any `record()` whose operation is in this
    /// list returns an error instead of a simulated success.
    #[cfg(test)]
    fail_operations: RefCell<Vec<String>>,
}

impl DryRunExecutor {
    fn new(mode: ExecutionMode) -> Self {
        let unique = format!(
            "appwrap-dryrun-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let scratch = std::env::temp_dir().join(unique);
        // The only write this type ever performs: its own empty scratch
        // directory, removed again on drop.
        let _ = fs::create_dir_all(&scratch);
        Self {
            mode,
            scratch,
            actions: RefCell::new(Vec::new()),
            current_step: RefCell::new("preflight".to_owned()),
            pacing_spent: RefCell::new(Duration::ZERO),
            #[cfg(test)]
            scripted_reads: RefCell::new(BTreeMap::new()),
            #[cfg(test)]
            fail_operations: RefCell::new(Vec::new()),
        }
    }

    /// Scripts the value returned by every subsequent read of one registry
    /// value. Pass `None` to simulate a value that does not exist (the same
    /// result as an unscripted read).
    #[cfg(test)]
    pub fn script_read(
        &self,
        hive: RegistryHive,
        path: &str,
        name: &str,
        value: Option<RegistryValue>,
    ) {
        let key = format!("{}\u{1f}{}\u{1f}{}", hive.label(), path, name);
        self.scripted_reads.borrow_mut().insert(key, value);
    }

    /// Makes every subsequent `record()` for `operation` fail with an
    /// injected error, so tests can exercise failure and compensation paths.
    #[cfg(test)]
    pub fn fail_operation(&self, operation: &str) {
        self.fail_operations.borrow_mut().push(operation.to_owned());
    }

    /// Path of the scratch buffer. Nothing is ever placed inside it; it
    /// exists so callers and tests can observe the boundary.
    pub fn scratch(&self) -> &Path {
        &self.scratch
    }

    fn step(&self) -> String {
        self.current_step.borrow().clone()
    }

    fn record(
        &self,
        operation: &str,
        target: String,
        detail: Option<String>,
        bytes: Option<u64>,
        pacing: Duration,
    ) -> Result<()> {
        #[cfg(test)]
        {
            if self
                .fail_operations
                .borrow()
                .iter()
                .any(|injected| injected == operation)
            {
                return Err(Error::message(format!(
                    "injected test failure in {operation}"
                )));
            }
        }
        if self.mode.wants_trace() {
            self.actions.borrow_mut().push(PlannedAction {
                step: self.step(),
                operation: operation.to_owned(),
                target,
                detail,
                bytes,
            });
        }
        std::thread::sleep(pacing);
        Ok(())
    }

    /// Paced sleep for per-entry loops, bounded by PACING_ENTRY_BUDGET.
    fn pace_entry(&self) {
        let mut spent = self.pacing_spent.borrow_mut();
        if *spent >= PACING_ENTRY_BUDGET {
            return;
        }
        std::thread::sleep(PACING_PER_ENTRY);
        *spent += PACING_PER_ENTRY;
    }

    fn check_text(&self, what: &str, value: &str) -> Result<()> {
        if value.trim().is_empty() {
            return Err(Error::Validation(format!(
                "dry-run refused an empty {what}"
            )));
        }
        Ok(())
    }
}

impl Drop for DryRunExecutor {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

/// Test helper: a dry-run executor as a concrete value, for tests that
/// need to script reads or inject failures.
#[cfg(test)]
pub(crate) fn dry_run_tracer() -> DryRunExecutor {
    DryRunExecutor::new(ExecutionMode::DryRun {
        label: "test".to_owned(),
        record_trace: true,
    })
}

impl InstallerExecutor for DryRunExecutor {
    fn mode(&self) -> &ExecutionMode {
        &self.mode
    }

    fn set_step(&self, step: &str) {
        *self.current_step.borrow_mut() = step.to_owned();
    }

    fn planned_actions(&self) -> Vec<PlannedAction> {
        self.actions.borrow().clone()
    }

    fn ensure_dir(&self, path: &Path) -> Result<()> {
        let target = plan_path(path)?;
        self.record(
            "ensure_dir",
            display(&target),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn write_bytes(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let target = plan_path(path)?;
        self.record(
            "write_file",
            display(&target),
            None,
            Some(bytes.len() as u64),
            PACING_PER_ACTION,
        )
    }

    fn copy_file(&self, source: &Path, destination: &Path) -> Result<()> {
        let source = plan_path(source)?;
        let target = plan_path(destination)?;
        // Read-only metadata only; the staged source never exists in a dry-run.
        let bytes = fs::metadata(&source).ok().map(|meta| meta.len());
        self.record(
            "copy_file",
            display(&target),
            Some(format!("from {}", display(&source))),
            bytes,
            PACING_PER_ACTION,
        )
    }

    fn copy_tree(&self, source: &Path, destination: &Path) -> Result<()> {
        let source = plan_path(source)?;
        let target = plan_path(destination)?;
        let mut files = 0u64;
        let mut bytes = 0u64;
        let mut stack = vec![source.clone()];
        while let Some(directory) = stack.pop() {
            if let Ok(entries) = fs::read_dir(&directory) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if let Ok(meta) = entry.metadata() {
                        files += 1;
                        bytes += meta.len();
                    }
                }
            }
            if files > 100_000 {
                break;
            }
        }
        self.record(
            "copy_tree",
            display(&target),
            Some(format!(
                "would copy {files} files ({bytes} bytes) from {}",
                display(&source)
            )),
            Some(bytes),
            PACING_PER_ACTION,
        )
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        let from = plan_path(from)?;
        let to = plan_path(to)?;
        self.record(
            "rename",
            display(&to),
            Some(format!("from {}", display(&from))),
            None,
            PACING_PER_ACTION,
        )
    }

    fn remove_empty_dir(&self, path: &Path) -> Result<()> {
        let target = plan_path(path)?;
        self.record(
            "remove_empty_dir",
            display(&target),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn remove_dir_all(&self, path: &Path) -> Result<()> {
        let target = plan_path(path)?;
        self.record(
            "remove_dir",
            display(&target),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn secure_state(&self, paths: &InstallPaths) -> Result<()> {
        if !paths.per_machine {
            return Ok(());
        }
        let target = plan_path(&paths.state)?;
        self.record(
            "secure_state_dir",
            display(&target),
            Some("restrict to SYSTEM and Administrators; refuse planted entries".into()),
            None,
            PACING_PER_ACTION,
        )
    }

    fn verify_staging(&self, _paths: &InstallPaths) -> Result<()> {
        // Nothing was staged, so there is nothing to verify.
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> Result<()> {
        let target = plan_path(path)?;
        self.record(
            "remove_file",
            display(&target),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn extract_archive(
        &self,
        staging: &Path,
        reader: &ArchiveReader,
        _cipher: Option<&ArchiveCipher>,
        selected: &BTreeSet<String>,
        on_progress: &ProgressCallback<'_>,
    ) -> Result<Vec<PathBuf>> {
        let staging = plan_path(staging)?;
        let entries: Vec<_> = reader
            .entries()
            .iter()
            .filter(|entry| entry.path.starts_with(ASSET_PREFIX) || selected.contains(&entry.path))
            .collect();
        let total = entries.len() as u64;
        let mut extracted = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let target = plan_path(&staging.join(&entry.path))?;
            self.record(
                "extract",
                display(&target),
                None,
                Some(entry.full_size),
                Duration::ZERO,
            )?;
            self.pace_entry();
            extracted.push(target);
            on_progress(index as u64 + 1, total);
        }
        self.record(
            "extract_summary",
            display(&staging),
            Some(format!("Would extract {total} entries")),
            None,
            PACING_PER_ACTION,
        )?;
        Ok(extracted)
    }

    fn write_registry(
        &self,
        hive: RegistryHive,
        path: &str,
        name: &str,
        value: &RegistryValue,
    ) -> Result<()> {
        self.check_text("registry path", path)?;
        self.record(
            "set_registry_value",
            format!("{}\\{}!{}", hive.label(), path, name),
            Some(value_preview(value)),
            None,
            PACING_PER_ACTION,
        )
    }

    fn delete_registry(&self, hive: RegistryHive, path: &str, name: &str) -> Result<()> {
        self.check_text("registry path", path)?;
        self.record(
            "delete_registry_value",
            format!("{}\\{}!{}", hive.label(), path, name),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn read_registry_value(
        &self,
        hive: RegistryHive,
        path: &str,
        name: &str,
    ) -> Result<Option<RegistryValue>> {
        #[cfg(test)]
        {
            let key = format!("{}\u{1f}{}\u{1f}{}", hive.label(), path, name);
            if let Some(value) = self.scripted_reads.borrow().get(&key) {
                return Ok(value.clone());
            }
        }
        self.record(
            "read_registry_value",
            format!("{}\\{}!{}", hive.label(), path, name),
            Some("read-only probe; returns no value in dry-run".into()),
            None,
            Duration::ZERO,
        )?;
        Ok(None)
    }

    fn apply_environment(
        &self,
        name: &str,
        value: &str,
        scope: EnvironmentScope,
        operation: EnvironmentOperation,
    ) -> Result<()> {
        self.check_text("environment variable name", name)?;
        self.record(
            "set_environment",
            format!("{scope:?}:{name}"),
            Some(format!("{operation:?} → {}", truncate(value, 64))),
            None,
            PACING_PER_ACTION,
        )
    }

    fn apply_association(
        &self,
        root: &Path,
        association: &FileAssociation,
        _version: &Version,
        _arch: Architecture,
    ) -> Result<()> {
        let _ = plan_path(root)?;
        self.record(
            "set_association",
            format!("{} → {}", association.extension, association.prog_id),
            Some(truncate(&association.description, 96)),
            None,
            PACING_PER_ACTION,
        )
    }

    fn remove_association(&self, association: &FileAssociation) -> Result<()> {
        self.record(
            "remove_association",
            format!("{} → {}", association.extension, association.prog_id),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn apply_service(
        &self,
        root: &Path,
        service: &ServiceDefinition,
        _version: &Version,
        _arch: Architecture,
    ) -> Result<()> {
        let _ = plan_path(root)?;
        self.record(
            "apply_service",
            service.name.clone(),
            Some("would register service".into()),
            None,
            PACING_PER_ACTION,
        )
    }

    fn remove_service(&self, service: &ServiceDefinition) -> Result<()> {
        self.record(
            "remove_service",
            service.name.clone(),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn service_exists(&self, service: &ServiceDefinition) -> bool {
        let _ = self.record(
            "check_service_exists",
            service.name.clone(),
            Some("read-only probe; assumed missing in dry-run".into()),
            None,
            Duration::ZERO,
        );
        false
    }

    fn apply_firewall(
        &self,
        root: &Path,
        rule: &FirewallRule,
        _version: &Version,
        _arch: Architecture,
    ) -> Result<()> {
        let _ = plan_path(root)?;
        self.record(
            "apply_firewall",
            rule.name.clone(),
            Some("would add firewall rule".into()),
            None,
            PACING_PER_ACTION,
        )
    }

    fn remove_firewall(&self, rule: &FirewallRule) -> Result<()> {
        self.record(
            "remove_firewall",
            rule.name.clone(),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn firewall_rule_exists(&self, rule: &FirewallRule) -> bool {
        let _ = self.record(
            "check_firewall_rule_exists",
            rule.name.clone(),
            Some("read-only probe; assumed missing in dry-run".into()),
            None,
            Duration::ZERO,
        );
        false
    }

    fn create_shortcut(
        &self,
        root: &Path,
        shortcut: &ShortcutDefinition,
        scope: InstallScope,
        _version: &Version,
        _arch: Architecture,
    ) -> Result<PathBuf> {
        let _ = plan_path(root)?;
        let target = format!("{:?} shortcut {}.lnk", scope, shortcut.name);
        self.record(
            "create_shortcut",
            target.clone(),
            Some(format!("target {}", shortcut.target)),
            None,
            PACING_PER_ACTION,
        )?;
        Ok(PathBuf::from(target))
    }

    fn remove_shortcut(&self, path: &Path) -> Result<()> {
        let target = plan_path(path)?;
        self.record(
            "remove_shortcut",
            display(&target),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn remove_verified_shortcut(
        &self,
        path: &Path,
        _identity: &platform::ShortcutIdentity,
    ) -> Result<()> {
        self.remove_shortcut(path)
    }

    fn restore_verified_shortcut(
        &self,
        path: &Path,
        backup: &Path,
        _identity: &platform::ShortcutIdentity,
    ) -> Result<()> {
        self.copy_file(backup, path)
    }
    fn register_arp(&self, receipt: &InstallReceipt) -> Result<()> {
        let hive = if receipt.scope == "per-machine" {
            "HKLM"
        } else {
            "HKCU"
        };
        self.record(
            "register_arp",
            format!(
                "{hive}\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
                receipt.arp_key_name()
            ),
            Some(format!("DisplayName {}", receipt.name)),
            None,
            PACING_PER_ACTION,
        )
    }

    fn remove_arp(&self, app_id: &str, scope: InstallScope) -> Result<()> {
        let hive = if scope == InstallScope::PerMachine {
            "HKLM"
        } else {
            "HKCU"
        };
        self.record(
            "remove_arp",
            format!("{hive}\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{app_id}"),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn delete_uninstall_key(&self, key_name: &str, scope: InstallScope) -> Result<()> {
        let hive = if scope == InstallScope::PerMachine {
            "HKLM"
        } else {
            "HKCU"
        };
        self.record(
            "delete_uninstall_key",
            format!("{hive}\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{key_name}"),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn run_powershell(
        &self,
        script: &Path,
        arguments: &[String],
        _timeout: Duration,
    ) -> Result<ProcessOutcome> {
        let script = plan_path(script)?;
        self.record(
            "run_powershell",
            display(&script),
            Some(format!("arguments: {}", arguments.join(" "))),
            None,
            PACING_PER_ACTION,
        )?;
        Ok(ProcessOutcome::simulated())
    }

    fn run_process(
        &self,
        path: &Path,
        arguments: &[String],
        working_dir: &Path,
        _timeout: Duration,
    ) -> Result<ProcessOutcome> {
        let path = plan_path(path)?;
        let _ = plan_path(working_dir)?;
        self.record(
            "run_process",
            display(&path),
            Some(format!("arguments: {}", arguments.join(" "))),
            None,
            PACING_PER_ACTION,
        )?;
        Ok(ProcessOutcome::simulated())
    }

    fn run_plugin(
        &self,
        definition: &PluginDefinition,
        path: &Path,
        request: appwrap_core::plugin::PluginRequest,
        approved: bool,
    ) -> Result<()> {
        let path = plan_path(path)?;
        self.record(
            "run_plugin",
            display(&path),
            Some(format!(
                "plugin {} action {} ({})",
                definition.id,
                request.action,
                if approved { "approved" } else { "not approved" }
            )),
            None,
            PACING_PER_ACTION,
        )
    }

    fn launch_application(
        &self,
        root: &Path,
        executable: &str,
        arguments: &[String],
        _version: &Version,
        _arch: Architecture,
    ) -> Result<()> {
        let _ = plan_path(root)?;
        self.check_text("executable", executable)?;
        self.record(
            "launch",
            executable.to_owned(),
            Some(format!("arguments: {}", arguments.join(" "))),
            None,
            PACING_PER_ACTION,
        )
    }

    fn open_url(&self, url: &str) -> Result<()> {
        self.check_text("url", url)?;
        self.record("open_url", url.to_owned(), None, None, PACING_PER_ACTION)
    }

    fn open_folder(&self, path: &Path) -> Result<()> {
        let target = plan_path(path)?;
        self.record(
            "open_folder",
            display(&target),
            None,
            None,
            PACING_PER_ACTION,
        )
    }

    fn stop_application_processes(&self, executable: &str, install_root: &Path) -> Result<()> {
        self.check_text("executable", executable)?;
        let target = plan_path(&install_root.join(executable))?;
        self.record(
            "stop_processes",
            display(&target),
            None,
            None,
            PACING_PER_ACTION,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dry_run() -> Box<dyn InstallerExecutor> {
        from_mode(ExecutionMode::DryRun {
            label: DRY_RUN_BANNER.into(),
            record_trace: true,
        })
    }

    #[test]
    fn dry_run_records_actions_without_creating_paths() {
        let base = std::env::temp_dir().join(format!(
            "appwrap-dryrun-crate-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let executor = dry_run();
        executor.set_step("files");

        executor.ensure_dir(&base.join("nested")).unwrap();
        executor
            .write_bytes(&base.join("nested").join("payload.bin"), b"bytes")
            .unwrap();
        executor.remove_dir_all(&base).unwrap();

        // The dry-run executor never creates anything.
        assert!(!base.exists());
        let actions = executor.planned_actions();
        assert_eq!(actions.len(), 3);
        assert!(actions.iter().all(|action| action.step == "files"));
        assert_eq!(actions[1].bytes, Some(5));
    }

    #[test]
    fn dry_run_rejects_targets_that_traverse_outside_their_root() {
        let executor = dry_run();
        let escaped = Path::new("C:\\install-root\\..\\Windows\\System32\\evil.dll");
        assert!(executor.write_bytes(escaped, b"x").is_err());
        assert!(executor
            .copy_file(Path::new("C:\\ok\\file"), escaped)
            .is_err());
        assert!(executor
            .remove_dir_all(Path::new("C:\\ok\\..\\ok"))
            .is_err());
    }

    #[test]
    fn live_mode_reports_an_empty_plan() {
        let executor = from_mode(ExecutionMode::Live);
        assert_eq!(executor.mode(), &ExecutionMode::Live);
        assert!(executor.planned_actions().is_empty());
        assert!(!executor.mode().is_dry_run());
        assert!(ExecutionMode::for_request(true).is_dry_run());
        assert!(!ExecutionMode::for_request(false).is_dry_run());
    }
}

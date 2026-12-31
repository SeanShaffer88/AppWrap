//! Transactional generated-installer runtime.
//!
//! Every host mutation is journaled. Payload and embedded signatures are
//! verified before extraction, system integration is snapshotted before change,
//! and failures restore the previous installation instead of leaving a partial
//! application registered in Windows.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use appwrap_core::archive::{asset_archive_path, payload_archive_path, ArchiveReader, OverlayInfo};
use appwrap_core::crypto::{hardware_key, parse_public_key};
use appwrap_core::health::{HealthLevel, HealthMonitor};
use appwrap_core::journal::{InstallJournal, InstallReceipt, JournalStage};
use appwrap_core::manifest::{
    ActionPhase, ActionRunAs, CustomAction, CustomActionKind, EnvironmentOperation, FinishAction,
    InstallScope, PackageManifest, RollbackAction, ShortcutDefinition, ShortcutLocation,
};
use appwrap_core::paths::InstallPaths;
use appwrap_core::planner::{create_install_plan, create_plan, InstallPlan};
use appwrap_core::preview::preview;
use appwrap_core::profiler::Profiler;
use appwrap_core::telemetry::TelemetryStore;
use appwrap_core::update::{check_local_feed, scan_local_feed, UpdateCheckResult};
use appwrap_core::{error::IoContext, Error, Result, Version};

use crate::model::{
    EventSink, InstallEvent, InstallRequest, InstallSummary, LoadedInstaller, RuntimeContext,
    DRY_RUN_BANNER,
};
use crate::platform;
use crate::policy;
use crate::sink::{from_mode, write_json_atomic, ExecutionMode, InstallerExecutor, ProcessOutcome};
use crate::transaction::{self, IntegrationSnapshot};
use crate::{backup_metadata, install_journal, migration};

mod interactive_uninstall;
mod legacy_alias_fence;
mod retained_install;
mod uninstall_progress;
pub use interactive_uninstall::{registered_user_uninstall_target, InteractiveUninstallTarget};
pub use uninstall_progress::UninstallProgress;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UninstallSummary {
    pub app_id: String,
    pub version: Version,
    pub install_root: PathBuf,
    pub removed_files: usize,
    /// True when the uninstall was dry-run: `planned_actions` lists what
    /// would have been removed and nothing on the host was changed.
    #[serde(default)]
    pub is_dry_run: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planned_actions: Vec<crate::model::PlannedAction>,
    /// Intentional retained user/recovery data, including a running uninstaller.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained_state: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleanup_warnings: Vec<String>,
    /// A user-facing notice separate from file and registry diagnostics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_startup_notice: Option<String>,
    /// Local diagnostic only. An exported copy cannot authorize writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_removal: Option<RetainedRemovalEvidence>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedRemovalEvidence {
    schema: u32,
    package_archive_sha256: String,
    location: serde_json::Value,
}

pub fn load_installer(
    path: impl AsRef<Path>,
    trusted_keys: &[[u8; 32]],
) -> Result<LoadedInstaller> {
    load_installer_with_reader(path, trusted_keys).map(|(loaded, _reader)| loaded)
}

/// Loads the verified installer and keeps its archive reader open so UI startup
/// can read branding assets without hashing and reopening the same overlay.
pub fn load_installer_with_reader(
    path: impl AsRef<Path>,
    trusted_keys: &[[u8; 32]],
) -> Result<(LoadedInstaller, ArchiveReader)> {
    let (loaded, reader, _) = load_verified_installer(path.as_ref(), trusted_keys)?;
    Ok((loaded, reader))
}

fn load_verified_installer(
    path: &Path,
    trusted_keys: &[[u8; 32]],
) -> Result<(LoadedInstaller, ArchiveReader, OverlayInfo)> {
    let overlay = read_overlay(path)?;
    let reader = ArchiveReader::open_overlay(path, &overlay)?;
    let manifest = reader.manifest().clone();
    let mut keys = trusted_keys.to_vec();
    for key in &manifest.security.trusted_public_keys {
        keys.push(parse_public_key(key)?.to_bytes());
    }
    let trusted = overlay.verify_signature(&keys)?;
    Ok((
        LoadedInstaller {
            path: path.to_path_buf(),
            manifest,
            trusted,
            key_id: overlay.key_id.clone(),
            public_key: hex::encode(overlay.public_key.to_bytes()),
        },
        reader,
        overlay,
    ))
}

/// The desktop may skip setup questions only for a proved current-user upgrade.
/// ReviewRequired never grants permission to run a new install or downgrade.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UpgradeReview {
    Fresh,
    ReviewRequired {
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        previous: Option<PreviousInstallPreferences>,
    },
    Ready {
        previous_version: Version,
        directory: PathBuf,
        components: BTreeSet<String>,
        shortcuts: BTreeMap<String, bool>,
        #[serde(skip_serializing)]
        offer: UpgradeOffer,
    },
}

/// In-memory one-shot desktop admission, never supplied by the DOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpgradeOffer {
    incoming_identity: [u8; 32],
    receipt_hash: [u8; 32],
}
impl UpgradeReview {
    pub fn offer(&self) -> Option<UpgradeOffer> {
        match self {
            Self::Ready { offer, .. } => Some(*offer),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviousInstallPreferences {
    directory: PathBuf,
    components: BTreeSet<String>,
    shortcuts: BTreeMap<String, bool>,
}

struct ProgressUpgrade {
    request: InstallRequest,
    receipt_hash: [u8; 32],
    incoming_identity: [u8; 32],
    previous_version: Version,
    previous_main: Option<String>,
    close_window_class: Option<String>,
    hidden_restart_flag: Option<String>,
    shortcut_rename: Option<platform::GuardedShortcutRename>,
    guarded_choice: Option<(String, Option<platform::ShortcutIdentity>)>,
}

fn previous_supports_hidden_restart(old: &PackageManifest, flag: &str) -> bool {
    old.install.upgrade_hidden_restart_flag.as_deref() == Some(flag)
        || old.package.main_executable.as_deref().is_some_and(|entry| {
            old.install.shortcuts.iter().any(|shortcut| {
                shortcut.location == ShortcutLocation::Startup
                    && shortcut.target == format!("{{app}}/{entry}")
                    && shortcut.arguments == flag
            })
        })
}

#[test]
fn hidden_restart_predecessor_requires_exact_signed_launch_shape() {
    use appwrap_core::manifest::ManifestFormat;
    let source = r#"
schema_version = 1
[package]
id = "demo"
name = "Demo"
version = "1.0.0"
publisher = "Example"
main_executable = "Demo.exe"
[package.license]
name = "MIT"
[[components]]
id = "core"
name = "Core"
[[files]]
source = "bin/Demo.exe"
destination = "{app}/Demo.exe"
component = "core"
executable = true
[[install.shortcuts]]
name = "Start Demo"
target = "{app}/Demo.exe"
location = "startup"
arguments = "--tray"
"#;
    let mut prior = PackageManifest::parse(source, ManifestFormat::Toml).unwrap();
    assert!(previous_supports_hidden_restart(&prior, "--tray"));
    assert!(!previous_supports_hidden_restart(&prior, "--other"));
    prior.install.shortcuts[0].arguments = "--tray --verbose".into();
    assert!(!previous_supports_hidden_restart(&prior, "--tray"));
    prior.install.shortcuts[0].arguments = "--tray".into();
    prior.install.shortcuts[0].target = "{app}/Other.exe".into();
    assert!(!previous_supports_hidden_restart(&prior, "--tray"));
    prior.install.shortcuts[0].target = "{app}/Demo.exe".into();
    prior.install.shortcuts[0].location = ShortcutLocation::Desktop;
    assert!(!previous_supports_hidden_restart(&prior, "--tray"));
    prior.install.shortcuts.clear();
    assert!(!previous_supports_hidden_restart(&prior, "--tray"));
    prior.install.upgrade_hidden_restart_flag = Some("--tray".into());
    assert!(previous_supports_hidden_restart(&prior, "--tray"));
}

fn upgrade_restart_args(
    state: platform::UpgradeAppState,
    flag: Option<&str>,
) -> Result<Vec<String>> {
    if state == platform::UpgradeAppState::Hidden {
        flag.map(|flag| vec![flag.to_owned()])
            .ok_or_else(|| preparation_error("hidden restart state has no signed launch flag"))
    } else {
        Ok(Vec::new())
    }
}

#[test]
fn upgrade_restart_args_only_for_hidden_declared_contract() {
    use platform::UpgradeAppState::*;
    assert_eq!(
        upgrade_restart_args(Hidden, Some("--tray")).unwrap(),
        vec!["--tray".to_owned()]
    );
    assert!(upgrade_restart_args(Hidden, None).is_err());
    assert!(upgrade_restart_args(VisibleOrLegacy, Some("--tray"))
        .unwrap()
        .is_empty());
    assert!(upgrade_restart_args(NotRunning, Some("--tray"))
        .unwrap()
        .is_empty());
    assert!(upgrade_restart_args(VisibleOrLegacy, None)
        .unwrap()
        .is_empty());
}

fn update_error_after_close(error: Error, was_running: bool) -> Error {
    if was_running {
        Error::message(format!("{error}; the previously running app stayed closed. Check the recovery result before reopening it manually."))
    } else {
        error
    }
}

fn preparation_error(reason: &str) -> Error {
    Error::Validation(format!(
        "Automatic update requires review: {reason}. No installation files were changed."
    ))
}

/// Read-only discovery. The old registered package—not the incoming manifest's
/// self-declared list—is the continuity anchor. This proves same-key lineage,
/// not an independent certificate or a verified real-world publisher name.
/// One explicit migration of a previously signed current-user shortcut. An
/// already-migrated signed predecessor may retain the same alias declaration.
struct ShortcutAliasPlan {
    old_key: String,
    new_key: String,
    enabled: bool,
    rename: Option<platform::GuardedShortcutRename>,
    identity: Option<platform::ShortcutIdentity>,
}

fn shortcut_alias_contract<'a>(
    old: &'a PackageManifest,
    next: &'a PackageManifest,
) -> Result<Option<(&'a ShortcutDefinition, &'a ShortcutDefinition)>> {
    let Some(alias) = next.install.shortcut_renames.first() else {
        return Ok(None);
    };
    let new = next
        .install
        .shortcuts
        .iter()
        .find(|s| s.choice_key() == alias.key())
        .ok_or_else(|| preparation_error("shortcut alias destination definition is missing"))?;
    let prior = old
        .install
        .shortcuts
        .iter()
        .find(|s| s.choice_key() == alias.previous_key());
    let current = old
        .install
        .shortcuts
        .iter()
        .find(|s| s.choice_key() == alias.key());
    if old
        .install
        .shortcuts
        .iter()
        .filter(|s| s.choice_key().eq_ignore_ascii_case(&alias.previous_key()))
        .count()
        != (if prior.is_some() { 1 } else { 0 })
        || old
            .install
            .shortcuts
            .iter()
            .filter(|s| s.choice_key().eq_ignore_ascii_case(&alias.key()))
            .count()
            != (if current.is_some() { 1 } else { 0 })
    {
        return Err(preparation_error(
            "the signed predecessor has ambiguous shortcut definitions",
        ));
    }
    let already_migrated =
        prior.is_none() && current.is_some() && old.install.shortcut_renames.contains(alias);
    let prior = if already_migrated {
        current.unwrap()
    } else {
        prior.ok_or_else(|| {
            preparation_error("shortcut alias source is not in the verified predecessor")
        })?
    };
    // Both versions must describe the same static installed command. A link
    // moved by handle keeps its exact bytes (including icon and arguments).
    if old.package.id != next.package.id
        || old.package.name != next.package.name
        || old.package.publisher != next.package.publisher
        || (current.is_some() && !already_migrated)
        || prior.location != new.location
        || prior.target != new.target
        || prior.arguments != new.arguments
        || prior.working_dir != new.working_dir
        || prior.icon != new.icon
        || prior.condition != new.condition
        || prior.condition != appwrap_core::Condition::Always(true)
        || !appwrap_core::manifest::is_static_guarded_shortcut(new)
    {
        return Err(preparation_error(
            "shortcut alias does not preserve a single static signed command",
        ));
    }
    Ok(Some((prior, new)))
}

fn verified_shortcut_alias(
    old: &PackageManifest,
    next: &PackageManifest,
    receipt: &InstallReceipt,
    root: &Path,
) -> Result<Option<ShortcutAliasPlan>> {
    let Some((prior, new)) = shortcut_alias_contract(old, next)? else {
        return Ok(None);
    };
    if receipt.scope != "per-user"
        || !old.security.require_payload_signature
        || !next.security.require_payload_signature
    {
        return Err(preparation_error(
            "shortcut alias requires signed current-user ownership",
        ));
    }
    let old_key = prior.choice_key();
    let new_key = new.choice_key();
    let enabled = receipt
        .shortcut_choices
        .as_ref()
        .and_then(|choices| choices.get(&old_key))
        .copied()
        .ok_or_else(|| preparation_error("shortcut alias predecessor choice is not recorded"))?;
    // A recorded false choice never authorizes reading/removing a subsequently
    // created foreign link. No new Desktop integration is requested either.
    let (rename, identity) = if old_key == new_key {
        let prior_identity = receipt
            .guarded_shortcut_identities
            .get(&old_key)
            .ok_or_else(|| {
                preparation_error(
                    "the already migrated shortcut lacks its recorded ownership identity",
                )
            })?;
        if enabled {
            let identity = prior_identity.as_ref().ok_or_else(|| {
                preparation_error("the existing enabled guarded shortcut has no owned identity")
            })?;
            let owned = platform::plan_owned_shortcut_removal(root, prior, &receipt.version)?
                .ok_or_else(|| {
                    preparation_error("the already migrated shortcut is absent or changed")
                })?;
            if owned.identity != *identity {
                return Err(preparation_error(
                    "the already migrated shortcut was replaced",
                ));
            }
            (None, Some(identity.clone()))
        } else {
            if prior_identity.is_some() {
                return Err(preparation_error(
                    "disabled guarded shortcut has an unexpected identity",
                ));
            }
            (None, None)
        }
    } else if enabled {
        let plan = platform::GuardedShortcutRename::plan(root, prior, new, &receipt.version)?;
        let identity = plan.identity.clone();
        (Some(plan), Some(identity))
    } else {
        (None, None)
    };
    Ok(Some(ShortcutAliasPlan {
        old_key,
        new_key,
        enabled,
        rename,
        identity,
    }))
}

fn guarded_uninstall_identity<'a>(
    receipt: &'a InstallReceipt,
    key: &str,
) -> Result<Option<&'a platform::ShortcutIdentity>> {
    let enabled = receipt
        .shortcut_choices
        .as_ref()
        .and_then(|c| c.get(key))
        .copied()
        .ok_or_else(|| {
            preparation_error("alias shortcut selection cannot be proved for uninstall")
        })?;
    let recorded = receipt
        .guarded_shortcut_identities
        .get(key)
        .ok_or_else(|| preparation_error("alias shortcut ownership record missing"))?;
    match (enabled, recorded.as_ref()) {
        (true, Some(identity)) => Ok(Some(identity)),
        (false, None) => Ok(None),
        _ => Err(preparation_error(
            "alias shortcut selection and ownership record disagree",
        )),
    }
}

fn preserve_alias_choice(plan: &ShortcutAliasPlan, choices: &mut BTreeMap<String, bool>) {
    choices.remove(&plan.old_key);
    choices.insert(plan.new_key.clone(), plan.enabled);
}
// Only signed alias destination keys may enter the guarded choice record.
fn alias_choices(
    manifest: &PackageManifest,
    choices: &BTreeMap<String, bool>,
) -> Result<BTreeMap<String, bool>> {
    manifest
        .install
        .shortcut_renames
        .iter()
        .map(|alias| {
            let key = alias.key();
            let enabled = choices
                .get(&key)
                .copied()
                .ok_or_else(|| preparation_error("guarded shortcut choice missing"))?;
            Ok((key, enabled))
        })
        .collect()
}

fn resolved_predecessor_alias_choices(
    prior: &PackageManifest,
    incoming: &PackageManifest,
    receipt: &InstallReceipt,
) -> Result<BTreeMap<String, bool>> {
    let Some((old, new)) = shortcut_alias_contract(prior, incoming)? else {
        return Ok(BTreeMap::new());
    };
    let enabled = receipt
        .shortcut_choices
        .as_ref()
        .and_then(|choices| choices.get(&old.choice_key()))
        .copied()
        .ok_or_else(|| preparation_error("saved alias predecessor choice missing"))?;
    Ok(BTreeMap::from([(new.choice_key(), enabled)]))
}

fn require_saved_alias_choices(
    snapshot: &IntegrationSnapshot,
    expected: &BTreeMap<String, bool>,
    fresh: bool,
) -> Result<()> {
    if &snapshot.guarded_alias_choices != expected {
        return Err(preparation_error(
            "interrupted shortcut choices differ from the durable guarded transaction",
        ));
    }
    let expected_creates = expected
        .iter()
        .filter(|(_, enabled)| fresh && **enabled)
        .map(|(key, _)| key.clone())
        .collect::<BTreeSet<_>>();
    let mut actual = BTreeSet::new();
    for row in &snapshot.shortcuts {
        let key = row.definition.choice_key();
        if row.guarded_create {
            if !actual.insert(key.clone()) {
                return Err(preparation_error(
                    "saved guarded shortcut creation is duplicated",
                ));
            }
        } else if expected
            .keys()
            .any(|expected_key| expected_key.eq_ignore_ascii_case(&key))
        {
            return Err(preparation_error(
                "ordinary shortcut row overlaps the guarded destination",
            ));
        }
    }
    if actual != expected_creates {
        return Err(preparation_error(
            "saved guarded shortcut creation rows differ from the recorded choices",
        ));
    }
    Ok(())
}

fn ordinary_shortcut_allowed(manifest: &PackageManifest, definition: &ShortcutDefinition) -> bool {
    !manifest
        .install
        .shortcut_renames
        .iter()
        .any(|alias| alias.key().eq_ignore_ascii_case(&definition.choice_key()))
}

fn verify_saved_alias_snapshot(
    snapshot: &IntegrationSnapshot,
    incoming: &PackageManifest,
    incoming_overlay: &OverlayInfo,
    previous: Option<&InstallReceipt>,
    paths: &InstallPaths,
) -> Result<()> {
    if !snapshot.has_guarded_shortcuts() {
        if !incoming.install.shortcut_renames.is_empty() {
            return Err(preparation_error(
                "alias-bearing resume or rollback requires a guarded snapshot",
            ));
        }
        return Ok(());
    }
    if incoming.install.shortcut_renames.is_empty()
        || !snapshot.guarded_alias_contract
        || !incoming.security.require_payload_signature
    {
        return Err(preparation_error(
            "saved shortcut alias has no signed incoming contract",
        ));
    }
    if snapshot.shortcuts.iter().any(|row| {
        !row.guarded_create
            && incoming.install.shortcut_renames.iter().any(|a| {
                a.previous_key()
                    .eq_ignore_ascii_case(&row.definition.choice_key())
                    || a.key().eq_ignore_ascii_case(&row.definition.choice_key())
            })
    }) {
        return Err(preparation_error(
            "ordinary recovery row overlaps a guarded shortcut name",
        ));
    }
    for row in snapshot.shortcuts.iter().filter(|r| r.guarded_create) {
        if !incoming
            .install
            .shortcut_renames
            .iter()
            .any(|a| a.key() == row.definition.choice_key())
            || !incoming.install.shortcuts.contains(&row.definition)
            || platform::shortcut_path(&row.definition, InstallScope::PerUser)? != row.path
            || row.backup.is_some()
            || row.guarded_remove.is_some()
        {
            return Err(preparation_error(
                "saved guarded shortcut creation is outside the signed contract",
            ));
        }
    }
    if let Some(receipt) = previous {
        if receipt.scope != "per-user"
            || receipt.install_root != paths.root
            || receipt.uninstaller.parent() != Some(paths.state.as_path())
        {
            return Err(preparation_error(
                "saved alias predecessor scope/root changed",
            ));
        }
        let (old, _, prior_overlay) = load_verified_installer(&receipt.uninstaller, &[])?;
        verify_registered_uninstaller(
            &receipt.uninstaller,
            &paths.state,
            &receipt.uninstaller,
            &prior_overlay,
        )?;
        if prior_overlay.public_key != incoming_overlay.public_key
            || old.manifest.package.id != incoming.package.id
            || old.manifest.package.name != incoming.package.name
            || old.manifest.package.publisher != incoming.package.publisher
            || !install_journal::same_recorded_version(
                &old.manifest.package.version,
                &receipt.version,
            )
        {
            return Err(preparation_error(
                "saved alias predecessor signer or application changed",
            ));
        }
        let Some((prior, next)) = shortcut_alias_contract(&old.manifest, incoming)? else {
            return Err(preparation_error(
                "saved guarded shortcut has no matching predecessor contract",
            ));
        };
        let expected_choices =
            resolved_predecessor_alias_choices(&old.manifest, incoming, receipt)?;
        require_saved_alias_choices(snapshot, &expected_choices, false)?;
        let enabled = expected_choices[&next.choice_key()];
        if prior.choice_key() == next.choice_key() {
            // An already migrated predecessor must retain the exact owned
            // identity (or exact disabled record), not just its new name.
            verified_shortcut_alias(&old.manifest, incoming, receipt, &paths.root)?;
        }
        let expected_rename = enabled && prior.choice_key() != next.choice_key();
        if snapshot.guarded_renames.len() != (if expected_rename { 1 } else { 0 }) {
            return Err(preparation_error(
                "saved guarded rename count differs from previous choice",
            ));
        }
        for rename in &snapshot.guarded_renames {
            if &rename.old != prior || &rename.new != next {
                return Err(preparation_error(
                    "saved guarded rename definitions differ from signed packages",
                ));
            }
            rename.verify_signed_command(&paths.root, &receipt.version)?;
        }
        if snapshot.shortcuts.iter().any(|row| row.guarded_create) {
            return Err(preparation_error(
                "saved migration unexpectedly contains a fresh shortcut creation",
            ));
        }
    } else {
        if !snapshot.guarded_renames.is_empty() {
            return Err(preparation_error(
                "fresh installation has a saved predecessor rename",
            ));
        }
        let recorded = alias_choices(incoming, &snapshot.guarded_alias_choices)?;
        require_saved_alias_choices(snapshot, &recorded, true)?;
    }
    Ok(())
}
fn prepare_progress_upgrade(installer: &Path) -> Result<Option<ProgressUpgrade>> {
    let (incoming, mut incoming_reader, incoming_overlay) =
        load_verified_installer(installer, &[])?;
    let manifest = &incoming.manifest;
    let app_id = &manifest.package.id;
    let version = &manifest.package.version;
    let mut paths = InstallPaths::resolve(InstallScope::PerUser, app_id, None, version)?;
    let machine = InstallPaths::resolve(InstallScope::PerMachine, app_id, None, version)?;
    install_journal::reject_linked_path(&paths.receipt())?;
    // A machine scope or an unreadable/linked scope must not be silently chosen.
    install_journal::reject_linked_path(&machine.receipt())?;
    match fs::symlink_metadata(machine.receipt()) {
        Ok(_) => {
            return Err(preparation_error(
                "an all-users installation receipt exists; choose scope explicitly",
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context(machine.receipt()),
    }
    let Some((receipt, receipt_bytes)) =
        policy::load_validated_receipt_bytes(&paths.receipt(), app_id, None)?
    else {
        return Ok(None);
    };
    if platform::is_elevated() || receipt.scope != "per-user" || receipt.schema_version != 1 {
        return Err(preparation_error(
            "the installation is not a standard current-user transaction",
        ));
    }
    if receipt.version >= *version {
        return Err(preparation_error(
            "this installer is not newer; use repair or explicit rollback instead",
        ));
    }
    let root_case = if receipt.install_root == paths.root {
        None
    } else {
        // The existing default-root ownership proof rejects custom paths and
        // distinct case-sensitive siblings; text comparison alone cannot admit.
        Some(
            crate::retained_directory::DefaultRootCaseProof::hold(
                &receipt.install_root,
                &paths.root,
            )
            .map_err(|_| {
                preparation_error("the recorded install folder needs explicit path verification")
            })?,
        )
    };
    if receipt.name != manifest.package.name || receipt.publisher != manifest.package.publisher {
        return Err(preparation_error("application identity changed"));
    }
    paths.root.clone_from(&receipt.install_root);
    validate_install_root(&paths.root, manifest)?;
    install_journal::reject_linked_path(&paths.root)?;
    install_journal::reject_linked_path(&paths.journal())?;
    install_journal::reject_linked_path(&receipt.uninstaller)?;
    retained_install::reject_pending(&paths)?;
    if receipt.uninstaller.parent() != Some(paths.state.as_path()) {
        return Err(preparation_error(
            "the prior uninstaller is outside the recorded state folder",
        ));
    }
    let (previous, mut previous_reader, previous_overlay) =
        load_verified_installer(&receipt.uninstaller, &[])?;
    verify_registered_uninstaller(
        &receipt.uninstaller,
        &paths.state,
        &receipt.uninstaller,
        &previous_overlay,
    )?;
    platform::verify_owned_user_arp(&receipt)?;
    if previous.manifest.package.id != *app_id
        || previous.manifest.package.name != receipt.name
        || previous.manifest.package.publisher != receipt.publisher
        || !install_journal::same_recorded_version(
            &previous.manifest.package.version,
            &receipt.version,
        )
        || incoming_overlay.public_key != previous_overlay.public_key
    {
        return Err(preparation_error(
            "the installed package and incoming installer do not have the same identity and signer",
        ));
    }
    let journal = InstallJournal::load(paths.journal())?
        .ok_or_else(|| preparation_error("the predecessor journal is missing"))?;
    if !terminal_journal_matches(&journal, app_id, &paths)
        || journal.stage != JournalStage::Complete
    {
        return Err(preparation_error(
            "the predecessor does not have a completed installation journal",
        ));
    }
    install_journal::select_attempt(
        Some(journal),
        &paths,
        Some(&receipt),
        app_id,
        version,
        InstallScope::PerUser,
        false,
    )?;
    if !manifest.install.shortcut_renames.is_empty() {
        legacy_alias_fence::admit_history(
            &paths,
            Some(&receipt),
            manifest,
            &incoming_overlay,
            false,
        )?;
    }
    let old = &previous.manifest;
    // Only the simple, owned desktop installer path is admitted. New external
    // side effects, scripts, plugins, prerequisite or migration consent need a
    // normal explicit wizard and are not hidden by an automatic update.
    for m in [old, manifest] {
        if !m.actions.is_empty()
            || !m.plugins.is_empty()
            || !m.prerequisites.is_empty()
            || !m.services.is_empty()
            || !m.firewall.is_empty()
            || !m.registry.is_empty()
            || !m.environment.is_empty()
            || !m.associations.is_empty()
            || m.migration.crimson_install.is_some()
            || m.security.hardware_binding.is_some()
        {
            return Err(preparation_error(
                "this package requires integration, prerequisite, migration or action review",
            ));
        }
    }
    if old.install.retain_on_uninstall != manifest.install.retain_on_uninstall {
        return Err(preparation_error(
            "the retained user-data definition changed",
        ));
    }
    let license_accepted = if !manifest.package.license.require_acceptance {
        true
    } else {
        let (Some(old_file), Some(new_file)) =
            (&old.package.license.file, &manifest.package.license.file)
        else {
            return Err(preparation_error("the license needs explicit acceptance"));
        };
        if !receipt.license_accepted
            || !old.package.license.require_acceptance
            || old.package.license.name != manifest.package.license.name
        {
            return Err(preparation_error("the license needs explicit acceptance"));
        }
        let old_path = asset_archive_path(old_file)?;
        let new_path = asset_archive_path(new_file)?;
        let old_bytes = previous_reader.read_file_with_limit(&old_path, None, 1024 * 1024)?;
        let new_bytes = incoming_reader.read_file_with_limit(&new_path, None, 1024 * 1024)?;
        if old_bytes != new_bytes {
            return Err(preparation_error("the license text changed"));
        }
        true
    };
    let evaluation = runtime_context()?.evaluation;
    let components = receipt
        .component_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    let old_plan = create_plan(old, &evaluation, Some(&components))?;
    let new_plan = create_plan(manifest, &evaluation, Some(&components))?;
    if old_plan.components != components || new_plan.components != components {
        return Err(preparation_error("component selection changed"));
    }
    // Verify the old signed inventory and reject unknown linked or foreign
    // entries, including data not explicitly declared retained. The updater
    // can preserve known app data; it cannot claim to own all unknown files.
    let inventory = crate::uninstall_ownership::build_inventory(&old_plan, &previous_reader)?;
    let new_inventory = crate::uninstall_ownership::build_inventory(&new_plan, &incoming_reader)?;
    if inventory
        .keys()
        .any(|path| !new_inventory.contains_key(path))
    {
        return Err(preparation_error(
            "the new package removes installed files and needs explicit review",
        ));
    }
    let retention = crate::uninstall_ownership::Retention {
        directories: old
            .install
            .retain_on_uninstall
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect(),
        ..Default::default()
    };
    let proof = crate::uninstall_ownership::inspect(&paths.root, &inventory, &retention)?;
    if proof.files.len() != inventory.len() {
        return Err(preparation_error(
            "the installed signed inventory is incomplete",
        ));
    }
    // Resolve actual previous links even for receipts written before preference
    // recording. A different target or arguments must never be overwritten.
    let alias = verified_shortcut_alias(old, manifest, &receipt, &paths.root)?;
    let mut previous_choices = BTreeMap::new();
    for shortcut in &old.install.shortcuts {
        if alias
            .as_ref()
            .is_some_and(|p| p.old_key == shortcut.choice_key())
        {
            continue;
        }
        let actual = platform::installed_shortcut_choice(&paths.root, shortcut, &receipt.version)?;
        let key = shortcut.choice_key();
        let remembered = receipt
            .shortcut_choices
            .as_ref()
            .and_then(|choices| choices.get(&key))
            .copied();
        if remembered.is_some_and(|value| value != actual) {
            return Err(preparation_error(
                "an installed shortcut was changed since setup; review current options explicitly",
            ));
        }
        if actual {
            if let Some(next) = manifest
                .install
                .shortcuts
                .iter()
                .find(|row| row.choice_key() == key)
            {
                if shortcut.target != next.target
                    || shortcut.arguments != next.arguments
                    || shortcut.working_dir != next.working_dir
                {
                    return Err(preparation_error(
                        "an enabled shortcut would target a different command",
                    ));
                }
            }
        }
        previous_choices.insert(key, actual);
    }
    if let Some(plan) = &alias {
        preserve_alias_choice(plan, &mut previous_choices);
    }
    // Previously absent definitions are never silently enabled. If an existing
    // shortcut is no longer declared, keep this narrow update manual rather than
    // silently leave or delete an obsolete Windows integration.
    if previous_choices.iter().any(|(key, enabled)| {
        *enabled
            && !manifest
                .install
                .shortcuts
                .iter()
                .any(|row| row.choice_key() == *key)
    }) {
        return Err(preparation_error(
            "an existing shortcut definition was removed",
        ));
    }
    let shortcuts = effective_shortcut_choices(manifest, &BTreeMap::new(), Some(&previous_choices));
    if old.package.main_executable != manifest.package.main_executable {
        return Err(preparation_error(
            "the application's main executable changed",
        ));
    }
    let previous_main = old.package.main_executable.clone();
    let hidden_restart_flag = manifest.install.upgrade_hidden_restart_flag.clone();
    if let Some(flag) = hidden_restart_flag.as_deref() {
        // The incoming signed contract also needs a verified previous launch form
        // for recovery before the payload is touched. An exact signed startup
        // target/flag is sufficient for older compatible packages, not a registry
        // shortcut or an observed command line.
        if !previous_supports_hidden_restart(old, flag) {
            return Err(preparation_error(
                "the predecessor has no matching signed hidden-start contract",
            ));
        }
    }
    if let Some(executable) = &previous_main {
        let target = platform::resolve_target(
            &paths.root,
            executable,
            &receipt.version,
            evaluation.architecture,
        )?;
        let canonical_root = fs::canonicalize(&paths.root).context(&paths.root)?;
        let relative = target
            .strip_prefix(&canonical_root)
            .map_err(|_| {
                preparation_error("the previous main entry point is outside its install folder")
            })?
            .to_string_lossy()
            .replace('\\', "/");
        let signed = inventory.get(&relative).ok_or_else(|| {
            preparation_error("the previous main executable is not in its signed inventory")
        })?;
        if !new_inventory.contains_key(&relative) {
            return Err(preparation_error(
                "the new package does not include the main executable",
            ));
        }
        crate::uninstall_ownership::verify_file(&target, &relative, *signed)?;
    }
    if let Some(proof) = root_case {
        proof.recheck()?;
    }
    Ok(Some(ProgressUpgrade {
        request: InstallRequest {
            installer: installer.to_owned(),
            install_root: Some(paths.root),
            scope: Some(InstallScope::PerUser),
            components: Some(components),
            shortcuts,
            update: true,
            launch: false,
            no_launch: true,
            trusted_keys: vec![*previous_overlay.public_key.as_bytes()],
            license_accepted,
            ..InstallRequest::default()
        },
        receipt_hash: appwrap_core::integrity::sha256(&receipt_bytes),
        incoming_identity: appwrap_core::integrity::sha256(&incoming_overlay.signature_message()),
        previous_version: receipt.version,
        previous_main,
        close_window_class: manifest.install.upgrade_close_window_class.clone(),
        hidden_restart_flag,
        guarded_choice: alias
            .as_ref()
            .map(|p| (p.new_key.clone(), p.identity.clone())),
        shortcut_rename: alias.and_then(|p| p.rename),
    }))
}

/// A manual review can display known previous choices without authorizing an
/// unattended action. Verify the old receipt, registered package and observed
/// links; omit all unproved preferences rather than inventing previous values.
fn previous_install_preferences(installer: &Path) -> Result<Option<PreviousInstallPreferences>> {
    let incoming = load_installer(installer, &[])?;
    let manifest = &incoming.manifest;
    let app_id = &manifest.package.id;
    let mut paths = InstallPaths::resolve(
        InstallScope::PerUser,
        app_id,
        None,
        &manifest.package.version,
    )?;
    let machine = InstallPaths::resolve(
        InstallScope::PerMachine,
        app_id,
        None,
        &manifest.package.version,
    )?;
    install_journal::reject_linked_path(&paths.receipt())?;
    install_journal::reject_linked_path(&machine.receipt())?;
    if fs::symlink_metadata(machine.receipt()).is_ok() {
        return Ok(None);
    }
    let Some(receipt) = policy::load_validated_receipt(&paths.receipt(), app_id, None)? else {
        return Ok(None);
    };
    if receipt.scope != "per-user"
        || receipt.schema_version != 1
        || receipt.name != manifest.package.name
        || receipt.publisher != manifest.package.publisher
    {
        return Ok(None);
    }
    let root_case = if receipt.install_root == paths.root {
        None
    } else {
        Some(crate::retained_directory::DefaultRootCaseProof::hold(
            &receipt.install_root,
            &paths.root,
        )?)
    };
    paths.root = receipt.install_root.clone();
    install_journal::reject_linked_path(&paths.root)?;
    install_journal::reject_linked_path(&paths.journal())?;
    install_journal::reject_linked_path(&receipt.uninstaller)?;
    if receipt.uninstaller.parent() != Some(paths.state.as_path()) {
        return Ok(None);
    }
    let (previous, _, overlay) = load_verified_installer(&receipt.uninstaller, &[])?;
    verify_registered_uninstaller(
        &receipt.uninstaller,
        &paths.state,
        &receipt.uninstaller,
        &overlay,
    )?;
    platform::verify_owned_user_arp(&receipt)?;
    if previous.manifest.package.id != *app_id
        || previous.manifest.package.name != receipt.name
        || previous.manifest.package.publisher != receipt.publisher
        || !install_journal::same_recorded_version(
            &previous.manifest.package.version,
            &receipt.version,
        )
    {
        return Ok(None);
    }
    let Some(journal) = InstallJournal::load(paths.journal())? else {
        return Ok(None);
    };
    if !terminal_journal_matches(&journal, app_id, &paths)
        || journal.stage != JournalStage::Complete
    {
        return Ok(None);
    }
    install_journal::select_attempt(
        Some(journal),
        &paths,
        Some(&receipt),
        app_id,
        &manifest.package.version,
        InstallScope::PerUser,
        false,
    )?;
    let alias = if manifest.install.shortcut_renames.is_empty() {
        None
    } else {
        let (_, _, incoming_overlay) = load_verified_installer(installer, &[])?;
        if incoming_overlay.public_key != overlay.public_key {
            return Err(preparation_error(
                "shortcut rename cannot change the verified predecessor signer",
            ));
        }
        verified_shortcut_alias(&previous.manifest, manifest, &receipt, &paths.root)?
    };
    let mut observed = BTreeMap::new();
    for row in &previous.manifest.install.shortcuts {
        if alias
            .as_ref()
            .is_some_and(|p| p.old_key == row.choice_key())
        {
            continue;
        }
        // Preserve independent known choices even if one link cannot be read
        // or belongs to another app. Unknown legacy choices remain opt-in.
        observed.insert(
            row.choice_key(),
            reviewed_shortcut_choice(
                platform::installed_shortcut_choice(&paths.root, row, &receipt.version),
                receipt
                    .shortcut_choices
                    .as_ref()
                    .and_then(|choices| choices.get(&row.choice_key()))
                    .copied(),
            ),
        );
    }
    if let Some(proof) = root_case {
        proof.recheck()?;
    }
    if let Some(plan) = &alias {
        preserve_alias_choice(plan, &mut observed);
    }
    let shortcuts = effective_shortcut_choices(manifest, &BTreeMap::new(), Some(&observed));
    let selected = receipt.component_ids.into_iter().collect::<BTreeSet<_>>();
    let components = manifest
        .components
        .iter()
        .filter(|component| component.required || selected.contains(&component.id))
        .map(|component| component.id.clone())
        .collect();
    Ok(Some(PreviousInstallPreferences {
        directory: paths.root,
        components,
        shortcuts,
    }))
}

pub fn review_progress_upgrade(installer: &Path) -> UpgradeReview {
    match prepare_progress_upgrade(installer) {
        Ok(None) => UpgradeReview::Fresh,
        Ok(Some(ready)) => UpgradeReview::Ready {
            previous_version: ready.previous_version,
            directory: ready.request.install_root.expect("verified upgrade root"),
            components: ready.request.components.unwrap_or_default(),
            shortcuts: ready.request.shortcuts,
            offer: UpgradeOffer {
                incoming_identity: ready.incoming_identity,
                receipt_hash: ready.receipt_hash,
            },
        },
        Err(error) => UpgradeReview::ReviewRequired {
            reason: error.to_string(),
            previous: previous_install_preferences(installer).unwrap_or(None),
        },
    }
}

pub fn progress_upgrade(
    installer: &Path,
    offer: UpgradeOffer,
    sink: &dyn EventSink,
) -> Result<InstallSummary> {
    let prepared = prepare_progress_upgrade(installer)?
        .ok_or_else(|| preparation_error("no existing installation was found"))?;
    if prepared.incoming_identity != offer.incoming_identity
        || prepared.receipt_hash != offer.receipt_hash
    {
        return Err(preparation_error(
            "the incoming signed package or previous receipt changed after the desktop review",
        ));
    }
    // The same proof is repeated under the transaction mutex before backup or
    // stopping any process. A stale UI result cannot authorize installation.
    install_inner(prepared.request.clone(), sink, Some(&prepared), false)
}

pub fn install(request: InstallRequest, sink: &dyn EventSink) -> Result<InstallSummary> {
    install_inner(request, sink, None, false)
}

pub fn desktop_install(request: InstallRequest, sink: &dyn EventSink) -> Result<InstallSummary> {
    install_inner(request, sink, None, true)
}

fn install_inner(
    request: InstallRequest,
    sink: &dyn EventSink,
    progress: Option<&ProgressUpgrade>,
    desktop_manual: bool,
) -> Result<InstallSummary> {
    let mut profiler = Profiler::default();
    profiler.start();
    validate_request(&request)?;
    if request.retained_evidence.is_some() {
        return retained_install::install(&request, sink);
    }
    let mode = ExecutionMode::for_request(request.simulate);
    let dry_run = mode.is_dry_run();
    let executor = from_mode(mode);
    executor.set_step("verify");
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: "Verifying installer signature and archive".into(),
    });
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    // One verified archive/manifest view for the complete transaction. Bind the
    // automatic review to the signed runtime, archive and manifest identity,
    // not just the same publisher key or the file name.
    let (loaded, reader, overlay) = profiler.measure("verify", 1, || {
        load_verified_installer(&request.installer, &request.trusted_keys)
    })?;
    if let Some(expected) = progress {
        if appwrap_core::integrity::sha256(&overlay.signature_message())
            != expected.incoming_identity
        {
            return Err(preparation_error(
                "the incoming signed package changed after discovery",
            ));
        }
    }
    sink.emit(InstallEvent::Trust {
        trusted: loaded.trusted,
        key_id: loaded.key_id.clone(),
        public_key: loaded.public_key.clone(),
    });
    if loaded.manifest.security.require_payload_signature
        && !loaded.trusted
        && !request.allow_untrusted
    {
        return Err(Error::Validation(if request.silent {
            "silent installation refuses an untrusted payload signer".into()
        } else {
            "the payload signer is not pinned; verify the publisher key and explicitly allow this signer".into()
        }));
    }
    if loaded.manifest.package.license.require_acceptance && !request.license_accepted && !dry_run {
        return Err(Error::Validation(
            "this package requires license acceptance; pass --accept-license or confirm in the installer UI".into(),
        ));
    }

    let cipher = match &loaded.manifest.security.hardware_binding {
        Some(binding) => Some(hardware_key(
            binding,
            &platform::hardware_id()?,
            request.hardware_secret.as_deref(),
        )?),
        None => None,
    };
    profiler.measure_bytes(
        "verify_archive",
        std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1),
        fs::metadata(&request.installer)
            .context(&request.installer)?
            .len(),
        || reader.verify(cipher.as_ref(), None),
    )?;

    let scope = request
        .scope
        .unwrap_or(loaded.manifest.install.default_scope);
    let mut request = request;
    request.scope = Some(scope);

    // --- Same-app CrimsonInstall adoption (explicit and verified) ----------
    // A package that declares [migration.crimson_install] may be the same
    // application as an existing CrimsonInstall installation. In that case
    // the supported default folder is adopted in place (scope,
    // data, associations and shortcuts are kept) instead of installing a
    // duplicate copy elsewhere. Nothing about the unknown-folder receipt
    // check is relaxed: rejected or absent candidates change nothing here.
    let mut migration_adoption: Option<migration::CrimsonInstallCandidate> = None;
    if let Some(declaration) = &loaded.manifest.migration.crimson_install {
        if dry_run {
            sink.emit(InstallEvent::Log {
                level: "info".into(),
                message: format!(
                    "This package can adopt an existing CrimsonInstall installation of '{}'. Adoption is detected during a live install; a dry-run cannot read the live registry or files.",
                    declaration.program_name
                ),
            });
        } else {
            match migration::probe_crimson_install(executor.as_ref(), declaration) {
                migration::CrimsonInstallProbe::NotFound => {}
                migration::CrimsonInstallProbe::Present(candidate) => {
                    migration::require_removable_adoption(
                        &candidate,
                        scope,
                        &loaded.manifest.package.id,
                        &loaded.manifest.package.version,
                    )?;
                    if let Some(requested) = &request.install_root {
                        if !matches_crimson_destination(
                            requested,
                            &candidate.install_dir,
                            &loaded.manifest.package.id,
                            &loaded.manifest.package.version,
                        )? {
                            return Err(Error::Validation(format!(
                                "this machine already has a CrimsonInstall installation of {} at {}. Choose that folder in Setup, or use --dir {} on the command line.",
                                declaration.program_name,
                                candidate.install_dir.display(),
                                candidate.install_dir.display()
                            )));
                        }
                    }
                    let install_dir = candidate.install_dir.display().to_string();
                    request.install_root = Some(candidate.install_dir.clone());
                    // Adoption upgrades the existing copy in place.
                    request.update = true;
                    let preview = candidate.preview();
                    sink.emit(InstallEvent::Log {
                        level: "warning".into(),
                        message: format!(
                            "Adopting the existing CrimsonInstall installation of {} at {install_dir} — it will be upgraded in place; nothing is copied to a new location.",
                            declaration.program_name
                        ),
                    });
                    for item in &preview.keeps {
                        sink.emit(InstallEvent::Log {
                            level: "info".into(),
                            message: format!("  keeps: {item}"),
                        });
                    }
                    for item in &preview.removes {
                        sink.emit(InstallEvent::Log {
                            level: "info".into(),
                            message: format!("  removes: {item}"),
                        });
                    }
                    sink.emit(InstallEvent::Log {
                        level: "info".into(),
                        message: format!("  rollback: {}", preview.rollback),
                    });
                    migration_adoption = Some(*candidate);
                }
                migration::CrimsonInstallProbe::Rejected { reasons } => {
                    sink.emit(InstallEvent::Log {
                        level: "warning".into(),
                        message: format!(
                            "A CrimsonInstall installation of '{}' was found but could not be verified; it will NOT be adopted or overwritten:\n- {}",
                            declaration.program_name,
                            reasons.join("\n- ")
                        ),
                    });
                }
            }
        }
    }

    request.install_root = Some(
        request
            .install_root
            .clone()
            .or_else(|| {
                appwrap_core::paths::default_install_root(
                    scope,
                    &loaded.manifest.package.id,
                    &loaded.manifest.package.version,
                )
                .ok()
            })
            .ok_or_else(|| Error::message("the default installation directory is unavailable"))?,
    );
    let elevated = platform::is_elevated();
    if !loaded.manifest.install.shortcut_renames.is_empty() {
        if scope != InstallScope::PerUser
            || migration_adoption.is_some()
            || (!dry_run && platform::is_elevated())
        {
            return Err(preparation_error(
                "shortcut rename requires an ordinary signed current-user install",
            ));
        }
        for alias in &loaded.manifest.install.shortcut_renames {
            if request.shortcuts.contains_key(&alias.name)
                || request.shortcuts.contains_key(&alias.previous_name)
            {
                return Err(preparation_error(
                    "use location-qualified shortcut choice keys for an aliased name",
                ));
            }
        }
    }
    if scope == InstallScope::PerMachine && !elevated {
        return Err(Error::ElevationRequired);
    }
    let mut runtime_context = runtime_context()?;
    runtime_context.evaluation.per_machine = scope == InstallScope::PerMachine;
    // Admit the exact user-selected dependency closure before resolving or
    // securing installer state, acquiring the instance lock, or copying data.
    let plan = create_install_plan(
        &loaded.manifest,
        &runtime_context.evaluation,
        request.components.as_ref(),
    )?;
    let paths = InstallPaths::resolve(
        scope,
        &loaded.manifest.package.id,
        request.install_root.as_deref(),
        &loaded.manifest.package.version,
    )?;
    validate_install_root(&paths.root, &loaded.manifest)?;
    request.install_root = Some(paths.root.clone());
    // Lock down per-machine state before the journal or receipt in it is
    // trusted: a standard user can pre-create folders under %ProgramData%.
    executor.secure_state(&paths)?;
    let _mutex = platform::acquire_instance_mutex(
        &loaded.manifest.package.id,
        scope == InstallScope::PerMachine,
    )?;
    retained_install::reject_pending(&paths)?;
    if let Some(expected) = progress {
        let current = prepare_progress_upgrade(&request.installer)?
            .ok_or_else(|| preparation_error("the predecessor disappeared"))?;
        if current.receipt_hash != expected.receipt_hash
            || current.incoming_identity != expected.incoming_identity
            || current.request.install_root != request.install_root
            || current.request.components != request.components
            || current.request.shortcuts != request.shortcuts
            || current.request.trusted_keys != request.trusted_keys
            || current.previous_main != expected.previous_main
            || current.close_window_class != expected.close_window_class
            || current.hidden_restart_flag != expected.hidden_restart_flag
            || current.shortcut_rename != expected.shortcut_rename
            || current.guarded_choice != expected.guarded_choice
        {
            return Err(preparation_error(
                "the previous installation changed after discovery",
            ));
        }
    }
    let mut health = HealthMonitor::default();
    health.start();
    install_journal::reject_linked_path(&paths.journal())?;
    install_journal::reject_linked_path(&paths.receipt())?;
    let (native_receipt, native_receipt_bytes) =
        policy::load_validated_receipt_bytes(&paths.receipt(), &loaded.manifest.package.id, None)?
            .map_or((None, None), |(receipt, bytes)| {
                (Some(receipt), Some(bytes))
            });
    if !dry_run {
        if let Some(receipt) = native_receipt.as_ref() {
            platform::verify_namespaced_arp(receipt)?;
        }
    }
    let namespaced_arp = native_receipt
        .as_ref()
        .map(|receipt| receipt.namespaced_arp)
        .unwrap_or_else(|| {
            migration_adoption.as_ref().is_some_and(|candidate| {
                candidate
                    .program_name
                    .eq_ignore_ascii_case(&loaded.manifest.package.id)
            })
        });
    let arp_name =
        appwrap_core::journal::uninstall_key_name(&loaded.manifest.package.id, namespaced_arp);
    let legacy_registration = if let Some(candidate) = &migration_adoption {
        if native_receipt.is_some() {
            return Err(Error::Validation(
                "Both a legacy installation and an AppWrap receipt exist. No migration was attempted.".into(),
            ));
        }
        Some(crate::migration_registration::LegacyRegistration::capture(
            candidate, &arp_name,
        )?)
    } else {
        None
    };
    // A live legacy probe and captured registration, not a journal or an
    // on-disk synthetic receipt, prove the predecessor of a rolled-back migration.
    let verified_legacy_receipt = migration_adoption
        .as_ref()
        .map(|candidate| candidate.previous_receipt(&loaded.manifest.package.id));
    let previous_version = native_receipt
        .as_ref()
        .or(verified_legacy_receipt.as_ref())
        .map(|receipt| receipt.version.clone());
    let existing_journal = InstallJournal::load(paths.journal())?;
    let admission_receipt = install_journal::receipt_for_retry(
        existing_journal.as_ref(),
        native_receipt.as_ref(),
        verified_legacy_receipt.as_ref(),
        request.resume,
    );
    let mut journal = install_journal::select_attempt(
        existing_journal,
        &paths,
        admission_receipt,
        &loaded.manifest.package.id,
        &loaded.manifest.package.version,
        scope,
        request.resume,
    )?
    .unwrap_or_else(|| {
        InstallJournal::new(
            &loaded.manifest.package.id,
            loaded.manifest.package.version.clone(),
            previous_version,
            paths.root.clone(),
            paths.staging.clone(),
            paths.state.join("integration-before.json"),
        )
    });
    // Resume must not turn a partially installed root into its own backup.
    // The original snapshot, receipt bytes and uninstaller identity travel
    // together in the version sidecar, independently of the live receipt.
    let mut resumed_snapshot = None;
    let mut resumed_bytes = None;
    let mut root_backup = None;
    let previous_receipt = if request.resume {
        if migration_adoption.is_some() {
            return Err(Error::Validation(
                "A migration cannot resume without verifying its original installation.".into(),
            ));
        }
        if let Some(version) = &journal.previous_version {
            let backup = paths.version_backup(version);
            install_journal::reject_linked_path(&backup)?;
            if !backup.is_dir() {
                return Err(Error::Validation(
                    "The original upgrade backup is missing. AppWrap did not resume.".into(),
                ));
            }
            let snapshot = backup_metadata::load(&backup)?;
            let (prior, bytes) = backup_metadata::load_predecessor(&backup)?;
            if prior.app_id != loaded.manifest.package.id
                || prior.scope != scope.label()
                || prior.install_root != paths.root
                || !install_journal::same_recorded_version(&prior.version, version)
                || snapshot.arp.as_ref().is_none_or(|receipt| {
                    receipt.app_id != prior.app_id
                        || receipt.scope != prior.scope
                        || receipt.install_root != prior.install_root
                        || receipt.uninstaller != prior.uninstaller
                        || !install_journal::same_recorded_version(&receipt.version, version)
                })
            {
                return Err(Error::Validation(
                    "The saved upgrade and interrupted transaction do not match. Recovery files were preserved.".into(),
                ));
            }
            resumed_snapshot = Some(snapshot);
            resumed_bytes = Some(bytes);
            root_backup = Some(backup);
            Some(prior)
        } else {
            // An unreceipted directory may now contain user files. A journal
            // alone cannot authorize deleting it during a failed retry.
            if paths.root.try_exists().context(&paths.root)? || native_receipt.is_some() {
                return Err(Error::Validation(
                    "A new installation appeared at the interrupted destination. Review it before retrying.".into(),
                ));
            }
            if !matches!(
                journal.stage,
                JournalStage::Prepared | JournalStage::Extracting
            ) {
                install_journal::reject_linked_path(&journal.registry_backup)?;
                let snapshot = IntegrationSnapshot::load(&journal.registry_backup)?;
                if snapshot.arp.is_some() {
                    return Err(Error::Validation(
                        "The interrupted install has an unexpected predecessor.".into(),
                    ));
                }
                resumed_snapshot = Some(snapshot);
            }
            None
        }
    } else {
        match &migration_adoption {
            // A verified CrimsonInstall installation is the "previous
            // installation" to upgrade: the folder is backed up before any
            // payload is written, exactly like an AppWrap-to-AppWrap upgrade.
            Some(candidate) => Some(candidate.previous_receipt(&loaded.manifest.package.id)),
            None => native_receipt,
        }
    };
    let legacy_fence_required = if !loaded.manifest.install.shortcut_renames.is_empty() && !dry_run
    {
        legacy_alias_fence::admit_history(
            &paths,
            previous_receipt.as_ref(),
            &loaded.manifest,
            &overlay,
            request.resume,
        )?
    } else {
        false
    };
    if request.resume
        && !loaded.manifest.install.shortcut_renames.is_empty()
        && previous_receipt.is_some()
    {
        // A resume may carry the durable rename snapshot. Never reconstruct
        // a true migration from names alone after the old payload was moved.
        if resumed_snapshot.is_none() {
            return Err(preparation_error(
                "shortcut rename resume needs its durable integration snapshot",
            ));
        }
    }
    if let Some(prior) = &previous_receipt {
        // Older runtimes cannot safely reinterpret a guarded ownership record.
        // Require the same signed alias declaration on subsequent updates.
        if prior.guarded_shortcut_identities.keys().any(|key| {
            !loaded
                .manifest
                .install
                .shortcut_renames
                .iter()
                .any(|a| a.key() == *key)
        }) {
            return Err(preparation_error(
                "the guarded shortcut declaration cannot be removed by this runtime",
            ));
        }
    }
    let root_existed = root_backup.is_some() || paths.root.exists();
    if !loaded.manifest.install.shortcut_renames.is_empty()
        && previous_receipt.is_some()
        && !root_existed
    {
        return Err(preparation_error(
            "shortcut alias predecessor receipt exists without its install root",
        ));
    }
    let mut manual_previous_entry: Option<(String, Version)> = None;
    let mut manual_removals = Vec::new();
    let mut shortcut_renames = progress
        .and_then(|p| p.shortcut_rename.clone())
        .into_iter()
        .collect::<Vec<_>>();
    let mut guarded_choices = progress
        .and_then(|p| p.guarded_choice.clone())
        .into_iter()
        .collect::<BTreeMap<_, _>>();
    if let Some(snapshot) = &resumed_snapshot {
        verify_saved_alias_snapshot(
            snapshot,
            &loaded.manifest,
            &overlay,
            previous_receipt.as_ref(),
            &paths,
        )?;
        if !shortcut_renames.is_empty() {
            return Err(preparation_error(
                "shortcut rename resume has conflicting discovery proof",
            ));
        }
        shortcut_renames = snapshot.guarded_renames.clone();
        for rename in &shortcut_renames {
            guarded_choices.insert(rename.new.choice_key(), Some(rename.identity.clone()));
        }
        if let Some(prior) = &previous_receipt {
            for (key, id) in &prior.guarded_shortcut_identities {
                guarded_choices.insert(key.clone(), id.clone());
            }
        }
        for rename in &shortcut_renames {
            if !loaded.manifest.install.shortcut_renames.iter().any(|a| {
                a.previous_key() == rename.old.choice_key() && a.key() == rename.new.choice_key()
            }) {
                return Err(preparation_error(
                    "saved shortcut rename is outside the signed alias contract",
                ));
            }
            rename.verify_restore()?;
        }
    }
    let mut manual_observed_choices = None;
    let backup_version = if root_existed && !request.resume {
        let receipt = previous_receipt.as_ref().ok_or_else(|| {
            Error::Validation(
                "the installation folder has no AppWrap receipt; refusing to overwrite it".into(),
            )
        })?;
        if receipt.install_root != paths.root || receipt.scope != scope.label() {
            return Err(Error::Validation(
                "the existing receipt points to a different installation folder or scope".into(),
            ));
        }
        if (desktop_manual || !loaded.manifest.install.shortcut_renames.is_empty())
            && migration_adoption.is_none()
            && !dry_run
            && progress.is_none()
            && receipt.scope == "per-user"
        {
            install_journal::reject_linked_path(&receipt.uninstaller)?;
            if receipt.uninstaller.parent() != Some(paths.state.as_path()) {
                return Err(preparation_error(
                    "the prior registered uninstaller is outside its recorded state",
                ));
            }
            let (previous_loaded, _, previous_overlay) =
                load_verified_installer(&receipt.uninstaller, &[])?;
            if previous_loaded.manifest.package.id != receipt.app_id
                || !install_journal::same_recorded_version(
                    &previous_loaded.manifest.package.version,
                    &receipt.version,
                )
            {
                return Err(preparation_error(
                    "the previous registered package identity changed",
                ));
            }
            manual_previous_entry = previous_loaded
                .manifest
                .package
                .main_executable
                .clone()
                .map(|exe| (exe, receipt.version.clone()));
            verify_registered_uninstaller(
                &receipt.uninstaller,
                &paths.state,
                &receipt.uninstaller,
                &previous_overlay,
            )?;
            if previous_overlay.public_key != overlay.public_key
                && !request.trusted_keys.contains(overlay.public_key.as_bytes())
            {
                return Err(Error::Validation("The package signer changed. Obtain the new public key independently and verify it before explicitly installing the update.".into()));
            }
            platform::verify_owned_user_arp(receipt)?;
            if previous_loaded.manifest.package.name != receipt.name
                || previous_loaded.manifest.package.publisher != receipt.publisher
            {
                return Err(preparation_error(
                    "the previous shortcut owner identity changed",
                ));
            }
            if !loaded.manifest.install.shortcut_renames.is_empty()
                && previous_overlay.public_key != overlay.public_key
            {
                return Err(preparation_error(
                    "shortcut rename cannot change the predecessor signer",
                ));
            }
            let alias = verified_shortcut_alias(
                &previous_loaded.manifest,
                &loaded.manifest,
                receipt,
                &paths.root,
            )?;
            if let Some(plan) = &alias {
                let explicit = if desktop_manual {
                    explicit_desktop_shortcut_choices(&request)
                } else {
                    request.shortcuts.clone()
                };
                if explicit
                    .get(&plan.new_key)
                    .is_some_and(|v| *v != plan.enabled)
                    || (plan.old_key != plan.new_key && explicit.contains_key(&plan.old_key))
                {
                    return Err(preparation_error("complete the shortcut rename with its prior choice before changing that choice"));
                }
            }
            let mut observed = BTreeMap::new();
            // Prefill actual known or remembered choices independently. The
            // UI sends every value for review, but only actual interactions
            // can override these prior choices or authorize removal.
            for shortcut in &previous_loaded.manifest.install.shortcuts {
                if alias
                    .as_ref()
                    .is_some_and(|p| p.old_key == shortcut.choice_key())
                {
                    continue;
                }
                let choice = shortcut.choice_key();
                let remembered = receipt
                    .shortcut_choices
                    .as_ref()
                    .and_then(|choices| choices.get(&choice))
                    .copied();
                let explicitly_unchecked = request.explicit_shortcut_changes.contains(&choice)
                    && request.shortcuts.get(&choice) == Some(&false);
                let inspected =
                    platform::installed_shortcut_choice(&paths.root, shortcut, &receipt.version);
                if inspected.is_err()
                    && !explicitly_unchecked
                    && (remembered == Some(true)
                        || (request.explicit_shortcut_changes.contains(&choice)
                            && request.shortcuts.get(&choice) == Some(&true)))
                {
                    return Err(Error::Validation(format!("The previous shortcut '{}' is customized or could not be verified. Uncheck it or resolve it before Setup continues; it was not changed.", shortcut.name)));
                }
                observed.insert(choice, reviewed_shortcut_choice(inspected, remembered));
                // A remembered false choice excludes later user-created links;
                // an unchecked default alone must never authorize deletion.
                if !explicitly_unchecked || remembered == Some(false) {
                    continue;
                }
                if let Some(removal) =
                    platform::plan_owned_shortcut_removal(&paths.root, shortcut, &receipt.version)?
                {
                    manual_removals.push(removal);
                } else if platform::shortcut_path(shortcut, scope)?.exists() {
                    sink.emit(InstallEvent::Log { level: "warning".into(), message: format!("The unchecked shortcut '{}' is customized or belongs to another app and was left untouched.", shortcut.name) });
                }
            }
            if let Some(plan) = alias {
                preserve_alias_choice(&plan, &mut observed);
                guarded_choices.insert(plan.new_key.clone(), plan.identity.clone());
                shortcut_renames.extend(plan.rename);
            }
            manual_observed_choices = Some(observed);
        }
        if receipt.version > loaded.manifest.package.version {
            return Err(Error::Validation("A newer version is already installed. Use the explicit rollback function instead of downgrading with Setup.".into()));
        }
        if !request.update && receipt.version == loaded.manifest.package.version {
            return Err(Error::Validation(
                "this version is already installed; use update mode or uninstall it first".into(),
            ));
        }
        Some(&receipt.version)
    } else {
        None
    };
    // Derive the intended choices before stopping a running predecessor or
    // staging payload bytes. Fresh alias destinations must be absent.
    let before_choices = manual_observed_choices.as_ref().or_else(|| {
        previous_receipt
            .as_ref()
            .and_then(|r| r.shortcut_choices.as_ref())
    });
    let before_requested = if desktop_manual && progress.is_none() && before_choices.is_some() {
        explicit_desktop_shortcut_choices(&request)
    } else {
        request.shortcuts.clone()
    };
    let before_effective =
        effective_shortcut_choices(&loaded.manifest, &before_requested, before_choices);
    let guarded_create_keys = if previous_receipt.is_none() && !dry_run {
        let keys = loaded
            .manifest
            .install
            .shortcut_renames
            .iter()
            .filter(|a| before_effective.get(&a.key()) == Some(&true))
            .map(|a| a.key())
            .collect::<BTreeSet<_>>();
        if !request.resume {
            for definition in loaded
                .manifest
                .install
                .shortcuts
                .iter()
                .filter(|s| keys.contains(&s.choice_key()))
            {
                platform::require_shortcut_absent(definition, scope)?;
            }
        }
        keys
    } else {
        BTreeSet::new()
    };
    let guarded_effective = alias_choices(&loaded.manifest, &before_effective)?;
    if let Some(snapshot) = &resumed_snapshot {
        require_saved_alias_choices(snapshot, &guarded_effective, previous_receipt.is_none())?;
    }
    // The older runtime can ignore a failed journal when ordinary historical
    // backups exist. Fence only the exact audited TrayPad predecessor, before
    // closing its process, creating a backup, or touching installed state.
    let legacy_fence = if legacy_fence_required {
        // This version-bounded compatibility path permits the reviewed
        // normal/hidden app lifecycle, not arbitrary passthrough arguments
        // or user-provided execution/plugin/trust overrides.
        if request.allow_untrusted
            || !request.passthrough_arguments.is_empty()
            || !request.approved_actions.is_empty()
            || !request.approved_plugins.is_empty()
            || request.hardware_secret.is_some()
            || request.retained_evidence.is_some()
        {
            return Err(preparation_error(
                "The exact TrayPad recovery fence does not support execution or trust overrides",
            ));
        }
        let prior = previous_receipt
            .as_ref()
            .ok_or_else(|| preparation_error("guarded predecessor missing"))?;
        let bytes = native_receipt_bytes
            .as_deref()
            .ok_or_else(|| preparation_error("guarded predecessor receipt bytes missing"))?;
        Some(legacy_alias_fence::Fence::create(
            &paths,
            prior,
            &loaded,
            &overlay,
            &guarded_effective,
            bytes,
        )?)
    } else {
        None
    };
    let previous_state = if let Some(expected) = progress {
        if backup_version.is_none() || dry_run {
            return Err(preparation_error(
                "the verified predecessor is no longer available",
            ));
        }
        if let Some(executable) = &expected.previous_main {
            let target = platform::resolve_target(
                &paths.root,
                executable,
                &expected.previous_version,
                runtime_context.evaluation.architecture,
            )?;
            platform::stop_current_user_for_upgrade(
                &target,
                expected.close_window_class.as_deref(),
                expected.hidden_restart_flag.is_some(),
            )?
        } else {
            platform::UpgradeAppState::NotRunning
        }
    } else {
        platform::UpgradeAppState::NotRunning
    };
    let was_running = previous_state != platform::UpgradeAppState::NotRunning;
    let restart_args = upgrade_restart_args(
        previous_state,
        progress.and_then(|contract| contract.hidden_restart_flag.as_deref()),
    )
    .map_err(|error| update_error_after_close(error, was_running))?;
    let initial_transaction = (|| -> Result<()> {
        if (root_backup.is_some() || backup_version.is_some()) && progress.is_none() {
            if desktop_manual && !dry_run {
                // A manually reviewed or machine-scope update has no
                // automatic continuity contract. Do not close the user's
                // app behind its back; let it save and close explicitly.
                let entry = manual_previous_entry
                    .as_ref()
                    .map(|(exe, version)| (exe, version))
                    .or_else(|| {
                        loaded
                            .manifest
                            .package
                            .main_executable
                            .as_ref()
                            .map(|exe| (exe, &loaded.manifest.package.version))
                    });
                if let Some((executable, version)) = entry {
                    let target = platform::resolve_target(
                        &paths.root,
                        executable,
                        version,
                        runtime_context.evaluation.architecture,
                    )?;
                    if platform::upgrade_entry_is_running(&target)? {
                        return Err(Error::message("Save your work and close the application before continuing this manually reviewed update. Setup does not automatically reopen apps on this path."));
                    }
                }
            } else {
                stop_for_update(executor.as_ref(), &loaded.manifest, &paths.root)?;
            }
        }
        if let Some(version) = backup_version {
            let backup = paths.version_backup(version);
            install_journal::reject_linked_path(&backup)?;
            if backup.exists() {
                if !loaded.manifest.install.shortcut_renames.is_empty() {
                    return Err(preparation_error(
                        "Existing rollback backup was not replaced during shortcut migration",
                    ));
                }
                executor.remove_dir_all(&backup)?;
            }
            if !loaded.manifest.install.shortcut_renames.is_empty() && !dry_run {
                if legacy_fence.is_some() {
                    let prior = previous_receipt
                        .as_ref()
                        .ok_or_else(|| preparation_error("fenced predecessor missing"))?;
                    backup_metadata::admit_fenced_traypad_history(
                        &paths.rollback,
                        Some(&backup),
                        prior,
                    )?;
                } else {
                    backup_metadata::admit_guarded_alias_history(&paths.rollback, Some(&backup))?;
                }
            }
            if loaded.manifest.install.shortcut_renames.is_empty() {
                backup_metadata::mark_pending(executor.as_ref(), &backup)?;
            } else {
                backup_metadata::reserve_guarded_pending(executor.as_ref(), &backup)?;
            }
            profiler.measure("backup", 1, || executor.copy_tree(&paths.root, &backup))?;
            root_backup = Some(backup);
        }
        // Until here the install folder and Windows registration are unchanged.
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal)
    })();
    if let Err(error) = initial_transaction {
        return Err(if let Some(expected) = progress.filter(|_| was_running) {
            let reopen = (|| -> Result<()> {
                // Before any installed payload write, reopen only by repeating
                // the exact predecessor ownership, receipt and journal proof.
                let verified = prepare_progress_upgrade(&request.installer)?
                    .ok_or_else(|| preparation_error("the previous installation disappeared"))?;
                if verified.receipt_hash != expected.receipt_hash
                    || verified.incoming_identity != expected.incoming_identity
                    || verified.previous_main != expected.previous_main
                    || verified.close_window_class != expected.close_window_class
                    || verified.hidden_restart_flag != expected.hidden_restart_flag
                {
                    return Err(preparation_error(
                        "the previous installation changed during the failed preparation",
                    ));
                }
                let executable = expected.previous_main.as_ref().ok_or_else(|| {
                    preparation_error("the previous main entry point is unavailable")
                })?;
                let target = platform::resolve_target(
                    &paths.root,
                    executable,
                    &expected.previous_version,
                    runtime_context.evaluation.architecture,
                )?;
                if !platform::upgrade_entry_is_running(&target)? {
                    executor.launch_application(
                        &paths.root,
                        executable,
                        &restart_args,
                        &expected.previous_version,
                        runtime_context.evaluation.architecture,
                    )?;
                }
                Ok(())
            })();
            match reopen {
                Ok(()) => Error::message(format!("{error}; the update did not reach the installation write stage and the verified previous app was reopened.")),
                Err(reason) => Error::message(format!("{error}; the previously running app was closed, but a safe automatic reopen could not be proved ({reason}). Check the recovery state and reopen it manually.")),
            }
        } else {
            error
        });
    }

    executor.set_step("extract");
    sink.emit(InstallEvent::StepStarted {
        step: "extract".into(),
        label: "Extracting payload".into(),
    });
    let extraction_result = extract_payload(
        executor.as_ref(),
        &plan,
        &paths,
        &reader,
        cipher.as_ref(),
        &mut health,
        sink,
    );
    if extraction_result.is_ok() {
        sink.emit(InstallEvent::StepCompleted {
            step: "extract".into(),
        });
    }
    if let Err(error) = extraction_result {
        if request.resume {
            // Retain the existing recovery record and its original backup.
            return Err(error);
        }
        // Extraction only stages payload files; the install root has not
        // been modified. Keep the predecessor and recovery files intact.
        return Err(update_error_after_close(
            match rollback_after_failure(
                &paths,
                root_existed,
                root_backup.as_deref(),
                &mut journal,
                None,
                false,
                None,
                Vec::new(),
                sink,
                executor.as_ref(),
            ) {
                Ok(()) => error,
                Err(recovery) => {
                    Error::message(format!("{error}; recovery incomplete: {recovery}"))
                }
            },
            was_running,
        ));
    }
    let remembered_choices = manual_observed_choices.as_ref().or_else(|| {
        previous_receipt
            .as_ref()
            .and_then(|receipt| receipt.shortcut_choices.as_ref())
    });
    let chosen = if desktop_manual && progress.is_none() && remembered_choices.is_some() {
        explicit_desktop_shortcut_choices(&request)
    } else {
        request.shortcuts.clone()
    };
    let shortcut_choices =
        effective_shortcut_choices(&loaded.manifest, &chosen, remembered_choices);
    if alias_choices(&loaded.manifest, &shortcut_choices)? != guarded_effective {
        return Err(preparation_error(
            "guarded shortcut choices changed after admission",
        ));
    }
    let mut shortcuts = selected_shortcuts(
        &loaded.manifest,
        &runtime_context.evaluation,
        &shortcut_choices,
    );
    // An owned rename keeps exact link bytes. Do not also create/overwrite
    // that path through the generic shortcut writer.
    shortcuts.retain(|shortcut| {
        ordinary_shortcut_allowed(&loaded.manifest, shortcut)
            || guarded_create_keys.contains(&shortcut.choice_key())
    });
    executor.set_step("integration");
    // Snapshot the Windows integrations before any of them are touched.
    // Capture/save failures happen before the install root is modified, so
    // roll back with restore_files = false instead of propagating past the
    // recovery path entirely.
    let snapshot_result = if let Some(snapshot) = resumed_snapshot {
        Ok(snapshot)
    } else {
        IntegrationSnapshot::capture(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            scope,
            transaction::ShortcutChanges {
                create: &shortcuts,
                remove: &manual_removals,
                rename: &shortcut_renames,
                guarded_create_keys: &guarded_create_keys,
                alias_contract: !loaded.manifest.install.shortcut_renames.is_empty(),
                alias_choices: &guarded_effective,
            },
            &paths.state.join("ShortcutBackup"),
            if legacy_registration.is_some() {
                None
            } else {
                previous_receipt.clone()
            },
        )
        .and_then(|snapshot| {
            snapshot.save(
                executor.as_ref(),
                &paths.state.join("integration-before.json"),
            )?;
            if let Some(backup) = &root_backup {
                backup_metadata::save(executor.as_ref(), backup, &snapshot)?;
                if let (None, Some(receipt), Some(bytes)) = (
                    &migration_adoption,
                    &previous_receipt,
                    native_receipt_bytes.as_deref(),
                ) {
                    backup_metadata::save_predecessor(
                        executor.as_ref(),
                        backup,
                        bytes,
                        &receipt.uninstaller,
                    )?;
                }
            }
            Ok(snapshot)
        })
    };
    let mut snapshot = match snapshot_result {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let recovery = rollback_after_failure(
                &paths,
                root_existed,
                root_backup.as_deref(),
                &mut journal,
                None,
                false,
                None,
                Vec::new(),
                sink,
                executor.as_ref(),
            );
            return Err(update_error_after_close(
                match recovery {
                    Ok(()) => error,
                    Err(recovery) => {
                        Error::message(format!("{error}; recovery incomplete: {recovery}"))
                    }
                },
                was_running,
            ));
        }
    };

    // Never mark integrations in progress until the rollback state is durable.
    journal.stage = JournalStage::Integrating;
    write_json_atomic(executor.as_ref(), &paths.journal(), &journal)
        .map_err(|error| update_error_after_close(error, was_running))?;
    let mut completed_actions = Vec::new();
    let mut fenced_commit_receipt = None;
    let mut receipt_committed = false;
    let mut migration_receipt_bytes = None;
    let mut installed_registration = None;
    let mut registration_attempted = false;
    let result = (|| -> Result<InstallSummary> {
        let installed = install_files(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            &paths,
            &runtime_context.evaluation,
            sink,
        )?;
        sink.emit(InstallEvent::Progress {
            stage: "integrating".into(),
            completed: installed.1,
            total: installed.1,
        });
        sink.emit(InstallEvent::StepStarted {
            step: "integration".into(),
            label: "Applying integrations".into(),
        });
        snapshot.apply_owned_shortcut_removals(executor.as_ref())?;
        snapshot.apply_guarded_renames(executor.as_ref())?;
        // Fresh alias links have a recorded absent preimage. Record the exact
        // staged object identity durably before no-replace publication. An
        // interrupted/failed operation can only remove that exact object.
        let guarded_indices = snapshot
            .shortcuts
            .iter()
            .enumerate()
            .filter(|(_, row)| row.guarded_create)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        for i in guarded_indices {
            let definition = snapshot.shortcuts[i].definition.clone();
            let path = snapshot.shortcuts[i].path.clone();
            if platform::shortcut_path(&definition, scope)? != path {
                return Err(Error::Integrity(
                    "guarded shortcut path differs from snapshot".into(),
                ));
            }
            if platform::verify_guarded_shortcut_command(
                &paths.root,
                &definition,
                &loaded.manifest.package.version,
                &path,
                snapshot.shortcuts[i].created_identity.as_ref(),
            )? {
                continue;
            }
            platform::create_guarded_shortcut(
                &paths.root,
                &definition,
                scope,
                &loaded.manifest.package.version,
                runtime_context.evaluation.architecture,
                &mut |identity| {
                    snapshot.shortcuts[i].created_identity = Some(identity.clone());
                    snapshot.save(
                        executor.as_ref(),
                        &paths.state.join("integration-before.json"),
                    )?;
                    if let Some(backup) = &root_backup {
                        backup_metadata::save(executor.as_ref(), backup, &snapshot)?;
                    }
                    Ok(())
                },
            )?;
        }
        let ordinary_shortcuts = shortcuts
            .iter()
            .filter(|s| ordinary_shortcut_allowed(&loaded.manifest, s))
            .cloned()
            .collect::<Vec<_>>();
        apply_integrations(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            &paths.root,
            scope,
            &runtime_context.evaluation,
            &ordinary_shortcuts,
            sink,
        )?;
        sink.emit(InstallEvent::StepCompleted {
            step: "integration".into(),
        });
        journal.stage = JournalStage::Actions;
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;
        sink.emit(InstallEvent::StepStarted {
            step: "actions".into(),
            label: "Running custom actions".into(),
        });
        completed_actions.extend(run_actions(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            &paths.staging,
            ActionPhase::Install,
            &request,
            sink,
        )?);
        sink.emit(InstallEvent::StepCompleted {
            step: "actions".into(),
        });
        executor.set_step("receipt");
        // Carry exact guarded file identity into the completed receipt. False
        // is distinct from absence of an ownership record. Recheck every true
        // choice before committing the receipt; even an identical command in
        // a different file object is not silently adopted.
        let mut guarded_shortcut_identities = BTreeMap::new();
        for alias in &loaded.manifest.install.shortcut_renames {
            let key = alias.key();
            if shortcut_choices.get(&key) == Some(&true) && !dry_run {
                let definition = loaded
                    .manifest
                    .install
                    .shortcuts
                    .iter()
                    .find(|s| s.choice_key() == key)
                    .ok_or_else(|| preparation_error("guarded shortcut definition missing"))?;
                let identity = guarded_choices
                    .get(&key)
                    .and_then(|id| id.clone())
                    .or_else(|| {
                        snapshot
                            .shortcuts
                            .iter()
                            .find(|row| row.guarded_create && row.definition.choice_key() == key)
                            .and_then(|row| row.created_identity.clone())
                    })
                    .ok_or_else(|| {
                        preparation_error("guarded shortcut creation identity missing")
                    })?;
                if !platform::verify_guarded_shortcut_command(
                    &paths.root,
                    definition,
                    &loaded.manifest.package.version,
                    &platform::shortcut_path(definition, scope)?,
                    Some(&identity),
                )? {
                    return Err(preparation_error(
                        "guarded shortcut disappeared before receipt",
                    ));
                }
                guarded_shortcut_identities.insert(key, Some(identity));
            } else if !dry_run {
                guarded_shortcut_identities.insert(key, None);
            }
        }
        let receipt = InstallReceipt {
            schema_version: 1,
            app_id: loaded.manifest.package.id.clone(),
            namespaced_arp,
            name: loaded.manifest.package.name.clone(),
            version: loaded.manifest.package.version.clone(),
            publisher: loaded.manifest.package.publisher.clone(),
            install_root: paths.root.clone(),
            scope: scope.label().into(),
            installed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            uninstaller: ensure_uninstaller(
                executor.as_ref(),
                &paths.state,
                &loaded.path,
                &overlay,
            )?,
            estimated_size: installed.1,
            component_ids: plan.components.iter().cloned().collect(),
            previous_version: previous_receipt
                .as_ref()
                .map(|receipt| receipt.version.clone()),
            rollback_available: root_backup.is_some()
                && loaded.manifest.install.shortcut_renames.is_empty(),
            license_accepted: request.license_accepted
                || !loaded.manifest.package.license.require_acceptance,
            shortcut_choices: Some(shortcut_choices.clone()),
            guarded_shortcut_identities,
        };
        if legacy_registration.is_some() {
            migration_receipt_bytes =
                Some(serde_json::to_vec_pretty(&receipt).map_err(Error::from)?);
        }
        registration_attempted = true;
        executor.register_arp(&receipt)?;
        if let Some(legacy) = &legacy_registration {
            installed_registration = Some(legacy.installed_entry()?);
        }
        write_json_atomic(executor.as_ref(), &paths.receipt(), &receipt)?;
        receipt_committed = true;
        // The AppWrap entry is now registered and the receipt written. Only
        // now may the superseded CrimsonInstall entry be retired and the
        // stale Uninstall.exe be renamed aside. A failure
        // here rolls the whole adoption back to the pre-migration backup;
        // the old copy and its uninstaller stay usable.
        if let Some(candidate) = &migration_adoption {
            if let Some(legacy) = &legacy_registration {
                legacy.unchanged()?;
            }
            migration::finalize_adoption(executor.as_ref(), candidate, &paths.state, sink)?;
        }
        journal.stage = JournalStage::Complete;
        journal.profile_path = Some(paths.state.join("profile.json"));
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;
        if legacy_fence.is_some() {
            fenced_commit_receipt = Some(serde_json::to_vec_pretty(&receipt)?);
        }
        sink.emit(InstallEvent::StepCompleted {
            step: "receipt".into(),
        });
        if request.launch && !request.no_launch && loaded.manifest.install.launch_after_install {
            if let Some(executable) = &loaded.manifest.package.main_executable {
                executor.launch_application(
                    &paths.root,
                    executable,
                    &request.passthrough_arguments,
                    &loaded.manifest.package.version,
                    runtime_context.evaluation.architecture,
                )?;
            }
        }
        if !dry_run {
            let telemetry = TelemetryStore::new(&paths.logs, &loaded.manifest.telemetry)?;
            telemetry.record(
                "install_complete",
                &[
                    "app_version",
                    "installer_version",
                    "os_version",
                    "architecture",
                    "scope",
                    "duration_ms",
                    "result",
                    "component_count",
                ],
            )?;
        }
        let health_snapshot = health.snapshot(installed.1, installed.1, installed.0, installed.0);
        sink.emit(InstallEvent::Health {
            snapshot: health_snapshot.clone(),
        });
        let summary = InstallSummary {
            app_id: loaded.manifest.package.id.clone(),
            name: loaded.manifest.package.name.clone(),
            version: loaded.manifest.package.version.clone(),
            previous_version: previous_receipt
                .as_ref()
                .map(|receipt| receipt.version.clone()),
            install_root: paths.root.clone(),
            scope,
            components: plan.components.clone(),
            installed_files: installed.0,
            installed_bytes: installed.1,
            simulated: dry_run,
            is_dry_run: dry_run,
            planned_actions: executor.planned_actions(),
            resumed: request.resume,
            profile: profiler.finish(0),
            preview: if dry_run {
                preview(&loaded.manifest, &plan, &paths.root).ok()
            } else {
                None
            },
            health: health_snapshot,
            restarted_previous_instance: false,
            restart_warning: None,
        };
        Ok(summary)
    })();

    if let Err(error) = result {
        let mut rollback_failures = Vec::new();
        for action in completed_actions.iter().rev() {
            if let Some(rollback) = &action.rollback {
                if let Err(recovery) = execute_rollback(
                    executor.as_ref(),
                    &loaded.manifest,
                    action,
                    rollback,
                    &paths.staging,
                    &request,
                ) {
                    rollback_failures
                        .push(format!("rollback action '{}': {recovery}", action.name));
                }
            }
        }
        if let Some(legacy) = &legacy_registration {
            if let Err(error) = legacy.restore() {
                rollback_failures.push(format!(
                    "restore exact CrimsonInstall registration: {error}"
                ));
            } else if registration_attempted {
                if let Err(error) = legacy.remove_installed_entry(installed_registration.as_ref()) {
                    rollback_failures.push(format!("remove failed AppWrap registration: {error}"));
                } else if let Some(bytes) = &migration_receipt_bytes {
                    let receipt = paths.receipt();
                    let remove_owned_receipt = || -> Result<()> {
                        install_journal::reject_linked_path(&receipt)?;
                        match fs::read(&receipt) {
                            Ok(current) if &current == bytes => executor.remove_file(&receipt),
                            Ok(_) => Err(Error::Integrity(
                                "The AppWrap receipt changed during migration; it was left untouched.".into(),
                            )),
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                            Err(error) => Err(error).context(&receipt),
                        }
                    };
                    if let Err(error) = remove_owned_receipt() {
                        rollback_failures.push(format!("remove failed AppWrap receipt: {error}"));
                    }
                }
            }
        }
        let prior_receipt_bytes = if request.resume {
            resumed_bytes.as_deref()
        } else if receipt_committed && root_existed && migration_adoption.is_none() {
            native_receipt_bytes.as_deref()
        } else {
            None
        };
        rollback_after_failure(
            &paths,
            root_existed,
            root_backup.as_deref(),
            &mut journal,
            Some(&snapshot),
            true,
            prior_receipt_bytes,
            rollback_failures,
            sink,
            executor.as_ref(),
        )
        .map_err(|recovery| {
            update_error_after_close(
                Error::message(format!("{error}; recovery incomplete: {recovery}")),
                was_running,
            )
        })?;
        return Err(if was_running {
            Error::message(format!("{error}; the previously running app was closed gracefully. Reopen it after checking the recovery result."))
        } else {
            error
        });
    }

    if let Some(fence) = legacy_fence {
        let bytes = fenced_commit_receipt.as_deref()
            .ok_or_else(|| preparation_error("The installed update completed but its guarded receipt proof is missing; recovery remains held"))?;
        // Do not route a post-commit fence failure into automatic rollback.
        // Both old and new paths remain held if terminal readback is uncertain.
        fence.release(&paths, legacy_alias_fence::CompletedInstallProof {
            incoming: &loaded,
            overlay: &overlay,
            expected_receipt_bytes: bytes,
            plan: &plan,
            reader: &reader,
            expected_choices: &guarded_effective,
        })
            .map_err(|error| Error::message(format!("The update completed, but its guarded recovery fence could not be released: {error}")))?;
    }
    let mut summary = result.expect("checked result");
    if was_running {
        // The install is durably complete. A restart error does not report an
        // installation rollback or undo a valid update. Verify the new entry
        // point from the signed inventory before launching in the same
        // non-elevated user's session only. Never copy process arguments:
        // only the signed, validated single hidden-start flag is permitted.
        let restart = (|| -> Result<()> {
            let executable = loaded
                .manifest
                .package
                .main_executable
                .as_ref()
                .ok_or_else(|| preparation_error("the main entry point disappeared"))?;
            let target = platform::resolve_target(
                &paths.root,
                executable,
                &loaded.manifest.package.version,
                runtime_context.evaluation.architecture,
            )?;
            let canonical_root = fs::canonicalize(&paths.root).context(&paths.root)?;
            let relative = target
                .strip_prefix(&canonical_root)
                .map_err(|_| {
                    preparation_error("the main entry point is outside its install folder")
                })?
                .to_string_lossy()
                .replace('\\', "/");
            let inventory = crate::uninstall_ownership::build_inventory(&plan, &reader)?;
            let signed = inventory.get(&relative).ok_or_else(|| {
                preparation_error("the new main executable is not in the signed inventory")
            })?;
            crate::uninstall_ownership::verify_file(&target, &relative, *signed)?;
            if !platform::upgrade_entry_is_running(&target)? {
                executor.launch_application(
                    &paths.root,
                    executable,
                    &restart_args,
                    &loaded.manifest.package.version,
                    runtime_context.evaluation.architecture,
                )?;
            }
            Ok(())
        })();
        match restart {
            Ok(()) => summary.restarted_previous_instance = true,
            Err(error) => {
                let warning = format!("The update completed but the previously running app could not restart automatically. Open the app manually: {error}");
                sink.emit(InstallEvent::Log {
                    level: "warning".into(),
                    message: warning.clone(),
                });
                summary.restart_warning = Some(warning);
            }
        }
    }
    sink.emit(InstallEvent::Complete {
        summary: summary.clone(),
    });
    Ok(summary)
}

fn extract_payload(
    executor: &dyn InstallerExecutor,
    plan: &InstallPlan,
    paths: &InstallPaths,
    reader: &ArchiveReader,
    cipher: Option<&appwrap_core::archive::ArchiveCipher>,
    health: &mut HealthMonitor,
    sink: &dyn EventSink,
) -> Result<Vec<PathBuf>> {
    executor.remove_dir_all(&paths.staging)?;
    executor.ensure_dir(&paths.staging)?;
    let selected: BTreeSet<String> = plan
        .files
        .iter()
        .map(|file| payload_archive_path(&file.destination))
        .collect::<Result<_>>()?;
    let callback = |done: u64, total: u64| {
        let stage = if done < total {
            "extracting"
        } else {
            "extracted"
        };
        sink.emit(InstallEvent::Progress {
            stage: stage.into(),
            completed: done,
            total,
        });
    };
    // Both backends report through the same callback, so the progress UI
    // animates identically for live installs and dry-runs.
    let extracted =
        executor.extract_archive(&paths.staging, reader, cipher, &selected, &callback)?;
    // Staged scripts, executables, and plugins run next (elevated for
    // per-machine installs); refuse anything swapped in since extraction began.
    executor.verify_staging(paths)?;
    health.record(
        HealthLevel::Good,
        "extract",
        format!("Extracted {} files", extracted.len()),
    );
    Ok(extracted)
}

fn install_files(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    plan: &InstallPlan,
    paths: &InstallPaths,
    context: &appwrap_core::EvaluationContext,
    sink: &dyn EventSink,
) -> Result<(usize, u64)> {
    executor.set_step("files");
    sink.emit(InstallEvent::StepStarted {
        step: "files".into(),
        label: "Installing files".into(),
    });
    let dry_run = executor.mode().is_dry_run();
    let mut count = 0usize;
    let mut bytes = 0u64;
    for file in &plan.files {
        if !manifest.file_is_selected(file, &plan.components, context) {
            continue;
        }
        let archive_path = payload_archive_path(&file.destination)?;
        let staged = appwrap_core::archive::safe_join(&paths.staging, &archive_path)?;
        let destination = destination_root(&paths.root, &file.destination)?;
        executor.ensure_dir(&destination)?;
        let relative = relative_destination(&file.destination)?;
        let target = appwrap_core::archive::safe_join(&destination, &relative)?;
        executor.copy_file(&staged, &target)?;
        if dry_run {
            sink.emit(InstallEvent::ItemSimulated {
                step: "files".into(),
                operation: "copy_file".into(),
                target: target.to_string_lossy().into_owned(),
                bytes: file.size,
            });
        }
        count += 1;
        bytes += file.size.unwrap_or(0);
    }
    sink.emit(InstallEvent::StepCompleted {
        step: "files".into(),
    });
    Ok((count, bytes))
}

fn destination_root(install_root: &Path, destination: &str) -> Result<PathBuf> {
    let normalized = destination.replace('\\', "/");
    if normalized.starts_with("{app}") {
        return Ok(install_root.to_path_buf());
    }
    if normalized.starts_with("{localappdata}") {
        return appwrap_core::paths::local_app_data();
    }
    if normalized.starts_with("{programdata}") {
        return appwrap_core::paths::program_data();
    }
    if normalized.starts_with("{programfiles}") {
        return appwrap_core::paths::program_files();
    }
    Ok(install_root.to_path_buf())
}

fn relative_destination(destination: &str) -> Result<String> {
    let normalized = destination.replace('\\', "/");
    for token in ["{app}", "{localappdata}", "{programdata}", "{programfiles}"] {
        if normalized == token {
            return Err(Error::Validation(
                "a file destination cannot be only a root token".into(),
            ));
        }
        if let Some(rest) = normalized.strip_prefix(token) {
            let rest = rest.trim_start_matches('/');
            appwrap_core::archive::validate_archive_path(rest)?;
            return Ok(rest.to_owned());
        }
    }
    appwrap_core::archive::validate_archive_path(&normalized)?;
    Ok(normalized)
}

#[allow(clippy::too_many_arguments)]
fn apply_integrations(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    plan: &InstallPlan,
    root: &Path,
    scope: InstallScope,
    context: &appwrap_core::EvaluationContext,
    shortcuts: &[ShortcutDefinition],
    sink: &dyn EventSink,
) -> Result<()> {
    if shortcuts
        .iter()
        .any(|s| !ordinary_shortcut_allowed(manifest, s))
    {
        return Err(preparation_error(
            "guarded destination cannot use the ordinary shortcut writer",
        ));
    }
    for entry in manifest.registry.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        executor.write_registry(entry.hive, &entry.path, &entry.name, &entry.value)?;
    }
    for entry in manifest.environment.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        if entry.scope == appwrap_core::manifest::EnvironmentScope::Machine
            && !platform::is_elevated()
        {
            return Err(Error::ElevationRequired);
        }
        executor.apply_environment(&entry.name, &entry.value, entry.scope, entry.operation)?;
    }
    for association in manifest.associations.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        executor.apply_association(
            root,
            association,
            &manifest.package.version,
            context.architecture,
        )?;
    }
    for service in manifest.services.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        if !platform::is_elevated() {
            return Err(Error::ElevationRequired);
        }
        executor.apply_service(
            root,
            service,
            &manifest.package.version,
            context.architecture,
        )?;
    }
    for rule in manifest.firewall.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        if !platform::is_elevated() {
            return Err(Error::ElevationRequired);
        }
        executor.apply_firewall(root, rule, &manifest.package.version, context.architecture)?;
    }
    for shortcut in shortcuts {
        executor.create_shortcut(
            root,
            shortcut,
            scope,
            &manifest.package.version,
            context.architecture,
        )?;
    }
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: if executor.mode().is_dry_run() {
            "Simulated Windows integration — no changes applied".into()
        } else {
            "Windows integration applied".into()
        },
    });
    Ok(())
}

/// Preserve the last explicitly saved integration choices. New optional
/// shortcuts on a known upgrade are opt-in: a new startup entry must not be
/// silently enabled by a publisher's changed default. Old callers using name
/// keys still work; the location-qualified key takes precedence.
fn reviewed_shortcut_choice(actual: Result<bool>, remembered: Option<bool>) -> bool {
    actual.unwrap_or_else(|_| remembered.unwrap_or(false))
}

fn explicit_desktop_shortcut_choices(request: &InstallRequest) -> BTreeMap<String, bool> {
    request
        .shortcuts
        .iter()
        .filter(|(key, _)| request.explicit_shortcut_changes.contains(*key))
        .map(|(key, value)| (key.clone(), *value))
        .collect()
}
fn effective_shortcut_choices(
    manifest: &PackageManifest,
    requested: &BTreeMap<String, bool>,
    previous: Option<&BTreeMap<String, bool>>,
) -> BTreeMap<String, bool> {
    manifest
        .install
        .shortcuts
        .iter()
        .map(|shortcut| {
            let key = shortcut.choice_key();
            let enabled = requested
                .get(&key)
                .or_else(|| requested.get(&shortcut.name))
                .copied()
                .or_else(|| {
                    previous.map(|choices| {
                        choices
                            .get(&key)
                            .copied()
                            .or_else(|| {
                                manifest
                                    .install
                                    .shortcut_renames
                                    .iter()
                                    .find(|a| a.key() == key)
                                    .and_then(|a| choices.get(&a.previous_key()).copied())
                            })
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(shortcut.default_enabled);
            (key, enabled)
        })
        .collect()
}

fn selected_shortcuts(
    manifest: &PackageManifest,
    context: &appwrap_core::EvaluationContext,
    choices: &BTreeMap<String, bool>,
) -> Vec<ShortcutDefinition> {
    manifest
        .install
        .shortcuts
        .iter()
        .filter(|shortcut| shortcut.condition.evaluate(context))
        .filter(|shortcut| {
            choices
                .get(&shortcut.choice_key())
                .or_else(|| choices.get(&shortcut.name))
                .copied()
                .unwrap_or(shortcut.default_enabled)
        })
        .cloned()
        .collect()
}

fn run_actions(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    plan: &InstallPlan,
    staging: &Path,
    phase: ActionPhase,
    request: &InstallRequest,
    sink: &dyn EventSink,
) -> Result<Vec<CustomAction>> {
    let mut completed = Vec::new();
    for action in &plan.actions {
        if !matches!(action.phase, ActionPhase::Both) && action.phase != phase {
            continue;
        }
        if action.require_approval && !request.approved_actions.contains(&action.id) {
            if request.silent {
                return Err(Error::Validation(format!(
                    "silent install requires approval for action '{}'",
                    action.id
                )));
            }
            return Err(Error::Validation(format!(
                "action '{}' requires explicit approval",
                action.id
            )));
        }
        if action.run_as != ActionRunAs::Invoker && !platform::is_elevated() {
            return Err(Error::ElevationRequired);
        }
        if action.run_as == ActionRunAs::System {
            return Err(Error::Validation("SYSTEM actions must run from a managed deployment service; the interactive installer refuses impersonation".into()));
        }
        if executor.mode().is_dry_run() {
            sink.emit(InstallEvent::ItemSimulated {
                step: "actions".into(),
                operation: "run_action".into(),
                target: action.name.clone(),
                bytes: None,
            });
        }
        sink.emit(InstallEvent::Log {
            level: "info".into(),
            message: format!("Running action '{}'", action.name),
        });
        execute_action(executor, manifest, action, staging, request, false)?;
        completed.push(action.clone());
    }
    Ok(completed)
}

fn execute_action(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    action: &CustomAction,
    staging: &Path,
    request: &InstallRequest,
    rollback: bool,
) -> Result<()> {
    let timeout = Duration::from_secs(action.timeout_seconds.max(1));
    match &action.kind {
        CustomActionKind::PowerShell { script, arguments } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(script)?)?;
            let result = executor.run_powershell(&path, arguments, timeout)?;
            ensure_success(&result, &action.name)?;
        }
        CustomActionKind::Executable {
            path,
            arguments,
            working_dir,
        } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(path)?)?;
            let directory = match working_dir {
                Some(directory) => {
                    appwrap_core::archive::safe_join(staging, &asset_archive_path(directory)?)?
                }
                None => path.parent().unwrap_or(staging).to_path_buf(),
            };
            let result = executor.run_process(&path, arguments, &directory, timeout)?;
            ensure_success(&result, &action.name)?;
        }
        CustomActionKind::Plugin {
            plugin,
            action: plugin_action,
            arguments,
        } => {
            let definition = manifest
                .plugins
                .iter()
                .find(|definition| definition.id == *plugin)
                .ok_or_else(|| Error::Validation(format!("unknown plugin '{plugin}'")))?;
            let path =
                appwrap_core::archive::safe_join(staging, &asset_archive_path(&definition.path)?)?;
            let plugin_request = appwrap_core::plugin::PluginRequest {
                action: plugin_action.clone(),
                install_root: request
                    .install_root
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                version: manifest.package.version.to_string(),
                scope: request
                    .scope
                    .map(|scope| scope.label().into())
                    .unwrap_or_else(|| manifest.install.default_scope.label().into()),
                arguments: arguments.clone(),
                approvals: request
                    .approved_actions
                    .iter()
                    .map(|id| (id.clone(), "approved".into()))
                    .collect(),
            };
            executor.run_plugin(
                definition,
                &path,
                plugin_request,
                request.approved_plugins.contains(plugin),
            )?;
        }
        CustomActionKind::Delay { milliseconds } => {
            std::thread::sleep(Duration::from_millis(*milliseconds))
        }
    }
    if !rollback {
        let _ = action;
    }
    Ok(())
}

fn execute_rollback(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    action: &CustomAction,
    rollback: &RollbackAction,
    staging: &Path,
    request: &InstallRequest,
) -> Result<()> {
    let timeout = Duration::from_secs(action.timeout_seconds.max(1));
    match rollback {
        RollbackAction::PowerShell { script, arguments } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(script)?)?;
            let result = executor.run_powershell(&path, arguments, timeout)?;
            ensure_success(&result, &action.name)?;
        }
        RollbackAction::Executable { path, arguments } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(path)?)?;
            let result = executor.run_process(
                &path,
                arguments,
                path.parent().unwrap_or(staging),
                timeout,
            )?;
            ensure_success(&result, &action.name)?;
        }
        RollbackAction::Plugin {
            plugin,
            action: plugin_action,
            arguments,
        } => {
            let definition = manifest
                .plugins
                .iter()
                .find(|definition| definition.id == *plugin)
                .ok_or_else(|| Error::Validation(format!("unknown plugin '{plugin}'")))?;
            let path =
                appwrap_core::archive::safe_join(staging, &asset_archive_path(&definition.path)?)?;
            let plugin_request = appwrap_core::plugin::PluginRequest {
                action: plugin_action.clone(),
                install_root: request
                    .install_root
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                version: manifest.package.version.to_string(),
                scope: manifest.install.default_scope.label().into(),
                arguments: arguments.clone(),
                approvals: request
                    .approved_actions
                    .iter()
                    .map(|id| (id.clone(), "approved".into()))
                    .collect(),
            };
            executor.run_plugin(
                definition,
                &path,
                plugin_request,
                request.approved_plugins.contains(plugin),
            )?;
        }
    }
    Ok(())
}

fn ensure_success(outcome: &ProcessOutcome, action: &str) -> Result<()> {
    if outcome.success {
        return Ok(());
    }
    let (code, stdout, stderr) = (
        outcome.code,
        outcome.stdout.as_str(),
        outcome.stderr.as_str(),
    );
    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    Err(Error::message(format!(
        "action '{action}' failed ({}): {detail}",
        code.map(|c| c.to_string())
            .unwrap_or_else(|| "unknown exit".into())
    )))
}

/// Restore the previous installation after a failure. Runs every restore
/// step even if an earlier one fails, verifies the result before recording
/// success, and never destroys the backup: a partially failed recovery is
/// journaled as `Failed` with a `RecoveryRecord` instead of `RolledBack`.
///
/// Persist an enforceable nonterminal hold before any guarded reverse action.
/// Earlier runtimes already reject a Failed/recovery journal.
fn guarded_recovery_with_durable_hold(
    paths: &InstallPaths,
    root_backup: Option<&Path>,
    journal: &mut InstallJournal,
    executor: &dyn InstallerExecutor,
    restore: impl FnOnce() -> Result<()>,
) -> Result<()> {
    journal.stage = JournalStage::Failed;
    journal.recovery = Some(appwrap_core::journal::RecoveryRecord {
        reason: "Guarded shortcut recovery must finish before the installation can be used.".into(),
        backup_path: root_backup.map(Path::to_path_buf),
        failed_steps: vec!["guarded shortcut recovery pending".into()],
    });
    write_json_atomic(executor, &paths.journal(), journal)?;
    restore().map_err(|error| Error::message(format!(
        "Guarded shortcut recovery is incomplete; files and recovery records were preserved: {error}"
    )))
}

/// `restore_files` is false when the failure happened before the install
/// root was modified (payload extraction only touches staging), so a
/// healthy previous installation is left alone rather than pointlessly
/// deleted and re-renamed.
/// The prior native receipt lives outside the backed up install root and
/// needs its own restore step once the replacement has committed.
#[allow(clippy::too_many_arguments)]
fn rollback_after_failure(
    paths: &InstallPaths,
    root_existed: bool,
    root_backup: Option<&Path>,
    journal: &mut InstallJournal,
    snapshot: Option<&IntegrationSnapshot>,
    restore_files: bool,
    prior_receipt_bytes: Option<&[u8]>,
    mut failed_steps: Vec<String>,
    sink: &dyn EventSink,
    executor: &dyn InstallerExecutor,
) -> Result<()> {
    sink.emit(InstallEvent::Log {
        level: "warning".into(),
        message: "Installation failed; rolling back".into(),
    });
    if let Some(snapshot) = snapshot {
        if snapshot.has_guarded_shortcuts() && !executor.mode().is_dry_run() {
            let version = snapshot
                .arp
                .as_ref()
                .map(|prior| prior.version.clone())
                .unwrap_or_else(|| journal.version.clone());
            guarded_recovery_with_durable_hold(paths, root_backup, journal, executor, || {
                snapshot
                    .verify_guarded_shortcut_restore(executor, &paths.root, &version)
                    .and_then(|_| snapshot.restore(executor))
            })?;
        } else if let Err(error) = snapshot.restore(executor) {
            failed_steps.push(format!("restore Windows integrations: {error}"));
        }
    }
    if let Some(bytes) = prior_receipt_bytes {
        let receipt_path = paths.receipt();
        let restore_receipt = || -> Result<()> {
            install_journal::reject_linked_path(&receipt_path)?;
            executor.write_bytes(&receipt_path, bytes)?;
            if !executor.mode().is_dry_run()
                && fs::read(&receipt_path).context(&receipt_path)? != bytes
            {
                return Err(Error::Integrity(
                    "The receipt does not match the previous installation after recovery.".into(),
                ));
            }
            Ok(())
        };
        if let Err(error) = restore_receipt() {
            failed_steps.push(format!("restore the previous install receipt: {error}"));
        }
    }
    if restore_files {
        if root_existed {
            match root_backup {
                Some(backup) => {
                    if paths.root.exists() {
                        if let Err(error) = executor.remove_dir_all(&paths.root) {
                            failed_steps.push(format!(
                                "remove the partial install at {}: {error}",
                                paths.root.display()
                            ));
                        }
                    }
                    if !paths.root.exists() {
                        if let Err(error) = executor.rename(backup, &paths.root) {
                            failed_steps.push(format!(
                                "restore the previous installation from {}: {error}",
                                backup.display()
                            ));
                        }
                    }
                }
                None => {
                    // A previous installation existed but no backup was made.
                    // Never delete what cannot be restored.
                    failed_steps.push(format!(
                        "the previous installation at {} has no backup; it was left untouched",
                        paths.root.display()
                    ));
                }
            }
        } else if paths.root.exists() {
            if let Err(error) = executor.remove_dir_all(&paths.root) {
                failed_steps.push(format!(
                    "remove the partial install at {}: {error}",
                    paths.root.display()
                ));
            }
        }
    }
    // Staging is transient working data. A cleanup failure here does not
    // endanger the user's installation, so it is only a warning.
    if let Err(error) = executor.remove_dir_all(&paths.staging) {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: format!(
                "The staging folder at {} could not be removed: {error}",
                paths.staging.display()
            ),
        });
    }
    // Preserve version backups even on early failures. A retry must never
    // discard evidence left by an earlier attempt.
    // Verify the restoration before recording success.
    let verified = if restore_files {
        if root_existed {
            paths.root.is_dir()
        } else {
            !paths.root.exists()
        }
    } else {
        // The install root was never modified, so it is consistent by construction.
        true
    };
    if !verified {
        failed_steps.push(format!(
            "could not verify the installation folder at {}",
            paths.root.display()
        ));
    }
    if failed_steps.is_empty() {
        journal.stage = JournalStage::RolledBack;
        journal.recovery = None;
        write_json_atomic(executor, &paths.journal(), journal)?;
        sink.emit(InstallEvent::Log {
            level: "info".into(),
            message: "Recovery complete: the previous installation was restored.".into(),
        });
        sink.emit(InstallEvent::Health {
            snapshot: HealthMonitor::default().snapshot(0, 0, 0, 0),
        });
        return Ok(());
    }
    // Do not trust the install root; keep the backup and say so plainly.
    journal.stage = JournalStage::Failed;
    journal.recovery = Some(appwrap_core::journal::RecoveryRecord {
        reason: "Automatic recovery after a failed installation could not restore the previous installation.".into(),
        backup_path: root_backup.map(Path::to_path_buf),
        failed_steps: failed_steps.clone(),
    });
    let _ = write_json_atomic(executor, &paths.journal(), journal);
    let backup_note = root_backup
        .map(|backup| {
            format!(
                " The previous installation backup is kept at {}.",
                backup.display()
            )
        })
        .unwrap_or_default();
    let message = format!(
        "Recovery required: {}.{backup_note} Fix the problem, then re-run the installer to resume or restore from the backup, or restore it manually. Nothing was deleted automatically.",
        failed_steps.join("; ")
    );
    sink.emit(InstallEvent::Log {
        level: "error".into(),
        message: message.clone(),
    });
    sink.emit(InstallEvent::Health {
        snapshot: HealthMonitor::default().snapshot(0, 0, 0, 0),
    });
    Err(Error::message(message))
}

pub fn uninstall(
    app_id: &str,
    scope: InstallScope,
    silent: bool,
    dry_run: bool,
    sink: &dyn EventSink,
) -> Result<UninstallSummary> {
    uninstall_inner(app_id, scope, silent, dry_run, sink, None)
}

/// Progress is used only by the explicit, confirmed desktop uninstaller.
/// It never adds events to the CLI or grants a new scope or destination.
pub fn uninstall_with_progress(
    app_id: &str,
    sink: &dyn EventSink,
    observer: &dyn Fn(UninstallProgress),
) -> Result<UninstallSummary> {
    if ExecutionMode::for_request(false).is_dry_run() {
        return Err(Error::Validation(
            "The demo installer cannot remove files.".into(),
        ));
    }
    uninstall_inner(
        app_id,
        InstallScope::PerUser,
        false,
        false,
        sink,
        Some(observer),
    )
}

fn uninstall_inner(
    app_id: &str,
    scope: InstallScope,
    _silent: bool,
    dry_run: bool,
    sink: &dyn EventSink,
    observer: Option<&uninstall_progress::Observer<'_>>,
) -> Result<UninstallSummary> {
    let mode = ExecutionMode::for_request(dry_run);
    let executor = from_mode(mode);
    executor.set_step("uninstall");
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    let installer = std::env::current_exe().map_err(|source| Error::Io {
        path: PathBuf::from("current_exe"),
        source,
    })?;
    let (loaded, reader, overlay) = load_verified_installer(&installer, &[])?;
    if loaded.manifest.package.id != app_id {
        return Err(Error::Validation(
            "uninstall app id does not match this installer".into(),
        ));
    }
    // This narrow prototype protects the verified per-user path first.
    // Until state and ownership can both be authenticated read-only, do
    // not read a per-machine receipt or change machine state here.
    if scope == InstallScope::PerMachine {
        return Err(Error::Validation(
            "AppWrap cannot yet prove uninstall file ownership for an all-users install. No files were removed.".into(),
        ));
    }
    let mut paths = InstallPaths::resolve(scope, app_id, None, &loaded.manifest.package.version)?;
    let _mutex = platform::acquire_instance_mutex(app_id, false)?;
    retained_install::reject_pending(&paths)?;
    install_journal::reject_linked_path(&paths.receipt())?;
    let (receipt, receipt_bytes) = policy::load_validated_receipt_bytes(
        &paths.receipt(),
        app_id,
        Some(&loaded.manifest.package.version),
    )?
    .ok_or_else(|| Error::message("installation receipt not found"))?;
    let unproved_root = || {
        Error::Validation(
            "AppWrap cannot prove uninstall file ownership for this install location or scope. No files were removed.".into(),
        )
    };
    if receipt.scope != scope.label() {
        return Err(unproved_root());
    }
    let default_root = paths.root.clone();
    let root_case_proof =
        if migration::supports_owned_removal(scope, &receipt.install_root, &default_root) {
            None
        } else {
            let proof = crate::retained_directory::DefaultRootCaseProof::hold(
                &receipt.install_root,
                &default_root,
            )
            .map_err(|_| unproved_root())?;
            // The filesystem now corroborates the spelling already used by the
            // receipt. Still require the journal and registry to agree exactly.
            paths.root.clone_from(&receipt.install_root);
            Some(proof)
        };
    verify_registered_uninstaller(&installer, &paths.state, &receipt.uninstaller, &overlay)?;
    if !dry_run {
        platform::verify_namespaced_arp(&receipt)?;
    }
    install_journal::reject_linked_path(&paths.root)?;
    install_journal::reject_linked_path(&paths.staging)?;
    let receipt_identity = (
        receipt_bytes.len() as u64,
        appwrap_core::integrity::sha256(&receipt_bytes),
    );
    install_journal::reject_linked_path(&paths.journal())?;
    let journal_identity = match fs::read(paths.journal()) {
        Ok(bytes) => {
            let journal: InstallJournal = serde_json::from_slice(&bytes)?;
            if !terminal_journal_matches(&journal, app_id, &paths) {
                return Err(Error::Validation(
                    "Resolve unfinished recovery before uninstalling. No files were removed."
                        .into(),
                ));
            }
            install_journal::select_attempt(
                Some(journal),
                &paths,
                Some(&receipt),
                app_id,
                &receipt.version,
                scope,
                false,
            )?;
            Some((bytes.len() as u64, appwrap_core::integrity::sha256(&bytes)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).context(paths.journal()),
    };
    validate_removal_root(&paths.root)?;
    if loaded
        .manifest
        .actions
        .iter()
        .any(|action| matches!(action.phase, ActionPhase::Uninstall | ActionPhase::Both))
    {
        return Err(Error::Validation(
            "This package uses uninstall actions that AppWrap cannot verify. No files were removed.".into(),
        ));
    }
    let selected = receipt
        .component_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    let plan = create_plan(
        &loaded.manifest,
        &runtime_context()?.evaluation,
        Some(&selected),
    )?;
    let inventory = crate::uninstall_ownership::build_inventory(&plan, &reader)?;
    let mut retention = crate::uninstall_ownership::Retention {
        directories: loaded
            .manifest
            .install
            .retain_on_uninstall
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect(),
        ..Default::default()
    };
    if let Some(adoption) = loaded.manifest.migration.crimson_install.as_ref() {
        retention.legacy_files = migration::retained_legacy_files(&paths, scope, adoption)?;
    }
    let proof = crate::uninstall_ownership::inspect(&paths.root, &inventory, &retention)?;
    let preserved_user_entries = proof.retained;
    if let Some(proof) = root_case_proof {
        proof.recheck().map_err(|_| unproved_root())?;
        // The existing verified-inventory removal must be able to remove
        // this directory. The proof is an admission check, not a deletion
        // handle or a change to the existing removal race guarantees.
    }
    if let Some(executable) = &loaded.manifest.package.main_executable {
        executor.stop_application_processes(executable, &paths.root)?;
    }
    let retained_probe = (!executor.mode().is_dry_run() && !preserved_user_entries.is_empty())
        .then(|| {
            crate::retained_directory::RemovalObservation::begin(
                &paths.root,
                &default_root,
                &preserved_user_entries,
                &retention,
            )
        });
    // Unverified uninstall actions were refused above. No staging directory
    // is needed to remove the verified inventory.
    for shortcut in &loaded.manifest.install.shortcuts {
        if loaded
            .manifest
            .install
            .shortcut_renames
            .iter()
            .any(|a| a.key() == shortcut.choice_key())
            && !dry_run
        {
            // Alias destination ownership is deliberately stricter than the
            // historical uninstall route. False never authorizes deletion.
            if let Some(identity) = guarded_uninstall_identity(&receipt, &shortcut.choice_key())? {
                if let Some(owned) =
                    platform::plan_owned_shortcut_removal(&paths.root, shortcut, &receipt.version)?
                {
                    if &owned.identity == identity {
                        executor.remove_verified_shortcut(&owned.path, identity)?;
                    }
                }
            }
            continue;
        }
        // Uninstall's existing proof of the selected target remains. Only
        // install snapshot planning may proceed before that target exists.
        platform::resolve_target(
            &paths.root,
            &shortcut.target,
            &loaded.manifest.package.version,
            platform::architecture(),
        )?;
        let path = platform::shortcut_path(shortcut, scope)?;
        executor.remove_shortcut(&path)?;
    }
    for entry in loaded
        .manifest
        .registry
        .iter()
        .filter(|entry| entry.delete_on_uninstall)
    {
        let _ = executor.delete_registry(entry.hive, &entry.path, &entry.name);
    }
    for entry in loaded.manifest.environment.iter() {
        let _ =
            executor.apply_environment(&entry.name, "", entry.scope, EnvironmentOperation::Remove);
    }
    for association in &loaded.manifest.associations {
        let _ = executor.remove_association(association);
    }
    for service in loaded
        .manifest
        .services
        .iter()
        .filter(|service| service.delete_on_uninstall)
    {
        let _ = executor.remove_service(service);
    }
    for rule in loaded
        .manifest
        .firewall
        .iter()
        .filter(|rule| rule.delete_on_uninstall)
    {
        let _ = executor.remove_firewall(rule);
    }
    let removed_files = uninstall_progress::remove_owned_files(
        executor.as_ref(),
        &paths.root,
        proof.files,
        dry_run,
        observer,
    )?;
    for directory in proof.directories {
        let metadata = fs::symlink_metadata(&directory).context(&directory)?;
        if !metadata.is_dir() || crate::uninstall_ownership::is_reparse(&metadata) {
            return Err(Error::Validation(
                "An install folder changed since verification. AppWrap stopped before removing it."
                    .into(),
            ));
        }
        // A newly created file prevents removal. Do not recursively delete
        // the target after a successful preflight.
        executor.remove_empty_dir(&directory)?;
    }
    let arp_name = receipt.arp_key_name();
    executor.remove_arp(&arp_name, scope)?;
    let (mut retained_state, mut cleanup_warnings) = cleanup_uninstall_state(
        executor.as_ref(),
        &paths,
        &reader,
        &receipt_identity,
        journal_identity.as_ref(),
    )?;
    let retained_removal = match retained_probe.map(|probe| {
        let probe = probe?;
        for path in [paths.receipt(), paths.journal()] {
            transaction::validate_no_links(&path)?;
            match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error).context(path),
                Ok(_) => return Err(Error::Validation("Active installer state remains.".into())),
            }
        }
        if !platform::user_arp_absent(&arp_name)? {
            return Err(Error::Validation("Installed Apps entry remains.".into()));
        }
        Ok::<_, Error>(RetainedRemovalEvidence {
            schema: 1,
            package_archive_sha256: hex::encode(overlay.archive_hash),
            location: probe.finish()?,
        })
    }) {
        Some(Ok(evidence)) => Some(evidence),
        Some(Err(error)) => {
            cleanup_warnings.push(format!("Retained folder verification unavailable: {error}"));
            None
        }
        None => None,
    };
    let legacy_startup_notice =
        (!retention.legacy_files.is_empty()).then(|| migration::LEGACY_STARTUP_WARNING.to_owned());
    if let Some(notice) = &legacy_startup_notice {
        cleanup_warnings.push(notice.clone());
    }
    for warning in &cleanup_warnings {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: warning.clone(),
        });
    }
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: if dry_run {
            "Uninstall simulation complete; no application or state files were changed.".into()
        } else if retained_state.is_empty() {
            "Uninstall complete; no state remains in this app's state directory.".into()
        } else {
            format!(
                "Application uninstalled; user/recovery state retained at {}.",
                paths.state.display()
            )
        },
    });
    if !preserved_user_entries.is_empty() {
        sink.emit(InstallEvent::Log {
            level: "info".into(),
            message: format!(
                "Kept user data and recovery files at {}.",
                paths.root.display()
            ),
        });
        retained_state.extend(preserved_user_entries);
    }
    Ok(UninstallSummary {
        app_id: app_id.into(),
        version: receipt.version,
        install_root: paths.root,
        removed_files,
        is_dry_run: dry_run,
        planned_actions: executor.planned_actions(),
        retained_state,
        cleanup_warnings,
        legacy_startup_notice,
        retained_removal,
    })
}

pub fn list_rollback_versions(
    app_id: &str,
    scope: InstallScope,
    current: &Version,
) -> Result<Vec<Version>> {
    let paths = InstallPaths::resolve(scope, app_id, None, current)?;
    install_journal::reject_linked_path(&paths.receipt())?;
    if let Some(receipt) = policy::load_validated_receipt(&paths.receipt(), app_id, Some(current))?
    {
        if !install_journal::same_recorded_version(&receipt.version, current) {
            return Err(preparation_error(
                "The current rollback version and receipt do not match exactly",
            ));
        }
        if !receipt.guarded_shortcut_identities.is_empty() {
            return Ok(Vec::new());
        }
        let mut paths = paths.clone();
        paths.root = receipt.install_root.clone();
        require_terminal_rollback_journal(&paths, &receipt, app_id, scope)?;
    }
    let mut versions = Vec::new();
    if paths.rollback.exists() {
        for entry in fs::read_dir(&paths.rollback).context(&paths.rollback)? {
            let entry = entry.context(&paths.rollback)?;
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if let Ok(version) = Version::parse(&name.replace('_', "-")) {
                        if version != *current {
                            versions.push(version);
                        }
                    }
                }
            }
        }
    }
    versions.sort();
    versions.dedup();
    Ok(versions)
}

fn require_terminal_rollback_journal(
    paths: &InstallPaths,
    receipt: &InstallReceipt,
    app_id: &str,
    scope: InstallScope,
) -> Result<()> {
    install_journal::reject_linked_path(&paths.journal())?;
    let journal = InstallJournal::load(paths.journal())?
        .ok_or_else(|| preparation_error("Resolve unfinished recovery before rollback: the current installation journal is missing"))?;
    if !terminal_journal_matches(&journal, app_id, paths) {
        return Err(preparation_error(
            "Resolve unfinished recovery before rollback. No installation files were changed.",
        ));
    }
    install_journal::select_attempt(
        Some(journal),
        paths,
        Some(receipt),
        app_id,
        &receipt.version,
        scope,
        false,
    )?;
    Ok(())
}

fn reject_guarded_explicit_rollback(
    receipt: &InstallReceipt,
    snapshot: &IntegrationSnapshot,
) -> Result<()> {
    if !receipt.guarded_shortcut_identities.is_empty() || snapshot.has_guarded_shortcuts() {
        return Err(preparation_error("Explicit rollback is not supported for a guarded shortcut migration. The installed version and retained recovery backup were not changed."));
    }
    Ok(())
}

pub fn rollback_to(
    app_id: &str,
    scope: InstallScope,
    current: &Version,
    target: &Version,
    dry_run: bool,
    sink: &dyn EventSink,
) -> Result<()> {
    let executor = from_mode(ExecutionMode::for_request(dry_run));
    executor.set_step("rollback");
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    if target >= current {
        return Err(Error::Validation(
            "rollback target must be older than the installed version".into(),
        ));
    }
    let paths = InstallPaths::resolve(scope, app_id, None, current)?;
    let _mutex = platform::acquire_instance_mutex(app_id, scope == InstallScope::PerMachine)?;
    retained_install::reject_pending(&paths)?;
    let source = paths.version_backup(target);
    install_journal::reject_linked_path(&source)?;
    if !source.is_dir() {
        return Err(Error::message(
            "the requested rollback version is not available locally",
        ));
    }
    let mut paths = paths;
    install_journal::reject_linked_path(&paths.receipt())?;
    let receipt: InstallReceipt =
        policy::load_validated_receipt(&paths.receipt(), app_id, Some(current))?
            .ok_or_else(|| Error::message("installation receipt not found"))?;
    if !install_journal::same_recorded_version(&receipt.version, current) {
        return Err(preparation_error(
            "The current rollback version and receipt do not match exactly",
        ));
    }
    paths.root = receipt.install_root.clone();
    install_journal::reject_linked_path(&paths.root)?;
    require_terminal_rollback_journal(&paths, &receipt, app_id, scope)?;
    // Prove the metadata belongs to this backup before closing an app or
    // touching its files. Pending or invalid new metadata cannot fall back.
    let snapshot = backup_metadata::load(&source)?;
    reject_guarded_explicit_rollback(&receipt, &snapshot)?;
    // Only ordinary rollback proceeds to state/security or application changes.
    executor.secure_state(&paths)?;
    if receipt.scope != scope.label()
        || !snapshot.arp.as_ref().is_some_and(|prior| {
            prior.app_id == app_id
                && prior.scope == scope.label()
                && prior.install_root == paths.root
                && install_journal::same_recorded_version(&prior.version, target)
        })
    {
        return Err(Error::Validation(
            "The version backup does not match this installation. AppWrap did not start rollback."
                .into(),
        ));
    }
    // Require the earlier receipt and uninstaller before changing anything, so
    // a rollback never leaves the two versions' records mixed.
    let (prior, prior_bytes) = backup_metadata::load_predecessor(&source)?;
    if prior.app_id != app_id
        || prior.scope != scope.label()
        || prior.install_root != paths.root
        || !install_journal::same_recorded_version(&prior.version, target)
    {
        return Err(Error::Validation(
            "The saved receipt does not match this installation. AppWrap did not start rollback."
                .into(),
        ));
    }
    let installer = std::env::current_exe().map_err(|source| Error::Io {
        path: PathBuf::from("current_exe"),
        source,
    })?;
    let loaded = load_installer(&installer, &[])?;
    if let Some(executable) = &loaded.manifest.package.main_executable {
        executor.stop_application_processes(executable, &paths.root)?;
    }
    let failed = paths.state.join("rollback-failed");
    if failed.exists() {
        executor.remove_dir_all(&failed)?;
    }
    if paths.root.exists() {
        executor.rename(&paths.root, &failed)?;
    }
    if let Err(error) = executor.copy_tree(&source, &paths.root) {
        if paths.root.exists() {
            let _ = executor.remove_dir_all(&paths.root);
        }
        let _ = executor.rename(&failed, &paths.root);
        return Err(error);
    }
    executor.write_bytes(&paths.receipt(), &prior_bytes)?;
    executor.register_arp(&prior)?;
    // Last, so the earlier Installed Apps values win over the generic ones.
    snapshot.restore(executor.as_ref())?;
    let mut journal = InstallJournal::new(
        app_id,
        prior.version.clone(),
        Some(current.clone()),
        paths.root.clone(),
        paths.staging.clone(),
        paths.state.join("integration-before.json"),
    );
    journal.stage = JournalStage::Complete;
    write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;
    if failed.exists() {
        let _ = executor.remove_dir_all(&failed);
    }
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: format!("Rolled back to {target}"),
    });
    Ok(())
}

pub fn check_update(
    loaded: &LoadedInstaller,
    external_keys: &[[u8; 32]],
    sink: &dyn EventSink,
) -> Result<UpdateCheckResult> {
    let feed = loaded
        .manifest
        .update
        .local_feed
        .as_ref()
        .ok_or_else(|| Error::Validation("no local update feed is configured".into()))?;
    let mut keys = external_keys.to_vec();
    keys.extend(
        loaded
            .manifest
            .security
            .trusted_public_keys
            .iter()
            .map(|key| parse_public_key(key).map(|key| key.to_bytes()))
            .collect::<Result<Vec<_>>>()?,
    );
    let result = check_local_feed(
        feed,
        &loaded.manifest.package.version,
        &loaded.manifest.update.channel,
        &keys,
    )?;
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: if result.available_version.is_some() {
            "A signed local update is available".to_owned()
        } else {
            "No newer signed local update is available".to_owned()
        },
    });
    Ok(result)
}

pub fn apply_update(
    loaded: &LoadedInstaller,
    external_keys: &[[u8; 32]],
    dry_run: bool,
    sink: &dyn EventSink,
) -> Result<InstallSummary> {
    let feed = loaded
        .manifest
        .update
        .local_feed
        .as_ref()
        .ok_or_else(|| Error::Validation("no local update feed is configured".into()))?;
    let mut keys = external_keys.to_vec();
    keys.extend(
        loaded
            .manifest
            .security
            .trusted_public_keys
            .iter()
            .map(|key| parse_public_key(key).map(|key| key.to_bytes()))
            .collect::<Result<Vec<_>>>()?,
    );
    let update = scan_local_feed(
        feed,
        &loaded.manifest.package.version,
        &loaded.manifest.update.channel,
        &keys,
    )?
    .ok_or_else(|| Error::message("no newer signed local update is available"))?;
    // Updates must land in the same scope and root the user already installed,
    // resolved from the receipt — never silently at the package default.
    let installed = policy::locate_installation(
        &loaded.manifest.package.id,
        &loaded.manifest.package.version,
    )?;
    // The license the user accepted at install time carries into updates of
    // the same package. A missing receipt (untracked install) must pass the
    // acceptance gate like any other install.
    let license_accepted = installed
        .as_ref()
        .map(|found| found.receipt.license_accepted)
        .unwrap_or(false);
    let (scope, install_root) = match installed {
        Some(found) => (found.scope, Some(found.root())),
        None => (loaded.manifest.install.default_scope, None),
    };
    install(
        InstallRequest {
            installer: update.path,
            update: true,
            scope: Some(scope),
            install_root,
            trusted_keys: keys,
            allow_untrusted: false,
            license_accepted,
            simulate: dry_run,
            ..InstallRequest::default()
        },
        sink,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_finish_action(
    loaded: &LoadedInstaller,
    root: &Path,
    index: usize,
    arguments: &[String],
    sink: &dyn EventSink,
    allow_untrusted: bool,
    dry_run: bool,
) -> Result<()> {
    let executor = from_mode(ExecutionMode::for_request(dry_run));
    executor.set_step("finish");
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    // Finish actions can execute package-supplied content; they demand the
    // same signer pinning as installation itself.
    policy::require_pinned_signer_loaded(loaded, allow_untrusted, "run the finish action")?;
    let action = loaded
        .manifest
        .install
        .finish
        .get(index)
        .or_else(|| loaded.manifest.finish.get(index))
        .ok_or_else(|| Error::Validation("finish action index is invalid".into()))?;
    // Resolve the installation through its receipt in both scopes instead of
    // assuming the manifest's default scope.
    let installed = policy::locate_installation(
        &loaded.manifest.package.id,
        &loaded.manifest.package.version,
    )?;
    let (scope, root, staging) = match installed {
        Some(found) => (found.scope, found.root(), found.staging()),
        None => {
            let scope = loaded.manifest.install.default_scope;
            let root = if !root.as_os_str().is_empty() {
                root.to_path_buf()
            } else {
                appwrap_core::paths::default_install_root(
                    scope,
                    &loaded.manifest.package.id,
                    &loaded.manifest.package.version,
                )?
            };
            let paths = InstallPaths::resolve(
                scope,
                &loaded.manifest.package.id,
                None,
                &loaded.manifest.package.version,
            )?;
            (scope, root, paths.staging)
        }
    };
    let root = root.as_path();
    let version = &loaded.manifest.package.version;
    let arch = platform::architecture();
    match action {
        FinishAction::Run {
            target,
            arguments: configured,
            ..
        } => {
            // Defense in depth: the manifest is validated at load time, but
            // re-validate before executing anything.
            appwrap_core::manifest::validate_finish_run_target(target, "finish run.target")?;
            executor.launch_application(
                root,
                target,
                &merge_arguments(configured, arguments),
                version,
                arch,
            )?
        }
        FinishAction::OpenUrl { url, .. } => {
            appwrap_core::manifest::validate_finish_url(url, "finish open_url.url")?;
            executor.open_url(url)?
        }
        FinishAction::OpenFolder { path, .. } => {
            appwrap_core::manifest::validate_finish_folder(path, "finish open_folder.path")?;
            let expanded = appwrap_core::paths::expand_tokens(path, root, version, arch);
            executor.open_folder(Path::new(&expanded))?
        }
        FinishAction::Rollback { .. } => {
            let versions = list_rollback_versions(&loaded.manifest.package.id, scope, version)?;
            let previous = versions
                .last()
                .ok_or_else(|| Error::message("no previous version is available for rollback"))?;
            rollback_to(
                &loaded.manifest.package.id,
                scope,
                version,
                previous,
                dry_run,
                sink,
            )?;
        }
        FinishAction::Custom { action, .. } => {
            let custom = loaded
                .manifest
                .actions
                .iter()
                .find(|candidate| candidate.id == *action)
                .ok_or_else(|| {
                    Error::Validation("finish action does not reference a custom action".into())
                })?;
            // Mirror the execution policy of the install path: uninstall-phase
            // and SYSTEM actions are refused, and elevation rules are enforced.
            // The user's explicit invocation of the finish action stands in
            // for approval of this one action.
            if custom.phase == ActionPhase::Uninstall {
                return Err(Error::Validation(
                    "finish actions cannot run uninstall-phase actions".into(),
                ));
            }
            if custom.run_as == ActionRunAs::System {
                return Err(Error::Validation(
                    "SYSTEM actions must run from a managed deployment service; the interactive installer refuses impersonation".into(),
                ));
            }
            if custom.run_as != ActionRunAs::Invoker && !platform::is_elevated() {
                return Err(Error::ElevationRequired);
            }
            if !dry_run && !staging.is_dir() {
                return Err(Error::message(
                    "the package staging directory is unavailable; restore the installer state directory before running this finish action",
                ));
            }
            let request = InstallRequest {
                install_root: Some(root.to_path_buf()),
                scope: Some(scope),
                approved_actions: [custom.id.clone()].into_iter().collect(),
                allow_untrusted,
                ..InstallRequest::default()
            };
            execute_action(
                executor.as_ref(),
                &loaded.manifest,
                custom,
                &staging,
                &request,
                false,
            )?;
        }
    }
    Ok(())
}

fn merge_arguments(configured: &[String], supplied: &[String]) -> Vec<String> {
    let mut arguments = configured.to_vec();
    arguments.extend(supplied.iter().cloned());
    arguments
}

fn runtime_context() -> Result<RuntimeContext> {
    let (theme, accent) = platform::system_appearance();
    Ok(RuntimeContext {
        evaluation: appwrap_core::EvaluationContext {
            os_version: platform::os_version(),
            architecture: platform::architecture(),
            per_machine: false,
            elevated: platform::is_elevated(),
            ..Default::default()
        },
        elevated: platform::is_elevated(),
        system_theme: theme,
        accent_color: accent,
        webview2_available: platform::webview2_available(),
    })
}

// The desktop wizard supplies the manifest destination as a template.
// Compare the same resolved path that the normal install would use; the
// preceding adoption check still independently binds the live default folder.
fn matches_crimson_destination(
    requested: &Path,
    verified: &Path,
    app_id: &str,
    version: &Version,
) -> Result<bool> {
    let requested = appwrap_core::paths::expand_install_root(requested, app_id, version)?;
    Ok(platform::normalize_image_path(&requested) == platform::normalize_image_path(verified))
}

#[cfg(test)]
#[test]
fn crimson_destination_uses_the_wizards_expanded_folder() {
    let version = Version::parse("0.2.4").unwrap();
    let root =
        appwrap_core::paths::default_install_root(InstallScope::PerUser, "ChatJimmyTray", &version)
            .unwrap();
    for alias in [
        Path::new("{localappdata}/Programs/ChatJimmyTray"),
        Path::new("{localappdata}/Programs/{app.id}"),
        root.as_path(),
    ] {
        assert!(matches_crimson_destination(alias, &root, "ChatJimmyTray", &version).unwrap());
    }
    assert!(!matches_crimson_destination(
        Path::new("{localappdata}/Programs/AnotherApp"),
        &root,
        "ChatJimmyTray",
        &version
    )
    .unwrap());
    assert!(matches_crimson_destination(
        Path::new("{wrong-root}/ChatJimmyTray"),
        &root,
        "ChatJimmyTray",
        &version
    )
    .is_err());
}

fn validate_request(request: &InstallRequest) -> Result<()> {
    if request.installer.as_os_str().is_empty() || !request.installer.is_file() {
        return Err(Error::Validation("installer path does not exist".into()));
    }
    if request.launch && request.no_launch {
        return Err(Error::Validation("launch and no-launch conflict".into()));
    }
    if request.silent && request.quiet {
        return Err(Error::Validation(
            "silent and quiet modes are mutually exclusive".into(),
        ));
    }
    Ok(())
}

fn validate_install_root(root: &Path, manifest: &PackageManifest) -> Result<()> {
    if root.as_os_str().is_empty() || root.file_name().is_none() {
        return Err(Error::Validation("install root must name a folder".into()));
    }
    if root.to_string_lossy().contains(['{', '}']) {
        return Err(Error::Validation(
            "install root contains an unresolved token".into(),
        ));
    }
    let normalized = root.to_string_lossy().to_ascii_lowercase();
    for forbidden in [
        "c:\\",
        "c:/",
        "\\windows",
        "/windows",
        "\\program files",
        "/program files",
    ] {
        if normalized == forbidden
            || normalized.ends_with(forbidden)
                && ["c:\\", "c:/", "\\windows", "/windows"].contains(&forbidden)
        {
            return Err(Error::Validation(
                "refusing to use a protected Windows folder as the install root".into(),
            ));
        }
    }
    if !manifest.install.allowed_roots.is_empty() {
        let allowed = manifest
            .install
            .allowed_roots
            .iter()
            .any(|allowed| root.starts_with(allowed));
        if !allowed {
            return Err(Error::Validation(
                "install root is outside the package's allowed roots".into(),
            ));
        }
    }
    Ok(())
}

fn validate_removal_root(root: &Path) -> Result<()> {
    if root.file_name().is_none() || root.parent().is_none() {
        return Err(Error::Validation(
            "refusing to remove a drive or relative root".into(),
        ));
    }
    let normalized = root.to_string_lossy().to_ascii_lowercase();
    if [
        "c:\\",
        "c:/",
        "\\windows",
        "/windows",
        "\\program files",
        "/program files",
        "\\users",
        "/users",
    ]
    .iter()
    .any(|forbidden| normalized == *forbidden || normalized.ends_with(forbidden))
    {
        return Err(Error::Validation(
            "refusing to remove a protected Windows folder".into(),
        ));
    }
    Ok(())
}

fn stop_for_update(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    root: &Path,
) -> Result<()> {
    if let Some(executable) = &manifest.package.main_executable {
        executor.stop_application_processes(executable, root)?;
    }
    Ok(())
}

fn registered_uninstaller_path(state: &Path, overlay: &OverlayInfo) -> PathBuf {
    // A same-version rebuild is a different package, even with the same
    // signing key. The signed message includes runtime, archive, and manifest.
    let mut identity = overlay.signature_message();
    identity.extend_from_slice(overlay.public_key.as_bytes());
    identity.extend_from_slice(&overlay.signature.to_bytes());
    identity.extend_from_slice(overlay.key_id.as_bytes());
    let hash = appwrap_core::integrity::sha256(&identity);
    state.join(format!("uninstall-{}.exe", hex::encode(&hash[..16])))
}

fn verify_registered_uninstaller(
    running: &Path,
    state: &Path,
    recorded: &Path,
    overlay: &OverlayInfo,
) -> Result<()> {
    let refuse = || {
        Error::Validation(
            "This is not the recorded uninstaller for this installation. Use Installed Apps to remove it. No files were removed."
                .into(),
        )
    };
    let expected = registered_uninstaller_path(state, overlay);
    // Never resolve an arbitrary path supplied by a receipt. The expected
    // image derives from the default state directory and the verified package.
    if recorded != expected {
        return Err(refuse());
    }
    let state_meta = fs::symlink_metadata(state).map_err(|_| refuse())?;
    let entry = fs::symlink_metadata(&expected).map_err(|_| refuse())?;
    if !state_meta.is_dir()
        || crate::uninstall_ownership::is_reparse(&state_meta)
        || !entry.is_file()
        || crate::uninstall_ownership::is_reparse(&entry)
        || fs::canonicalize(running).map_err(|_| refuse())?
            != fs::canonicalize(&expected).map_err(|_| refuse())?
    {
        return Err(refuse());
    }
    Ok(())
}

fn ensure_uninstaller(
    executor: &dyn InstallerExecutor,
    state: &Path,
    installer: &Path,
    expected: &OverlayInfo,
) -> Result<PathBuf> {
    // Keep the prior receipt's image intact even for a same-version rebuild.
    // Reuse only after checking the complete signed identity.
    let destination = registered_uninstaller_path(state, expected);
    if executor.mode().is_dry_run() {
        executor.copy_file(installer, &destination)?;
        return Ok(destination);
    }

    let matches_package = |path: &Path| -> Result<()> {
        let actual = read_overlay(path)?;
        if actual.runtime_hash != expected.runtime_hash
            || actual.archive_hash != expected.archive_hash
            || actual.manifest_hash != expected.manifest_hash
            || actual.public_key != expected.public_key
            || actual.signature != expected.signature
            || actual.key_id != expected.key_id
        {
            return Err(Error::Integrity(
                "The uninstaller copy does not match the verified installer package.".into(),
            ));
        }
        Ok(())
    };
    let verified_existing = || -> Result<bool> {
        use std::os::windows::fs::MetadataExt;

        match fs::symlink_metadata(&destination) {
            Ok(metadata) => {
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                if !metadata.is_file()
                    || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                {
                    return Err(Error::Validation(
                        "An existing uninstaller is not a regular file.".into(),
                    ));
                }
                matches_package(&destination)?;
                Ok(true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error).context(&destination),
        }
    };
    if verified_existing()? {
        return Ok(destination);
    }

    // The install mutex remains held across the check and publish. A failed
    // copy or verification cannot replace an image referenced by an old receipt.
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pending = state.join(format!(".uninstall-{}-{sequence}.exe", std::process::id()));
    executor.copy_file(installer, &pending)?;
    let publish = matches_package(&pending).and_then(|()| {
        if verified_existing()? {
            executor.remove_file(&pending)
        } else {
            executor.rename(&pending, &destination)
        }
    });
    if let Err(error) = publish {
        let _ = executor.remove_file(&pending);
        return Err(error);
    }
    Ok(destination)
}

type StateFileIdentity = (u64, [u8; 32]);
fn state_file_identity(path: &Path) -> Result<StateFileIdentity> {
    transaction::validate_no_links(path)?;
    let metadata = fs::symlink_metadata(path).context(path)?;
    if !metadata.is_file() {
        return Err(Error::Validation(
            "state cleanup requires a regular file".into(),
        ));
    }
    Ok((metadata.len(), appwrap_core::integrity::sha256_file(path)?))
}
fn remove_verified_state_file(
    executor: &dyn InstallerExecutor,
    path: &Path,
    expected: &StateFileIdentity,
) -> Result<()> {
    transaction::validate_no_links(path)?;
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(Error::Io {
                path: path.into(),
                source: error,
            })
        }
        Ok(_) => {}
    }
    if state_file_identity(path)? != *expected {
        return Err(Error::Integrity(format!(
            "Changed state file retained: {}",
            path.display()
        )));
    }
    executor.remove_file(path)
}

fn cleanup_uninstall_state(
    executor: &dyn InstallerExecutor,
    paths: &InstallPaths,
    reader: &ArchiveReader,
    receipt_identity: &StateFileIdentity,
    journal_identity: Option<&StateFileIdentity>,
) -> Result<(Vec<PathBuf>, Vec<String>)> {
    if executor.mode().is_dry_run() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let mut directories = BTreeSet::new();
    let entries: BTreeMap<_, _> = reader
        .entries()
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    for (relative, entry) in entries {
        let attempt = (|| -> Result<()> {
            let target = appwrap_core::archive::safe_join(&paths.staging, relative)?;
            remove_verified_state_file(executor, &target, &(entry.full_size, entry.file_hash))?;
            for parent in target.parent().into_iter().flat_map(Path::ancestors) {
                if !parent.starts_with(&paths.staging) {
                    break;
                }
                directories.insert(parent.to_path_buf());
            }
            Ok(())
        })();
        if let Err(error) = attempt {
            failures.push(error.to_string());
        }
    }
    // Empty preimages contain no preexisting user/system data. Nonempty
    // snapshots and rollback versions remain available for explicit recovery.
    let preimage = paths.state.join("integration-before.json");
    let attempt = (|| -> Result<()> {
        transaction::validate_no_links(&preimage)?;
        match fs::symlink_metadata(&preimage) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(Error::Io {
                    path: preimage.clone(),
                    source: error,
                })
            }
            Ok(metadata) if metadata.len() > 8 * 1024 * 1024 || !metadata.is_file() => {
                return Err(Error::Validation(
                    "unexpected integration preimage retained".into(),
                ))
            }
            Ok(_) => {}
        }
        let identity = state_file_identity(&preimage)?;
        let snapshot = IntegrationSnapshot::load(&preimage)?;
        if snapshot.registry.is_empty()
            && snapshot.environment.is_empty()
            && snapshot.associations.is_empty()
            && snapshot.shortcuts.is_empty()
            && !snapshot.has_guarded_shortcuts()
            && snapshot.services.is_empty()
            && snapshot.firewall.is_empty()
            && snapshot.arp.is_none()
        {
            remove_verified_state_file(executor, &preimage, &identity)?;
        } else {
            warnings.push(format!(
                "Prior user/system integration data retained: {}",
                preimage.display()
            ));
        }
        Ok(())
    })();
    if let Err(error) = attempt {
        failures.push(error.to_string());
    }
    // The earlier identity check requires the registered uninstaller to
    // be this running image. Never delete it or a receipt-provided path.
    if failures.is_empty() {
        for (path, identity) in [
            (paths.receipt(), Some(receipt_identity)),
            (paths.journal(), journal_identity),
        ] {
            if let Some(identity) = identity {
                if let Err(error) = remove_verified_state_file(executor, &path, identity) {
                    failures.push(error.to_string());
                }
            }
        }
    }
    directories.extend([
        paths.staging.clone(),
        paths.state.join("ShortcutBackup"),
        paths.logs.clone(),
        paths.rollback.clone(),
        paths.state.clone(),
    ]);
    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in directories {
        let attempt =
            transaction::validate_no_links(&directory).and_then(|()| {
                match fs::remove_dir(&directory) {
                    Ok(()) => Ok(()),
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                        ) =>
                    {
                        Ok(())
                    }
                    Err(error) => Err(Error::Io {
                        path: directory.clone(),
                        source: error,
                    }),
                }
            });
        if let Err(error) = attempt {
            failures.push(error.to_string());
        }
    }
    let mut retained = Vec::new();
    let listing = transaction::validate_no_links(&paths.state)
        .and_then(|()| fs::read_dir(&paths.state).context(&paths.state));
    match listing {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry) if retained.len() < 64 => retained.push(entry.path()),
                    Ok(_) => {
                        retained = vec![paths.state.clone()];
                        break;
                    }
                    Err(error) => failures.push(error.to_string()),
                }
            }
        }
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => failures.push(error.to_string()),
    }
    retained.sort();
    for path in &retained {
        warnings.push(format!(
            "Uninstall preserved state or unknown/user content: {}",
            path.display()
        ));
    }
    if !failures.is_empty() {
        return Err(Error::message(format!(
            "Application removal finished, but state cleanup is incomplete: {}. Retained state: {}",
            failures.join("; "),
            paths.state.display()
        )));
    }
    Ok((retained, warnings))
}

fn terminal_journal_matches(journal: &InstallJournal, app_id: &str, paths: &InstallPaths) -> bool {
    journal.schema_version == 1
        && journal.app_id == app_id
        && journal.install_root == paths.root
        && journal.staging_root == paths.staging
        && journal.registry_backup == paths.state.join("integration-before.json")
        && journal.recovery.is_none()
        && matches!(
            journal.stage,
            JournalStage::Complete | JournalStage::RolledBack
        )
}

fn read_overlay(path: &Path) -> Result<OverlayInfo> {
    appwrap_core::archive::read_overlay(path)
}

#[cfg(test)]
mod recovery_eligibility_tests {
    use super::*;
    fn owned_fixture_directory(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "appwrap-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        path
    }
    #[test]
    fn explicit_incompatible_component_stops_signed_install_before_dry_run_steps() {
        use appwrap_core::archive::{append_overlay, ArchiveWriter};
        use appwrap_core::manifest::{CompressionAlgorithm, ManifestFormat};

        #[derive(Default)]
        struct RecordingSink(std::sync::Mutex<Vec<InstallEvent>>);
        impl EventSink for RecordingSink {
            fn emit(&self, event: InstallEvent) {
                self.0.lock().unwrap().push(event);
            }
        }

        let fixture = owned_fixture_directory("component-admission");
        let app = fixture.join("app");
        fs::create_dir(&app).unwrap();
        let marker = app.join("keep.txt");
        fs::write(&marker, b"synthetic existing data").unwrap();
        let manifest = PackageManifest::parse(
            r#"
schema_version = 1
[package]
id = "component-admission-fixture"
name = "Component admission fixture"
version = "1.0.0"
publisher = "Fixture"
[[components]]
id = "core"
name = "Core"
required = true
default = true
[[components]]
id = "incompatible"
name = "Incompatible dependency"
required = false
default = false
condition = false
[[components]]
id = "optional"
name = "Optional dependent"
required = false
default = false
depends_on = ["incompatible"]
[[files]]
source = "core.txt"
destination = "{app}/core.txt"
component = "core"
[[files]]
source = "optional.txt"
destination = "{app}/optional.txt"
component = "optional"
"#,
            ManifestFormat::Toml,
        )
        .unwrap();
        let runtime = fixture.join("inert-runtime");
        let archive = fixture.join("fixture.awpkg");
        let installer = fixture.join("signed-fixture");
        let key_file = fixture.join("disposable-seed");
        fs::write(&runtime, b"inert runtime fixture, not executable").unwrap();
        fs::write(&key_file, appwrap_core::crypto::generate_signing_key()).unwrap();
        let key = appwrap_core::crypto::parse_signing_key(&key_file).unwrap();
        fs::remove_file(&key_file).unwrap();
        let mut writer = ArchiveWriter::new(
            fixture.join("spool"),
            CompressionAlgorithm::Zstd,
            64 * 1024,
            3,
            None,
        )
        .unwrap();
        writer.add_bytes(b"core", "payload/app/core.txt").unwrap();
        writer
            .add_bytes(b"optional", "payload/app/optional.txt")
            .unwrap();
        writer.finish(&manifest, &archive).unwrap();
        let (overlay, _) = append_overlay(&runtime, &archive, &installer, &key, "fixture").unwrap();
        let sink = RecordingSink::default();
        let result = install(
            InstallRequest {
                installer,
                install_root: Some(app.clone()),
                scope: Some(InstallScope::PerUser),
                components: Some(BTreeSet::from(["core".into(), "optional".into()])),
                trusted_keys: vec![overlay.public_key.to_bytes()],
                simulate: true,
                launch: false,
                no_launch: true,
                ..Default::default()
            },
            &sink,
        );
        let actual_contents = fs::read(&marker).unwrap();
        let actual_count = fs::read_dir(&app).unwrap().count();
        let events = sink.0.into_inner().unwrap();
        fs::remove_dir_all(&fixture).unwrap();
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains(
                "selected component 'optional' requires incompatible component 'incompatible'"
            ),
            "unexpected install admission result: {error}"
        );
        assert_eq!(actual_contents, b"synthetic existing data");
        assert_eq!(actual_count, 1);
        assert!(events
            .iter()
            .any(|event| matches!(event, InstallEvent::Trust { trusted: true, .. })));
        assert!(!events.iter().any(|event| matches!(
            event,
            InstallEvent::StepStarted { .. }
                | InstallEvent::ItemSimulated { .. }
                | InstallEvent::Complete { .. }
        )));
    }

    #[test]
    fn review_keeps_known_independent_choices_and_only_accepts_touched_overrides() {
        use appwrap_core::manifest::ManifestFormat;
        let mut manifest = PackageManifest::parse(
            include_str!("../../../ui/examples/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        manifest.install.shortcuts = vec![
            serde_json::from_value(serde_json::json!({"name":"Shared", "target":"{app}/App.exe", "location":"desktop", "default_enabled":true})).unwrap(),
            serde_json::from_value(serde_json::json!({"name":"Shared", "target":"{app}/App.exe", "location":"startup", "default_enabled":false})).unwrap(),
        ];
        let observed = BTreeMap::from([
            (
                "desktop:Shared".into(),
                reviewed_shortcut_choice(Err(Error::message("foreign link")), Some(false)),
            ),
            (
                "startup:Shared".into(),
                reviewed_shortcut_choice(Ok(true), Some(true)),
            ),
        ]);
        assert!(!reviewed_shortcut_choice(
            Err(Error::message("legacy unknown")),
            None
        ));
        let mut request = InstallRequest {
            shortcuts: BTreeMap::from([
                ("desktop:Shared".into(), true),
                ("startup:Shared".into(), false),
            ]),
            ..Default::default()
        };
        let untouched = effective_shortcut_choices(
            &manifest,
            &explicit_desktop_shortcut_choices(&request),
            Some(&observed),
        );
        assert!(!untouched["desktop:Shared"]);
        assert!(untouched["startup:Shared"]);
        request
            .explicit_shortcut_changes
            .insert("startup:Shared".into());
        let changed = effective_shortcut_choices(
            &manifest,
            &explicit_desktop_shortcut_choices(&request),
            Some(&observed),
        );
        assert!(!changed["desktop:Shared"]);
        assert!(!changed["startup:Shared"]);
    }
    #[test]
    fn shortcut_alias_preserves_old_on_off_and_only_exact_signed_command() {
        use appwrap_core::manifest::{ManifestFormat, ShortcutRename};
        let mut old = PackageManifest::parse(
            include_str!("../../../ui/examples/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        let desktop:ShortcutDefinition=serde_json::from_value(serde_json::json!({"name":"TrayPad Desktop","target":"{app}/App.exe","location":"desktop"})).unwrap();
        let mut menu = desktop.clone();
        menu.location = ShortcutLocation::StartMenu;
        menu.name = "TrayPad".into();
        let mut startup = desktop.clone();
        startup.location = ShortcutLocation::Startup;
        startup.name = "Start TrayPad at login".into();
        startup.arguments = "--tray".into();
        old.install.shortcuts = vec![desktop, menu, startup];
        old.install.default_scope = InstallScope::PerUser;
        let mut next = old.clone();
        next.install.shortcuts[0].name = "TrayPad".into();
        next.install.shortcut_renames = vec![ShortcutRename {
            location: ShortcutLocation::Desktop,
            previous_name: "TrayPad Desktop".into(),
            name: "TrayPad".into(),
        }];
        assert!(shortcut_alias_contract(&old, &next).unwrap().is_some());
        for enabled in [false, true] {
            let prior = BTreeMap::from([
                ("desktop:TrayPad Desktop".into(), enabled),
                ("start_menu:TrayPad".into(), true),
                ("startup:Start TrayPad at login".into(), false),
            ]);
            let choices = effective_shortcut_choices(&next, &BTreeMap::new(), Some(&prior));
            assert_eq!(choices["desktop:TrayPad"], enabled);
            assert!(choices["start_menu:TrayPad"]);
            assert!(!choices["startup:Start TrayPad at login"]);
            assert!(!choices.contains_key("desktop:TrayPad Desktop"));
        }
        let fresh = effective_shortcut_choices(&next, &BTreeMap::new(), None);
        assert!(fresh["desktop:TrayPad"]);
        assert!(fresh["start_menu:TrayPad"]);
        let mut wrong = next.clone();
        wrong.install.shortcuts[0].arguments = "different".into();
        assert!(shortcut_alias_contract(&old, &wrong).is_err());
        let mut wrong = next.clone();
        wrong.install.shortcuts[0].target = "{app}/{version}/App.exe".into();
        assert!(shortcut_alias_contract(&old, &wrong).is_err());
        let mut wrong = old.clone();
        wrong.install.shortcuts.remove(0);
        assert!(shortcut_alias_contract(&wrong, &next).is_err());
        assert!(shortcut_alias_contract(&next, &next).unwrap().is_some());
        let mut wrong = next.clone();
        wrong.install.shortcuts[0].icon = Some("{app}/Other.ico".into());
        assert!(shortcut_alias_contract(&next, &wrong).is_err());
    }
    #[test]
    fn alias_resume_binds_signed_actual_key_and_fresh_rows_without_ordinary_fallback() {
        use appwrap_core::manifest::{ManifestFormat, ShortcutRename};
        let mut old = PackageManifest::parse(
            include_str!("../../../ui/examples/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        let old_link: ShortcutDefinition = serde_json::from_value(serde_json::json!({
            "name":"TrayPad Desktop", "target":"{app}/App.exe","location":"desktop"
        }))
        .unwrap();
        old.install.shortcuts = vec![old_link];
        old.security.require_payload_signature = true;
        let mut next = old.clone();
        next.install.shortcuts[0].name = "TrayPad".into();
        next.install.shortcut_renames = vec![ShortcutRename {
            location: ShortcutLocation::Desktop,
            previous_name: "TrayPad Desktop".into(),
            name: "TrayPad".into(),
        }];
        let key = "desktop:TrayPad".to_string();
        let mut receipt: InstallReceipt = serde_json::from_value(serde_json::json!({
            "schema_version":1, "app_id":"fixture","name":"Fixture","version":"1.5.0",
            "publisher":"Fixture","install_root":"fixture","scope":"per-user",
            "installed_at":1,"uninstaller":"fixture.exe","estimated_size":1,"component_ids":[],
            "rollback_available":false,"shortcut_choices":{}
        }))
        .unwrap();
        let mut snapshot: IntegrationSnapshot = serde_json::from_value(serde_json::json!({
            "registry":{},"environment":{},"associations":{},"shortcuts":[],
            "guarded_alias_contract":true,"services":[],"firewall":[],"arp":null
        }))
        .unwrap();
        for previous in [&old, &next] {
            for enabled in [false, true] {
                let actual_key = previous.install.shortcuts[0].choice_key();
                // Contradictory legacy key must not override actual signed current key.
                receipt.shortcut_choices = Some(BTreeMap::from([
                    ("desktop:TrayPad Desktop".into(), !enabled),
                    (key.clone(), !enabled),
                    (actual_key.clone(), enabled),
                ]));
                let expected =
                    resolved_predecessor_alias_choices(previous, &next, &receipt).unwrap();
                assert_eq!(expected[&key], enabled);
                snapshot.guarded_alias_choices = expected.clone();
                assert!(require_saved_alias_choices(&snapshot, &expected, false).is_ok());
                let changed = BTreeMap::from([(key.clone(), !enabled)]);
                assert!(require_saved_alias_choices(&snapshot, &changed, false).is_err());
                receipt
                    .shortcut_choices
                    .as_mut()
                    .unwrap()
                    .remove(&actual_key);
                assert!(resolved_predecessor_alias_choices(previous, &next, &receipt).is_err());
            }
        }
        for enabled in [false, true] {
            let expected = BTreeMap::from([(key.clone(), enabled)]);
            snapshot.guarded_alias_choices = expected.clone();
            snapshot.shortcuts.clear();
            let row = transaction::ShortcutSnapshot {
                definition: next.install.shortcuts[0].clone(),
                path: PathBuf::from("synthetic.lnk"),
                backup: None,
                guarded_remove: None,
                guarded_create: true,
                created_identity: None,
            };
            assert_eq!(
                require_saved_alias_choices(&snapshot, &expected, true).is_ok(),
                !enabled
            );
            snapshot.shortcuts.push(row.clone());
            assert_eq!(
                require_saved_alias_choices(&snapshot, &expected, true).is_ok(),
                enabled
            );
            snapshot.shortcuts.push(row.clone());
            assert!(require_saved_alias_choices(&snapshot, &expected, true).is_err());
            snapshot.shortcuts.pop();
            snapshot.shortcuts[0].guarded_create = false;
            snapshot.shortcuts[0].definition.name = "traypad".into();
            assert!(require_saved_alias_choices(&snapshot, &expected, true).is_err());
        }
        assert!(!ordinary_shortcut_allowed(
            &next,
            &next.install.shortcuts[0]
        ));
        let mut menu = next.install.shortcuts[0].clone();
        menu.location = ShortcutLocation::StartMenu;
        assert!(ordinary_shortcut_allowed(&next, &menu));
        assert!(reject_guarded_explicit_rollback(&receipt, &snapshot).is_err());
        for field in ["id", "name", "publisher"] {
            let mut changed = next.clone();
            match field {
                "id" => changed.package.id = "different-app".into(),
                "name" => changed.package.name = "Different app".into(),
                _ => changed.package.publisher = "Different publisher".into(),
            }
            assert!(shortcut_alias_contract(&old, &changed).is_err(), "{field}");
        }
    }
    #[test]
    fn disabled_alias_does_not_inspect_or_own_legacy_or_foreign_link() {
        use appwrap_core::manifest::{ManifestFormat, ShortcutRename};
        let mut old = PackageManifest::parse(
            include_str!("../../../ui/examples/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        let desktop:ShortcutDefinition=serde_json::from_value(serde_json::json!({"name":"TrayPad Desktop","target":"{app}/App.exe","location":"desktop"})).unwrap();
        old.install.shortcuts = vec![desktop];
        old.security.require_payload_signature = true;
        let mut next = old.clone();
        next.install.shortcuts[0].name = "TrayPad".into();
        next.install.shortcut_renames = vec![ShortcutRename {
            location: ShortcutLocation::Desktop,
            previous_name: "TrayPad Desktop".into(),
            name: "TrayPad".into(),
        }];
        let mut r:InstallReceipt=serde_json::from_value(serde_json::json!({"schema_version":1,"app_id":"fixture","name":"Fixture","version":"1.5.0","publisher":"Fixture","install_root":"fixture","scope":"per-user","installed_at":1,"uninstaller":"fixture.exe","estimated_size":1,"component_ids":[],"rollback_available":false,"shortcut_choices":{"desktop:TrayPad Desktop":false}})).unwrap();
        // A deliberately nonabsolute nonexistent root is never opened for a
        // remembered disabled choice; a foreign link cannot be adopted by name.
        let plan = verified_shortcut_alias(&old, &next, &r, Path::new("unopened-fixture"))
            .unwrap()
            .unwrap();
        assert!(!plan.enabled);
        assert!(plan.rename.is_none());
        assert!(plan.identity.is_none());
        let mut choices = r.shortcut_choices.clone().unwrap();
        preserve_alias_choice(&plan, &mut choices);
        assert_eq!(choices.get("desktop:TrayPad"), Some(&false));
        assert!(!choices.contains_key("desktop:TrayPad Desktop"));
        r.shortcut_choices = Some(choices);
        r.guarded_shortcut_identities
            .insert("desktop:TrayPad".into(), None);
        assert!(guarded_uninstall_identity(&r, "desktop:TrayPad")
            .unwrap()
            .is_none());
        r.shortcut_choices
            .as_mut()
            .unwrap()
            .insert("desktop:TrayPad".into(), true);
        assert!(guarded_uninstall_identity(&r, "desktop:TrayPad").is_err());
        let recorded = platform::ShortcutIdentity {
            volume: 1,
            index: 2,
            sha256: "a".repeat(64),
        };
        r.guarded_shortcut_identities
            .insert("desktop:TrayPad".into(), Some(recorded.clone()));
        assert_eq!(
            guarded_uninstall_identity(&r, "desktop:TrayPad").unwrap(),
            Some(&recorded)
        );
        assert_ne!(
            guarded_uninstall_identity(&r, "desktop:TrayPad").unwrap(),
            Some(&platform::ShortcutIdentity {
                volume: 1,
                index: 3,
                sha256: "a".repeat(64)
            })
        );
        r.shortcut_choices = None;
        assert!(guarded_uninstall_identity(&r, "desktop:TrayPad").is_err());
        assert!(verified_shortcut_alias(&old, &next, &r, Path::new("unopened-fixture")).is_err());
    }
    #[test]
    fn shortcut_choices_keep_independent_desktop_and_login_preferences() {
        use appwrap_core::manifest::{ManifestFormat, ShortcutLocation};
        let mut manifest = PackageManifest::parse(
            include_str!("../../../ui/examples/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        let mut desktop: ShortcutDefinition = serde_json::from_value(serde_json::json!({"name": "Same App", "target": "{app}/App.exe", "location": "desktop"})).unwrap();
        desktop.name = "Same App".into();
        desktop.location = ShortcutLocation::Desktop;
        desktop.default_enabled = true;
        let mut login = desktop.clone();
        login.location = ShortcutLocation::Startup;
        let mut new_menu = desktop.clone();
        new_menu.location = ShortcutLocation::StartMenu;
        manifest.install.shortcuts = vec![desktop, login, new_menu];
        let previous = BTreeMap::from([
            ("desktop:Same App".into(), true),
            ("startup:Same App".into(), false),
        ]);
        let choices = effective_shortcut_choices(&manifest, &BTreeMap::new(), Some(&previous));
        assert!(choices["desktop:Same App"]);
        assert!(!choices["startup:Same App"]);
        assert!(!choices["start_menu:Same App"]);
        let chosen = BTreeMap::from([
            ("Same App".into(), false),
            ("startup:Same App".into(), true),
        ]);
        let choices = effective_shortcut_choices(&manifest, &chosen, Some(&previous));
        assert!(!choices["desktop:Same App"]);
        assert!(choices["startup:Same App"]);
        assert!(!choices["start_menu:Same App"]);
        let fresh = effective_shortcut_choices(&manifest, &BTreeMap::new(), None);
        assert!(fresh.values().all(|enabled| *enabled));
    }

    #[test]
    fn state_cleanup_refuses_modified_bytes_and_leaves_unknown_content() {
        let root = owned_fixture_directory("state-cleanup");
        let known = root.join("known");
        let unknown = root.join("user-data");
        fs::write(&known, b"verified").unwrap();
        fs::write(&unknown, b"user content").unwrap();
        let identity = state_file_identity(&known).unwrap();
        fs::write(&known, b"changed").unwrap();
        let executor = from_mode(ExecutionMode::for_request(false));
        assert!(remove_verified_state_file(executor.as_ref(), &known, &identity).is_err());
        assert_eq!(fs::read(&known).unwrap(), b"changed");
        assert_eq!(fs::read(&unknown).unwrap(), b"user content");
        let actual = state_file_identity(&known).unwrap();
        remove_verified_state_file(executor.as_ref(), &known, &actual).unwrap();
        assert!(!known.exists());
        assert!(unknown.exists());
        fs::remove_file(unknown).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn guarded_recovery_refusal_is_durable_before_reverse_action_and_blocks_restart() {
        let base = owned_fixture_directory("alias-recovery-hold");
        let root = base.join("App");
        let state = base.join("State");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&state).unwrap();
        let paths = InstallPaths {
            per_machine: false,
            root: root.clone(),
            staging: state.join("Staging"),
            state: state.clone(),
            rollback: state.join("Versions"),
            logs: state.join("Logs"),
        };
        let previous = Version::parse("1.0.0").unwrap();
        let current = Version::parse("2.0.0").unwrap();
        let mut journal = InstallJournal::new(
            "fixture",
            current.clone(),
            Some(previous),
            root.clone(),
            paths.staging.clone(),
            state.join("integration-before.json"),
        );
        journal.stage = JournalStage::Complete;
        let payload = root.join("owned.dat");
        let receipt = paths.receipt();
        let raced_old = base.join("Old.lnk");
        fs::write(&payload, b"current payload").unwrap();
        fs::write(&receipt, b"current receipt").unwrap();
        let executor = from_mode(ExecutionMode::Live);
        let result = guarded_recovery_with_durable_hold(
            &paths,
            None,
            &mut journal,
            executor.as_ref(),
            || {
                let durable: InstallJournal =
                    serde_json::from_slice(&fs::read(paths.journal()).unwrap()).unwrap();
                assert_eq!(durable.stage, JournalStage::Failed);
                assert!(durable.recovery.is_some());
                // Inject a foreign old link after the durable recovery hold.
                fs::write(&raced_old, b"foreign old").unwrap();
                Err(Error::Validation("foreign destination occupied".into()))
            },
        );
        assert!(result.is_err());
        let durable: InstallJournal =
            serde_json::from_slice(&fs::read(paths.journal()).unwrap()).unwrap();
        assert!(!terminal_journal_matches(&durable, "fixture", &paths));
        assert!(install_journal::select_attempt(
            Some(durable),
            &paths,
            None,
            "fixture",
            &current,
            InstallScope::PerUser,
            true
        )
        .is_err());
        assert_eq!(fs::read(&payload).unwrap(), b"current payload");
        assert_eq!(fs::read(&receipt).unwrap(), b"current receipt");
        assert_eq!(fs::read(&raced_old).unwrap(), b"foreign old");
        fs::remove_file(payload).unwrap();
        fs::remove_file(receipt).unwrap();
        fs::remove_file(raced_old).unwrap();
        fs::remove_file(paths.journal()).unwrap();
        fs::remove_dir(root).unwrap();
        fs::remove_dir(state).unwrap();
        fs::remove_dir(base).unwrap();
    }
    #[test]
    fn earlier_ordinary_backup_cannot_admit_alias_or_successor_rollback_after_failed_recovery() {
        let base = owned_fixture_directory("alias-legacy-history");
        let root = base.join("App");
        let state = base.join("State");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&state).unwrap();
        let paths = InstallPaths {
            per_machine: false,
            root: root.clone(),
            staging: state.join("Staging"),
            state: state.clone(),
            rollback: state.join("Versions"),
            logs: state.join("Logs"),
        };
        fs::create_dir(&paths.rollback).unwrap();
        let older = Version::parse("1.0.0").unwrap();
        let current = Version::parse("1.5.0").unwrap();
        let next = Version::parse("1.6.0").unwrap();
        let prior_uninstaller = state.join("Uninstall-1.exe");
        fs::write(&prior_uninstaller, b"synthetic prior uninstaller").unwrap();
        let mut prior: InstallReceipt = serde_json::from_value(serde_json::json!({
            "schema_version":1,"app_id":"fixture","name":"Fixture","version":"1.0.0",
            "publisher":"Fixture","install_root":&root,"scope":"per-user",
            "installed_at":1,"uninstaller":&prior_uninstaller,"estimated_size":1,
            "component_ids":[],"rollback_available":false
        }))
        .unwrap();
        let backup = paths.version_backup(&older);
        fs::create_dir(&backup).unwrap();
        let saved_payload = backup.join("owned.dat");
        fs::write(&saved_payload, b"earlier version").unwrap();
        let snapshot: IntegrationSnapshot = serde_json::from_value(serde_json::json!({
            "registry":{},"environment":{},"associations":{},"shortcuts":[],
            "services":[],"firewall":[],"arp":&prior
        }))
        .unwrap();
        let prior_bytes = serde_json::to_vec(&prior).unwrap();
        let executor = from_mode(ExecutionMode::Live);
        backup_metadata::save(executor.as_ref(), &backup, &snapshot).unwrap();
        backup_metadata::save_predecessor(
            executor.as_ref(),
            &backup,
            &prior_bytes,
            &prior_uninstaller,
        )
        .unwrap();
        assert!(!backup_metadata::load(&backup)
            .unwrap()
            .has_guarded_shortcuts());
        let (_, bytes) = backup_metadata::load_predecessor(&backup).unwrap();
        assert_eq!(bytes, prior_bytes);
        prior.version = current.clone();
        let current_bytes = serde_json::to_vec(&prior).unwrap();
        fs::write(paths.receipt(), &current_bytes).unwrap();
        let active_payload = root.join("owned.dat");
        fs::write(&active_payload, b"current version").unwrap();
        let mut journal = InstallJournal::new(
            "fixture",
            current.clone(),
            Some(older),
            root.clone(),
            paths.staging.clone(),
            state.join("integration-before.json"),
        );
        journal.stage = JournalStage::Complete;
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal).unwrap();
        assert!(require_terminal_rollback_journal(
            &paths,
            &prior,
            "fixture",
            InstallScope::PerUser
        )
        .is_ok());
        assert!(backup_metadata::admit_guarded_alias_history(
            &paths.rollback,
            Some(&paths.version_backup(&current))
        )
        .is_err());
        // Model the prior vulnerable runtime's retained ordinary backup
        // during failed alias recovery. Current runtime refuses its own
        // ordinary rollback entrypoint even though the earlier backup parses.
        journal.version = next;
        journal.previous_version = Some(current.clone());
        journal.stage = JournalStage::Failed;
        journal.recovery = Some(appwrap_core::journal::RecoveryRecord {
            reason: "synthetic guarded recovery hold".into(),
            backup_path: None,
            failed_steps: vec!["foreign old".into()],
        });
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal).unwrap();
        assert!(require_terminal_rollback_journal(
            &paths,
            &prior,
            "fixture",
            InstallScope::PerUser
        )
        .is_err());
        assert_eq!(fs::read(paths.receipt()).unwrap(), current_bytes);
        assert_eq!(fs::read(&active_payload).unwrap(), b"current version");
        assert_eq!(fs::read(&saved_payload).unwrap(), b"earlier version");
        assert_eq!(
            backup_metadata::load_predecessor(&backup).unwrap().1,
            prior_bytes
        );
        // This whole folder is the newly created, app-owned synthetic fixture.
        fs::remove_dir_all(&base).unwrap();
    }
    #[test]
    fn terminal_journal_reuse_requires_matching_owned_paths_and_no_recovery() {
        let paths = InstallPaths {
            per_machine: false,
            root: PathBuf::from("owned/app"),
            staging: PathBuf::from("owned/state/Staging"),
            state: PathBuf::from("owned/state"),
            rollback: PathBuf::from("owned/state/Versions"),
            logs: PathBuf::from("owned/state/Logs"),
        };
        let mut journal = InstallJournal::new(
            "fixture",
            Version::parse("1.0.0").unwrap(),
            None,
            paths.root.clone(),
            paths.staging.clone(),
            paths.state.join("integration-before.json"),
        );
        assert!(!terminal_journal_matches(&journal, "fixture", &paths));
        for stage in [JournalStage::Complete, JournalStage::RolledBack] {
            journal.stage = stage;
            assert!(terminal_journal_matches(&journal, "fixture", &paths));
            assert!(!terminal_journal_matches(&journal, "other", &paths));
            let mut foreign = journal.clone();
            foreign.install_root = PathBuf::from("foreign");
            assert!(!terminal_journal_matches(&foreign, "fixture", &paths));
            let mut unresolved = journal.clone();
            unresolved.recovery = Some(appwrap_core::journal::RecoveryRecord {
                reason: "unresolved".into(),
                backup_path: None,
                failed_steps: vec!["failed".into()],
            });
            assert!(!terminal_journal_matches(&unresolved, "fixture", &paths));
        }
        journal.stage = JournalStage::Failed;
        assert!(!terminal_journal_matches(&journal, "fixture", &paths));
    }
}

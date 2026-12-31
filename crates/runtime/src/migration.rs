//! CrimsonInstall → AppWrap same-app migration.
//!
//! A package that declares `[migration.crimson_install]` is asserting "I am
//! the same application as the CrimsonInstall installation on this machine."
//! This module is the only place that decides whether that assertion holds.
//!
//! Adoption is explicit, verified, and reversible:
//!
//! 1. **Probe.** Read the CrimsonInstall Apps & Features entry, the
//!    `install.json` it writes into the install folder, and the on-disk
//!    layout. All of these must agree with the declared identity
//!    (`program_name`, `exe_name`, optional `publisher`) **and** with each
//!    other. Anything missing, mismatched, or ambiguous is a rejection
//!    with every reason listed — never a warning, never a guess.
//! 2. **Adopt in place.** The existing install root becomes the AppWrap
//!    install root, so the user's scope choice, custom folder, settings,
//!    data, file associations, and Start-at-login entry are kept. The
//!    normal installer then runs on top of it (backup → payload →
//!    integrations), exactly as if it were an upgrade of an AppWrap install.
//! 3. **Finalize.** Only after the AppWrap receipt and Apps & Features
//!    entry are registered and verified does the migration drop the
//!    CrimsonInstall entry, rename the now-stale `Uninstall.exe` (kept,
//!    never deleted), and remove the legacy "Uninstall <name>" Start Menu
//!    shortcut whose target no longer exists. `install.json` is kept in
//!    place untouched; a verbatim copy is kept in the migration audit
//!    record. A failed migration compensates in reverse order inside
//!    `finalize_adoption` (uninstaller renamed back, shortcut restored,
//!    uninstall key values rewritten from the audit record) and then rolls
//!    back to the pre-migration backup; the old copy and its uninstaller
//!    stay usable.
//!
//! Unknown folders with no AppWrap receipt are never adopted and never
//! overwritten: the receipt check in the installer is not bypassed for
//! anything except a fully verified CrimsonInstall same-app installation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use appwrap_core::condition::RegistryHive;
use appwrap_core::journal::InstallReceipt;
use appwrap_core::manifest::{CrimsonInstallAdoption, InstallScope};
use appwrap_core::{Error, Result, Version};

use crate::model::EventSink;
use crate::platform;
use crate::sink::InstallerExecutor;

const UNINSTALL_BASE_USER: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
const UNINSTALL_BASE_MACHINE: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

/// The result of probing a machine for a CrimsonInstall installation of
/// the declared app.
#[derive(Debug)]
pub enum CrimsonInstallProbe {
    /// No CrimsonInstall Apps & Features entry for the declared app.
    NotFound,
    /// A verified same-app installation; adoption is safe.
    Present(Box<CrimsonInstallCandidate>),
    /// Something was found but identity verification failed. Never adopted.
    Rejected { reasons: Vec<String> },
}

/// A CrimsonInstall installation that passed every identity check.
#[derive(Debug, Clone, Serialize)]
pub struct CrimsonInstallCandidate {
    pub program_name: String,
    pub exe_name: String,
    pub publisher: String,
    /// Version string as recorded by CrimsonInstall (kept verbatim).
    pub version_string: String,
    pub install_dir: PathBuf,
    /// "per-user" or "per-machine", matching where CrimsonInstall wrote it.
    pub scope_label: String,
    /// "HKCU" or "HKLM".
    pub registry_hive: String,
    /// Full registry path of the CrimsonInstall Apps & Features entry.
    pub uninstall_key: String,
    pub file_count: usize,
    pub association_count: usize,
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    pub autostart: bool,
}

impl CrimsonInstallCandidate {
    /// The AppWrap scope matching the CrimsonInstall install.
    pub fn scope(&self) -> InstallScope {
        if self.registry_hive == "HKLM" {
            InstallScope::PerMachine
        } else {
            InstallScope::PerUser
        }
    }

    /// Synthesize the "previous installation" receipt the update flow needs
    /// to treat the CrimsonInstall copy as the install to upgrade. Never
    /// written to disk as-is; used for root backup and rollback registration.
    fn synthesize_receipt(&self, app_id: &str) -> InstallReceipt {
        let version = Version::parse(&self.version_string)
            .unwrap_or_else(|_| Version::parse("0.0.0").expect("0.0.0 is a valid version"));
        InstallReceipt {
            schema_version: 1,
            app_id: app_id.to_string(),
            namespaced_arp: false,
            name: self.program_name.clone(),
            version,
            publisher: self.publisher.clone(),
            install_root: self.install_dir.clone(),
            scope: self.scope_label.clone(),
            installed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            // The legacy uninstaller is the only guaranteed-present
            // uninstaller in every failure state before adoption completes.
            uninstaller: self.install_dir.join("Uninstall.exe"),
            estimated_size: 0,
            component_ids: Vec::new(),
            previous_version: None,
            rollback_available: false,
            license_accepted: false,
            shortcut_choices: None,
            guarded_shortcut_identities: Default::default(),
        }
    }

    /// Receipt used to pre-populate the rollback snapshot.
    pub fn previous_receipt(&self, app_id: &str) -> InstallReceipt {
        self.synthesize_receipt(app_id)
    }
}

/// The uninstaller can prove ownership only for the exact default per-user
/// root. Use the same predicate here and in uninstall. A recognized legacy
/// package is not necessarily safe to adopt.
pub(crate) fn supports_owned_removal(
    scope: InstallScope,
    installed: &Path,
    expected: &Path,
) -> bool {
    scope == InstallScope::PerUser && installed == expected
}

/// Refuse a legacy cutover before it makes an installation this version
/// cannot remove. Do not redirect either path, edit identifiers, or treat
/// a recognized but unsupported predecessor as a new install.
pub fn require_removable_adoption(
    candidate: &CrimsonInstallCandidate,
    scope: InstallScope,
    app_id: &str,
    version: &Version,
) -> Result<()> {
    let expected = appwrap_core::paths::default_install_root(scope, app_id, version)?;
    if scope != candidate.scope()
        || !supports_owned_removal(scope, &candidate.install_dir, &expected)
    {
        return Err(Error::Validation(
            "This CrimsonInstall copy cannot be adopted safely: AppWrap cannot uninstall it at its current path or scope. No installation changes were made.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn adoption_removal_requires_exact_per_user_root() {
    let expected = Path::new(r"C:\Users\Lab\AppData\Local\Programs\ChatJimmyTray");
    let other = Path::new(r"C:\Users\Lab\AppData\Local\Programs\chatjimmy-tray");
    assert!(supports_owned_removal(
        InstallScope::PerUser,
        expected,
        expected
    ));
    assert!(!supports_owned_removal(
        InstallScope::PerUser,
        expected,
        other
    ));
    assert!(!supports_owned_removal(
        InstallScope::PerMachine,
        expected,
        expected
    ));
}

/// Human-readable preview of what adoption will do; shown before anything
/// changes, and serialized as `--json` output for scripting.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationPreview {
    pub action: &'static str,
    pub program_name: String,
    pub exe_name: String,
    pub publisher: String,
    pub version_string: String,
    pub install_dir: PathBuf,
    pub scope: String,
    pub registry_hive: String,
    pub uninstall_key: String,
    pub keeps: Vec<String>,
    pub replaces: Vec<String>,
    pub removes: Vec<String>,
    pub rollback: String,
}

pub(crate) const LEGACY_STARTUP_WARNING: &str = "A sign-in entry from CrimsonInstall can remain after uninstall. In Windows Settings > Apps > Startup, turn off the old entry only if you recognize it.";

impl CrimsonInstallCandidate {
    pub fn preview(&self) -> MigrationPreview {
        MigrationPreview {
            action: "adopt-crimson-install",
            program_name: self.program_name.clone(),
            exe_name: self.exe_name.clone(),
            publisher: self.publisher.clone(),
            version_string: self.version_string.clone(),
            install_dir: self.install_dir.clone(),
            scope: self.scope_label.clone(),
            registry_hive: self.registry_hive.clone(),
            uninstall_key: self.uninstall_key.clone(),
            keeps: vec![
                format!(
                    "The install folder {} (user-selected location is kept)",
                    self.install_dir.display()
                ),
                "All files and data stored in the install folder".into(),
                "Existing main program shortcuts are kept. An old Start Menu shortcut can remain after uninstall. Remove it manually only if you recognize it.".into(),
                "The existing Start-at-login choice is kept during migration.".into(),
                LEGACY_STARTUP_WARNING.into(),
                "File associations and Open With registration".into(),
                "Component selection recorded by the CrimsonInstall installer".into(),
            ],
            replaces: vec![
                "The CrimsonInstall Apps & Features entry is removed after the AppWrap entry is registered (same install folder, one entry)".into(),
                "The AppWrap uninstaller becomes the Apps & Features uninstaller".into(),
            ],
            removes: vec![format!(
                "The legacy Start Menu shortcut 'Uninstall {}.lnk' (its target is retired)",
                self.program_name
            )],
            rollback: "If anything fails, the previous installation (including install.json and Uninstall.exe) is restored from the pre-migration backup; the old uninstaller remains usable.".into(),
        }
    }
}

/// install.json as written by CrimsonInstall. Unknown fields are ignored;
/// missing fields fall back to defaults so a partially written record is
/// diagnosed by the checks rather than by the parser.
#[derive(Debug, Clone, Deserialize)]
struct CrimsonInstallRecord {
    #[serde(default)]
    program_name: String,
    #[serde(default)]
    exe_name: String,
    #[serde(default)]
    install_dir: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    publisher: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    associations: Vec<serde_json::Value>,
    #[serde(default)]
    desktop_shortcut: bool,
    #[serde(default)]
    start_menu_shortcut: bool,
    #[serde(default)]
    autostart: bool,
}

fn normalize_path(value: &str) -> String {
    let mut text = value.replace('/', "\\").to_ascii_lowercase();
    if let Some(stripped) = text.strip_prefix("\\\\?\\unc\\") {
        text = format!("\\\\{stripped}");
    } else if let Some(stripped) = text.strip_prefix("\\\\?\\") {
        text = stripped.to_string();
    }
    while text.ends_with('\\') {
        text.pop();
    }
    text
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    normalize_path(&a.to_string_lossy()) == normalize_path(&b.to_string_lossy())
}

fn string_value(value: &appwrap_core::manifest::RegistryValue) -> Option<String> {
    use appwrap_core::manifest::RegistryValue;
    match value {
        RegistryValue::String(text) | RegistryValue::ExpandString(text) => Some(text.clone()),
        _ => None,
    }
}

fn read_string(
    executor: &dyn InstallerExecutor,
    hive: RegistryHive,
    path: &str,
    name: &str,
) -> Option<String> {
    executor
        .read_registry_value(hive, path, name)
        .ok()
        .flatten()
        .as_ref()
        .and_then(string_value)
}

/// One hive's uninstall entry for the declared program.
struct HiveCandidate {
    hive: RegistryHive,
    hive_label: &'static str,
    scope_label: &'static str,
    install_location: String,
    uninstall_string: String,
    display_icon: Option<String>,
    display_version: Option<String>,
    publisher: Option<String>,
}

/// Probe both registry hives for the declared CrimsonInstall installation.
pub fn probe_crimson_install(
    executor: &dyn InstallerExecutor,
    adoption: &CrimsonInstallAdoption,
) -> CrimsonInstallProbe {
    let mut reasons = Vec::new();
    let mut found: Vec<HiveCandidate> = Vec::new();
    for (hive, hive_label, scope_label, base) in [
        (RegistryHive::Hkcu, "HKCU", "per-user", UNINSTALL_BASE_USER),
        (
            RegistryHive::Hklm,
            "HKLM",
            "per-machine",
            UNINSTALL_BASE_MACHINE,
        ),
    ] {
        let key = format!("{base}\\{}", adoption.program_name);
        let display_name = read_string(executor, hive, &key, "DisplayName");
        let install_location = read_string(executor, hive, &key, "InstallLocation");
        let uninstall_string = read_string(executor, hive, &key, "UninstallString");
        if display_name.is_none() && install_location.is_none() && uninstall_string.is_none() {
            // No entry (or fully unreadable) in this hive.
            continue;
        }
        let mut hive_reasons = Vec::new();
        let display_name = display_name.unwrap_or_else(|| {
            hive_reasons.push(format!("{key} is missing DisplayName"));
            String::new()
        });
        let install_location = install_location.unwrap_or_else(|| {
            hive_reasons.push(format!("{key} is missing InstallLocation"));
            String::new()
        });
        let uninstall_string = uninstall_string.unwrap_or_else(|| {
            hive_reasons.push(format!("{key} is missing UninstallString"));
            String::new()
        });
        if !display_name.is_empty() && !display_name.eq_ignore_ascii_case(&adoption.program_name) {
            hive_reasons.push(format!(
                "the {hive_label} entry DisplayName '{display_name}' does not match declared program_name '{}'",
                adoption.program_name
            ));
        }
        reasons.extend(hive_reasons);
        found.push(HiveCandidate {
            hive,
            hive_label,
            scope_label,
            install_location,
            uninstall_string,
            display_icon: read_string(executor, hive, &key, "DisplayIcon"),
            display_version: read_string(executor, hive, &key, "DisplayVersion"),
            publisher: read_string(executor, hive, &key, "Publisher"),
        });
    }
    if found.is_empty() {
        return if reasons.is_empty() {
            CrimsonInstallProbe::NotFound
        } else {
            CrimsonInstallProbe::Rejected { reasons }
        };
    }
    if found.len() > 1 {
        reasons.push(
            "both a per-user and a per-machine CrimsonInstall installation were found; uninstall one before adopting".into(),
        );
        return CrimsonInstallProbe::Rejected { reasons };
    }
    let candidate = found.pop().expect("one candidate");
    let install_dir = PathBuf::from(&candidate.install_location);

    // --- On-disk and install.json identity checks. -------------------------
    if !install_dir.is_dir() {
        reasons.push(format!(
            "the registered install folder {} does not exist or is not a folder",
            install_dir.display()
        ));
    }
    let uninstall_key = format!(
        "{}\\{}",
        if candidate.hive == RegistryHive::Hklm {
            UNINSTALL_BASE_MACHINE
        } else {
            UNINSTALL_BASE_USER
        },
        adoption.program_name
    );

    // UninstallString must name this folder's Uninstall.exe (optionally with arguments).
    let normalized_location = normalize_path(&candidate.install_location);
    let trimmed = candidate.uninstall_string.trim();
    let uninstall_path = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.split('"').next())
        .map(str::to_string)
        .unwrap_or_else(|| {
            trimmed
                .split_whitespace()
                .next()
                .unwrap_or(trimmed)
                .to_string()
        });
    let uninstall_normalized = normalize_path(&uninstall_path);
    if !uninstall_normalized.starts_with(&normalized_location)
        || !uninstall_normalized.ends_with("uninstall.exe")
    {
        reasons.push(format!(
            "the registered UninstallString '{}' does not point at an Uninstall.exe inside {}",
            candidate.uninstall_string,
            install_dir.display()
        ));
    }
    if let Some(icon) = &candidate.display_icon {
        if !normalize_path(icon).starts_with(&normalized_location) {
            reasons.push(format!(
                "the registered DisplayIcon '{icon}' points outside the install folder"
            ));
        }
    }
    if let Some(expected) = &adoption.publisher {
        if let Some(registered) = candidate
            .publisher
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            if !registered.eq_ignore_ascii_case(expected) {
                reasons.push(format!(
                    "the registered Publisher '{registered}' does not match declared publisher '{expected}'"
                ));
            }
        }
    }

    // install.json must parse and agree on every identity field.
    let record_path = install_dir.join("install.json");
    let record: Option<CrimsonInstallRecord> = std::fs::read(&record_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<CrimsonInstallRecord>(&bytes).ok());
    let record = match record {
        Some(record) => Some(record),
        None => {
            reasons.push(format!(
                "{} is missing or is not a CrimsonInstall install.json",
                record_path.display()
            ));
            None
        }
    };
    if let Some(record) = &record {
        if !record
            .program_name
            .eq_ignore_ascii_case(&adoption.program_name)
        {
            reasons.push(format!(
                "install.json program_name '{}' does not match '{}'",
                record.program_name, adoption.program_name
            ));
        }
        if !record.exe_name.eq_ignore_ascii_case(&adoption.exe_name) {
            reasons.push(format!(
                "install.json exe_name '{}' does not match '{}'",
                record.exe_name, adoption.exe_name
            ));
        }
        if !paths_equal(Path::new(&record.install_dir), &install_dir) {
            reasons.push(format!(
                "install.json install_dir '{}' does not match the registered folder {}",
                record.install_dir,
                install_dir.display()
            ));
        }
        let expected_scope = if candidate.hive == RegistryHive::Hklm {
            "system"
        } else {
            "user"
        };
        if !record.scope.eq_ignore_ascii_case(expected_scope) {
            reasons.push(format!(
                "install.json scope '{}' does not match the {} registry entry",
                record.scope, candidate.hive_label
            ));
        }
        if let Some(expected) = &adoption.publisher {
            if !record.publisher.eq_ignore_ascii_case(expected) {
                reasons.push(format!(
                    "install.json publisher '{}' does not match declared publisher '{expected}'",
                    record.publisher
                ));
            }
        }
        if !install_dir.join(&record.exe_name).is_file() {
            reasons.push(format!(
                "the main executable {} does not exist",
                install_dir.join(&record.exe_name).display()
            ));
        }
    }
    if !install_dir.join("Uninstall.exe").is_file() {
        reasons.push(format!(
            "the CrimsonInstall uninstaller {} is missing",
            install_dir.join("Uninstall.exe").display()
        ));
    }

    if !reasons.is_empty() {
        return CrimsonInstallProbe::Rejected { reasons };
    }

    let record = record.expect("record present when there are no reasons");
    CrimsonInstallProbe::Present(Box::new(CrimsonInstallCandidate {
        program_name: adoption.program_name.clone(),
        exe_name: adoption.exe_name.clone(),
        publisher: candidate
            .publisher
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or(record.publisher.clone()),
        version_string: candidate
            .display_version
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| record.version.clone()),
        install_dir,
        scope_label: candidate.scope_label.to_string(),
        registry_hive: candidate.hive_label.to_string(),
        uninstall_key,
        file_count: record.files.len(),
        association_count: record.associations.len(),
        desktop_shortcut: record.desktop_shortcut,
        start_menu_shortcut: record.start_menu_shortcut,
        autostart: record.autostart,
    }))
}

/// Audit file written to the AppWrap state directory before anything is
/// changed, so the pre-migration CrimsonInstall registration can be
/// inspected (or fully restored) afterwards — by a person, or by
/// `finalize_adoption` itself when it compensates a failed migration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationBackup {
    pub taken_at: u64,
    pub install_dir: PathBuf,
    pub scope: String,
    pub uninstall_key: String,
    /// String registry values captured with their original names. Values
    /// whose types are not strings (e.g. DWORD) are intentionally not
    /// captured: they cannot be rewritten faithfully from a string.
    pub uninstall_key_values: BTreeMap<String, String>,
    /// The pre-migration install.json, verbatim (it is kept in place; the
    /// copy exists so a person can recover or diff it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_json: Option<String>,
}

/// The audit marker permits keeping only the two named legacy files. It
/// supplies no authority to change them or remove any other entry.
pub(crate) fn retained_legacy_files(
    paths: &appwrap_core::paths::InstallPaths,
    scope: InstallScope,
    adoption: &CrimsonInstallAdoption,
) -> Result<std::collections::BTreeSet<String>> {
    use appwrap_core::error::IoContext;
    use std::{fs::OpenOptions, io::Read, os::windows::fs::OpenOptionsExt};
    const LIMIT: u64 = 256 * 1024;
    let audit = paths.state.join("crimson-migration-backup.json");
    let file = match OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x0020_0000)
        .open(&audit)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(e).context(&audit),
    };
    let metadata = file.metadata().context(&audit)?;
    if !metadata.is_file() || crate::uninstall_ownership::is_reparse(&metadata) {
        return Err(Error::Validation(
            "The legacy migration record is not a regular file.".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .context(&audit)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::Validation(
            "The legacy migration record is too large.".into(),
        ));
    }
    let backup: MigrationBackup = serde_json::from_slice(&bytes)?;
    let key = format!("{UNINSTALL_BASE_USER}\\{}", adoption.program_name);
    if scope != InstallScope::PerUser
        || backup.scope != scope.label()
        || backup.install_dir != paths.root
        || !backup.uninstall_key.eq_ignore_ascii_case(&key)
        || backup.taken_at == 0
        || backup.install_json.is_none()
    {
        return Err(Error::Validation(
            "The legacy migration record does not match this installation.".into(),
        ));
    }
    Ok([
        "install.json".to_owned(),
        format!("uninstall.exe.crimsoninstall-migrated-{}", backup.taken_at),
    ]
    .into())
}

/// Finalize adoption after the AppWrap receipt and Apps & Features entry
/// are in place. Steps run from least to most destructive — audit record,
/// rename the stale uninstaller aside (kept, never deleted), back up and
/// remove the dead legacy shortcut, then delete the CrimsonInstall Apps &
/// Features entry — and every failure after the audit record is written
/// compensates in reverse order: the uninstaller is renamed back, the
/// legacy shortcut is restored from its binary copy, and the uninstall
/// key values captured in the audit record are written back. Compensation
/// failures are reported explicitly, never silently. `install.json` is
/// never renamed or modified; a verbatim copy is kept in the audit record.
pub fn finalize_adoption(
    executor: &dyn InstallerExecutor,
    candidate: &CrimsonInstallCandidate,
    state: &Path,
    sink: &dyn EventSink,
) -> Result<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // 1. Audit record of the CrimsonInstall registration.
    let scope = candidate.scope();
    let hive = if scope == InstallScope::PerMachine {
        RegistryHive::Hklm
    } else {
        RegistryHive::Hkcu
    };
    let mut values = BTreeMap::new();
    for name in [
        "DisplayName",
        "DisplayVersion",
        "Publisher",
        "InstallLocation",
        "DisplayIcon",
        "UninstallString",
        "QuietUninstallString",
        "NoModify",
        "NoRepair",
    ] {
        if let Some(value) = read_string(executor, hive, &candidate.uninstall_key, name) {
            values.insert(name.to_string(), value);
        }
    }
    // install.json is kept in place; capture a verbatim copy so the
    // pre-migration record survives even if the folder is replaced later.
    let install_json = std::fs::read(candidate.install_dir.join("install.json"))
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let backup = MigrationBackup {
        taken_at: now,
        install_dir: candidate.install_dir.clone(),
        scope: candidate.scope_label.clone(),
        uninstall_key: candidate.uninstall_key.clone(),
        uninstall_key_values: values,
        install_json,
    };
    let backup_path = state.join("crimson-migration-backup.json");
    let bytes = serde_json::to_vec_pretty(&backup).map_err(Error::from)?;
    executor.write_bytes(&backup_path, &bytes)?;

    // The legacy shortcut's binary form is copied into state before it is
    // removed, so compensation restores the exact original, not an
    // approximation.
    let legacy_shortcut = platform::start_menu_directory(scope).ok().map(|programs| {
        programs
            .join(&candidate.program_name)
            .join(format!("Uninstall {}.lnk", candidate.program_name))
    });
    let legacy_shortcut_backup = state.join("crimson-legacy-uninstall-shortcut.lnk");

    let mut uninstaller_aside: Option<PathBuf> = None;
    let mut legacy_shortcut_removed = false;
    let mut crimson_key_deleted = false;

    let outcome = (|| -> Result<()> {
        // 2. Rename the stale CrimsonInstall uninstaller aside (kept for audit).
        let uninstaller = candidate.install_dir.join("Uninstall.exe");
        if uninstaller.is_file() {
            let aside = candidate
                .install_dir
                .join(format!("Uninstall.exe.crimsoninstall-migrated-{now}"));
            executor.rename(&uninstaller, &aside)?;
            uninstaller_aside = Some(aside);
        }

        // 3. Back up, then remove the legacy Start Menu uninstaller shortcut
        //    whose target just moved. Main-program shortcuts keep working.
        if let Some(legacy) = &legacy_shortcut {
            if legacy.is_file() {
                executor.copy_file(legacy, &legacy_shortcut_backup)?;
                executor.remove_file(legacy)?;
                legacy_shortcut_removed = true;
            }
        }

        // 4. Drop the CrimsonInstall Apps & Features entry; the AppWrap entry
        //    (already registered) replaces it. Missing is fine. Done last so
        //    that every compensable step has already succeeded or undone.
        let key_name = candidate
            .uninstall_key
            .rsplit('\\')
            .next()
            .unwrap_or(&candidate.program_name)
            .to_string();
        executor.delete_uninstall_key(&key_name, scope)?;
        crimson_key_deleted = true;
        Ok(())
    })();

    if let Err(error) = outcome {
        // Compensate in reverse order of what happened. Every step here is
        // best effort; whatever could not be undone is listed explicitly.
        let mut undone = Vec::new();
        let mut failed = Vec::new();
        if crimson_key_deleted {
            if backup.uninstall_key_values.is_empty() {
                failed.push(
                    "restore the CrimsonInstall uninstall key: the audit record captured no string values to restore (the key was deleted); re-create it with the CrimsonInstall installer or from an export".to_string(),
                );
            }
            for (name, value) in &backup.uninstall_key_values {
                match executor.write_registry(
                    hive,
                    &candidate.uninstall_key,
                    name,
                    &appwrap_core::manifest::RegistryValue::String(value.clone()),
                ) {
                    Ok(()) => {}
                    Err(err) => failed.push(format!(
                        "restore the CrimsonInstall uninstall value '{name}': {err}"
                    )),
                }
            }
            if failed.is_empty() && !backup.uninstall_key_values.is_empty() {
                undone.push("the CrimsonInstall Apps & Features entry");
            }
        }
        if legacy_shortcut_removed {
            if let Some(legacy) = &legacy_shortcut {
                match executor.copy_file(&legacy_shortcut_backup, legacy) {
                    Ok(()) => undone.push("the legacy Start Menu shortcut"),
                    Err(err) => {
                        failed.push(format!("restore the legacy Start Menu shortcut: {err}"))
                    }
                }
            }
        }
        if let Some(aside) = &uninstaller_aside {
            match executor.rename(aside, &candidate.install_dir.join("Uninstall.exe")) {
                Ok(()) => undone.push("Uninstall.exe"),
                Err(err) => failed.push(format!("restore Uninstall.exe: {err}")),
            }
        }
        let mut message = format!("finalizing the CrimsonInstall migration failed: {error}");
        if !undone.is_empty() {
            message.push_str(&format!("; restored: {}", undone.join(", ")));
        }
        if !failed.is_empty() {
            message.push_str(&format!("; could not restore:\n- {}", failed.join("\n- ")));
        }
        message.push_str(&format!(
            ". The pre-migration registration is preserved at {}",
            backup_path.display()
        ));
        return Err(Error::message(message));
    }

    sink.emit(crate::model::InstallEvent::Log {
        level: "info".into(),
        message: format!(
            "Adopted the existing CrimsonInstall installation of {} at {} — files, data, scope, and shortcuts kept; Apps & Features now shows the AppWrap entry.",
            candidate.program_name,
            candidate.install_dir.display()
        ),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NullSink, PlannedAction};
    use crate::sink::{from_mode, ExecutionMode};
    use appwrap_core::manifest::RegistryValue;

    fn test_candidate() -> CrimsonInstallCandidate {
        CrimsonInstallCandidate {
            program_name: "TrayNote".into(),
            exe_name: "TrayNote.exe".into(),
            publisher: "ProTechSean".into(),
            version_string: "1.2.3".into(),
            install_dir: PathBuf::from("C:\\Apps\\TrayNote"),
            scope_label: "per-user".into(),
            registry_hive: "HKCU".into(),
            uninstall_key: "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\TrayNote"
                .into(),
            file_count: 3,
            association_count: 1,
            desktop_shortcut: true,
            start_menu_shortcut: true,
            autostart: false,
        }
    }

    #[test]
    fn adoption_preview_warns_that_legacy_integrations_are_preserved() {
        let preview = test_candidate().preview();
        assert!(preview.keeps.iter().any(|entry| {
            entry.contains("Start Menu shortcut can remain after uninstall")
                && entry.contains("only if you recognize it")
        }));
        assert!(preview
            .keeps
            .iter()
            .any(|entry| entry == LEGACY_STARTUP_WARNING));
        assert_eq!(preview.removes.len(), 1);
        assert!(preview.removes[0].contains("'Uninstall TrayNote.lnk'"));
    }

    fn test_executor() -> Box<dyn InstallerExecutor> {
        from_mode(ExecutionMode::DryRun {
            label: "test".into(),
            record_trace: true,
        })
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "appwrap-migration-test-{label}-{}-{unique}",
            std::process::id()
        ))
    }

    #[test]
    fn probe_returns_not_found_without_live_reads() {
        // Dry-run executors read no live registry or files, so adoption is
        // only ever detected during a live install; a dry-run must not
        // claim it found anything.
        let executor = test_executor();
        let declaration = CrimsonInstallAdoption {
            program_name: "TrayNote".into(),
            exe_name: "TrayNote.exe".into(),
            publisher: None,
        };
        match probe_crimson_install(executor.as_ref(), &declaration) {
            CrimsonInstallProbe::NotFound => {}
            _ => panic!("dry-run must not detect or reject an installation"),
        }
    }

    #[test]
    fn normalize_path_handles_case_prefixes_and_separators() {
        assert_eq!(normalize_path("C:\\Apps\\TrayNote\\"), "c:\\apps\\traynote");
        assert_eq!(normalize_path("c:/apps/traynote"), "c:\\apps\\traynote");
        assert_eq!(
            normalize_path("\\\\?\\C:\\Apps\\TrayNote"),
            "c:\\apps\\traynote"
        );
        assert_eq!(
            normalize_path("\\\\?\\UNC\\server\\share\\app"),
            "\\\\server\\share\\app"
        );
    }

    #[test]
    fn paths_equal_ignores_case_and_separators() {
        assert!(paths_equal(
            Path::new("C:\\Apps\\TrayNote"),
            Path::new("c:/apps/traynote/")
        ));
        assert!(!paths_equal(
            Path::new("C:\\Apps\\TrayNote"),
            Path::new("D:\\Apps\\TrayNote")
        ));
    }

    #[test]
    fn synthesized_receipt_tolerates_unparsable_versions() {
        let mut candidate = test_candidate();
        candidate.version_string = "not-a-version".into();
        assert_eq!(
            candidate.previous_receipt("app.test").version.to_string(),
            "0.0.0"
        );
        candidate.version_string = "1.2.3".into();
        let receipt = candidate.previous_receipt("app.test");
        assert_eq!(receipt.version.to_string(), "1.2.3");
        assert_eq!(receipt.install_root, PathBuf::from("C:\\Apps\\TrayNote"));
        assert_eq!(receipt.app_id, "app.test");
    }

    #[test]
    fn finalize_records_adoption_steps_without_touching_the_host() {
        let root = unique_temp_dir("finalize");
        let install_dir = root.join("TrayNote");
        let state = root.join("state");
        std::fs::create_dir_all(&install_dir).expect("install dir");
        std::fs::create_dir_all(&state).expect("state dir");
        std::fs::write(install_dir.join("install.json"), b"{}").expect("install.json");
        std::fs::write(install_dir.join("Uninstall.exe"), b"x").expect("Uninstall.exe");

        let mut candidate = test_candidate();
        candidate.install_dir = install_dir.clone();
        let executor = test_executor();
        let sink = NullSink;
        finalize_adoption(executor.as_ref(), &candidate, &state, &sink).expect("finalize");

        // Dry-run: the host filesystem is untouched...
        assert!(install_dir.join("install.json").is_file());
        assert!(install_dir.join("Uninstall.exe").is_file());
        assert!(!state.join("crimson-migration-backup.json").exists());
        // ...but the planned steps are recorded in order.
        let actions = executor.planned_actions();
        let operations: Vec<&str> = actions
            .iter()
            .map(|action| action.operation.as_str())
            .collect();
        assert!(
            operations.contains(&"write_file"),
            "audit backup planned: {operations:?}"
        );
        assert!(
            operations.contains(&"delete_uninstall_key"),
            "the crimson Apps & Features entry is planned for removal: {operations:?}"
        );
        assert_eq!(
            operations
                .iter()
                .filter(|operation| **operation == "rename")
                .count(),
            1,
            "only the stale Uninstall.exe is renamed aside; install.json stays: {operations:?}"
        );
        assert!(actions
            .iter()
            .any(|action| action.target.contains("crimson-migration-backup.json")));
        assert!(actions.iter().any(|action| action
            .target
            .contains("Uninstall.exe.crimsoninstall-migrated-")));

        let _ = std::fs::remove_dir_all(&root);
    }

    const USER_UNINSTALL: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\TrayNote";
    const MACHINE_UNINSTALL: &str =
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\TrayNote";

    fn probe_label(probe: &CrimsonInstallProbe) -> String {
        match probe {
            CrimsonInstallProbe::NotFound => "NotFound".to_string(),
            CrimsonInstallProbe::Present(_) => "Present".to_string(),
            CrimsonInstallProbe::Rejected { reasons } => format!("Rejected({reasons:?})"),
        }
    }

    fn write_install_json(install_dir: &Path, scope: &str, publisher: &str, version: &str) {
        let record = serde_json::json!({
            "program_name": "TrayNote",
            "exe_name": "TrayNote.exe",
            "install_dir": install_dir.to_string_lossy(),
            "scope": scope,
            "publisher": publisher,
            "version": version,
            "files": ["TrayNote.exe", "Uninstall.exe"],
            "associations": [{"extension": ".traynote", "prog_id": "TrayNote.Document"}],
            "desktop_shortcut": true,
            "start_menu_shortcut": true,
            "autostart": false,
        });
        let bytes = serde_json::to_vec_pretty(&record).expect("install.json serializes");
        std::fs::write(install_dir.join("install.json"), bytes).expect("install.json written");
    }

    fn write_crimson_fixture(label: &str) -> (PathBuf, PathBuf) {
        let root = unique_temp_dir(label);
        let install_dir = root.join("TrayNote");
        std::fs::create_dir_all(&install_dir).expect("install dir");
        std::fs::write(install_dir.join("TrayNote.exe"), b"traynote").expect("main executable");
        std::fs::write(install_dir.join("Uninstall.exe"), b"uninstaller").expect("uninstaller");
        write_install_json(&install_dir, "user", "ProTechSean", "1.2.3");
        (install_dir, root)
    }

    fn script_entry(
        executor: &crate::sink::DryRunExecutor,
        hive: RegistryHive,
        key: &str,
        install_dir: &Path,
        uninstall_string: Option<String>,
        publisher: Option<String>,
    ) {
        let dir = install_dir.to_string_lossy().into_owned();
        let value = RegistryValue::String;
        let set = |name: &str, value: RegistryValue| {
            executor.script_read(hive, key, name, Some(value));
        };
        set("DisplayName", value("TrayNote".to_string()));
        set("InstallLocation", value(dir.clone()));
        set(
            "UninstallString",
            value(uninstall_string.unwrap_or_else(|| format!("\"{dir}\\Uninstall.exe\""))),
        );
        set("DisplayIcon", value(format!("{dir}\\TrayNote.exe")));
        set("DisplayVersion", value("1.2.3".to_string()));
        if let Some(publisher) = publisher {
            set("Publisher", value(publisher));
        }
    }

    fn script_hkcu_entry(executor: &crate::sink::DryRunExecutor, install_dir: &Path) {
        script_entry(
            executor,
            RegistryHive::Hkcu,
            USER_UNINSTALL,
            install_dir,
            None,
            Some("ProTechSean".to_string()),
        );
    }

    fn declaration(publisher: Option<&str>) -> CrimsonInstallAdoption {
        CrimsonInstallAdoption {
            program_name: "TrayNote".into(),
            exe_name: "TrayNote.exe".into(),
            publisher: publisher.map(str::to_string),
        }
    }

    #[test]
    fn probe_present_for_verified_same_app_install() {
        let (install_dir, root) = write_crimson_fixture("present");
        let executor = crate::sink::dry_run_tracer();
        script_hkcu_entry(&executor, &install_dir);

        match probe_crimson_install(&executor, &declaration(Some("ProTechSean"))) {
            CrimsonInstallProbe::Present(candidate) => {
                assert_eq!(candidate.scope_label, "per-user");
                assert_eq!(candidate.registry_hive, "HKCU");
                assert_eq!(candidate.install_dir, install_dir);
                assert_eq!(candidate.version_string, "1.2.3");
                assert_eq!(candidate.publisher, "ProTechSean");
                assert_eq!(candidate.uninstall_key, USER_UNINSTALL);
                assert_eq!(candidate.file_count, 2);
                assert_eq!(candidate.association_count, 1);
                assert!(candidate.desktop_shortcut);
                assert!(candidate.start_menu_shortcut);
                assert!(!candidate.autostart);
            }
            other => panic!("expected a verified candidate, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_declared_publisher_mismatch() {
        let (install_dir, root) = write_crimson_fixture("publisher-mismatch");
        let executor = crate::sink::dry_run_tracer();
        script_hkcu_entry(&executor, &install_dir);

        match probe_crimson_install(&executor, &declaration(Some("OtherCorp"))) {
            CrimsonInstallProbe::Rejected { reasons } => {
                let joined = reasons.join("\n");
                assert!(joined.contains("publisher"), "reasons: {joined}");
            }
            other => panic!("expected a rejection, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_registry_publisher_mismatch() {
        // The install.json publisher is rewritten to agree with the
        // declaration, so only the registry entry mismatches.
        let (install_dir, root) = write_crimson_fixture("registry-publisher");
        write_install_json(&install_dir, "user", "OtherCorp", "1.2.3");
        let executor = crate::sink::dry_run_tracer();
        script_entry(
            &executor,
            RegistryHive::Hkcu,
            USER_UNINSTALL,
            &install_dir,
            None,
            Some("ProTechSean".to_string()),
        );

        match probe_crimson_install(&executor, &declaration(Some("OtherCorp"))) {
            CrimsonInstallProbe::Rejected { reasons } => {
                let joined = reasons.join("\n");
                assert!(joined.contains("registered Publisher"), "reasons: {joined}");
            }
            other => panic!("expected a rejection, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_missing_uninstaller() {
        let (install_dir, root) = write_crimson_fixture("missing-uninstaller");
        std::fs::remove_file(install_dir.join("Uninstall.exe")).expect("remove uninstaller");
        let executor = crate::sink::dry_run_tracer();
        script_hkcu_entry(&executor, &install_dir);

        match probe_crimson_install(&executor, &declaration(Some("ProTechSean"))) {
            CrimsonInstallProbe::Rejected { reasons } => {
                let joined = reasons.join("\n");
                assert!(joined.contains("uninstaller"), "reasons: {joined}");
            }
            other => panic!("expected a rejection, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_dual_hive_installs() {
        let (install_dir, root) = write_crimson_fixture("dual-hive");
        let executor = crate::sink::dry_run_tracer();
        script_hkcu_entry(&executor, &install_dir);
        script_entry(
            &executor,
            RegistryHive::Hklm,
            MACHINE_UNINSTALL,
            &install_dir,
            None,
            Some("ProTechSean".to_string()),
        );

        match probe_crimson_install(&executor, &declaration(Some("ProTechSean"))) {
            CrimsonInstallProbe::Rejected { reasons } => {
                let joined = reasons.join("\n");
                assert!(
                    joined.contains("per-user and a per-machine"),
                    "reasons: {joined}"
                );
            }
            other => panic!("expected a rejection, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_scope_mismatch() {
        let (install_dir, root) = write_crimson_fixture("scope-mismatch");
        // The HKCU entry belongs to a per-user install; install.json claims system.
        write_install_json(&install_dir, "system", "ProTechSean", "1.2.3");
        let executor = crate::sink::dry_run_tracer();
        script_hkcu_entry(&executor, &install_dir);

        match probe_crimson_install(&executor, &declaration(Some("ProTechSean"))) {
            CrimsonInstallProbe::Rejected { reasons } => {
                let joined = reasons.join("\n");
                assert!(joined.contains("scope"), "reasons: {joined}");
            }
            other => panic!("expected a rejection, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_missing_install_json() {
        let (install_dir, root) = write_crimson_fixture("missing-install-json");
        std::fs::remove_file(install_dir.join("install.json")).expect("remove install.json");
        let executor = crate::sink::dry_run_tracer();
        script_hkcu_entry(&executor, &install_dir);

        match probe_crimson_install(&executor, &declaration(Some("ProTechSean"))) {
            CrimsonInstallProbe::Rejected { reasons } => {
                let joined = reasons.join("\n");
                assert!(joined.contains("install.json"), "reasons: {joined}");
            }
            other => panic!("expected a rejection, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_rejects_uninstall_string_outside_the_install_folder() {
        let (install_dir, root) = write_crimson_fixture("outside-folder");
        let executor = crate::sink::dry_run_tracer();
        script_entry(
            &executor,
            RegistryHive::Hkcu,
            USER_UNINSTALL,
            &install_dir,
            Some("C:\\elsewhere\\Uninstall.exe".to_string()),
            Some("ProTechSean".to_string()),
        );

        match probe_crimson_install(&executor, &declaration(Some("ProTechSean"))) {
            CrimsonInstallProbe::Rejected { reasons } => {
                let joined = reasons.join("\n");
                assert!(joined.contains("UninstallString"), "reasons: {joined}");
            }
            other => panic!("expected a rejection, got {}", probe_label(&other)),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finalize_orders_audit_rename_and_key_deletion() {
        let (install_dir, root) = write_crimson_fixture("finalize-order");
        let state = root.join("state");
        std::fs::create_dir_all(&state).expect("state dir");
        let mut candidate = test_candidate();
        candidate.install_dir = install_dir.clone();
        let executor = crate::sink::dry_run_tracer();

        finalize_adoption(&executor, &candidate, &state, &NullSink).expect("finalize");
        let actions = executor.planned_actions();
        let position = |operation: &str| {
            actions
                .iter()
                .position(|action| action.operation == operation)
                .unwrap_or_else(|| panic!("{operation} planned: {actions:?}"))
        };
        let write = position("write_file");
        let rename = position("rename");
        let delete = position("delete_uninstall_key");
        assert!(
            write < rename && rename < delete,
            "audit record must be written first, the uninstaller renamed second, and the crimson key deleted last: {actions:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finalize_compensates_when_the_key_deletion_fails() {
        let (install_dir, root) = write_crimson_fixture("finalize-compensation");
        let state = root.join("state");
        std::fs::create_dir_all(&state).expect("state dir");
        let mut candidate = test_candidate();
        candidate.install_dir = install_dir.clone();
        let executor = crate::sink::dry_run_tracer();
        executor.fail_operation("delete_uninstall_key");

        let error = finalize_adoption(&executor, &candidate, &state, &NullSink)
            .expect_err("finalize must surface the failure");
        let text = error.to_string();
        assert!(
            text.contains("finalizing the CrimsonInstall migration failed"),
            "{text}"
        );
        assert!(text.contains("restored"), "{text}");

        let actions = executor.planned_actions();
        let renames: Vec<&PlannedAction> = actions
            .iter()
            .filter(|action| action.operation == "rename")
            .collect();
        assert_eq!(
            renames.len(),
            2,
            "the aside rename and the rename-back: {actions:?}"
        );
        assert_eq!(
            renames[1].target,
            install_dir.join("Uninstall.exe").to_string_lossy(),
            "compensation renames the stale uninstaller back: {actions:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

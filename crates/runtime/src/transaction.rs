use appwrap_core::error::IoContext;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use appwrap_core::condition::RegistryHive;
use appwrap_core::journal::InstallReceipt;
use appwrap_core::manifest::{
    EnvironmentScope, FirewallRule, InstallScope, PackageManifest, RegistryValue,
    ServiceDefinition, ShortcutDefinition,
};
use appwrap_core::planner::InstallPlan;
use appwrap_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::platform;
use crate::sink::{write_json_atomic, InstallerExecutor};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrationSnapshot {
    pub registry: BTreeMap<String, Option<RegistryValue>>,
    pub environment: BTreeMap<String, Option<RegistryValue>>,
    pub associations: BTreeMap<String, Option<RegistryValue>>,
    pub shortcuts: Vec<ShortcutSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) guarded_renames: Vec<platform::GuardedShortcutRename>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) guarded_alias_contract: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) guarded_alias_choices: BTreeMap<String, bool>,
    pub services: Vec<ServiceSnapshot>,
    pub firewall: Vec<FirewallSnapshot>,
    pub arp: Option<InstallReceipt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortcutSnapshot {
    pub definition: ShortcutDefinition,
    pub path: PathBuf,
    pub backup: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) guarded_remove: Option<platform::ShortcutIdentity>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) guarded_create: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) created_identity: Option<platform::ShortcutIdentity>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceSnapshot {
    pub definition: ServiceDefinition,
    pub existed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirewallSnapshot {
    pub definition: FirewallRule,
    pub existed: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) struct ShortcutChanges<'a> {
    pub create: &'a [ShortcutDefinition],
    pub remove: &'a [platform::OwnedShortcutRemoval],
    pub rename: &'a [platform::GuardedShortcutRename],
    pub guarded_create_keys: &'a std::collections::BTreeSet<String>,
    pub alias_contract: bool,
    pub alias_choices: &'a BTreeMap<String, bool>,
}
impl IntegrationSnapshot {
    pub(crate) fn capture(
        executor: &dyn InstallerExecutor,
        manifest: &PackageManifest,
        plan: &InstallPlan,
        scope: InstallScope,
        shortcuts: ShortcutChanges<'_>,
        backup_directory: &Path,
        arp: Option<InstallReceipt>,
    ) -> Result<Self> {
        executor.ensure_dir(backup_directory)?;
        let mut registry = BTreeMap::new();
        for entry in manifest
            .registry
            .iter()
            .filter(|entry| component_selected(&entry.component, &plan.components))
        {
            let key = registry_key(entry.hive, &entry.path, &entry.name);
            registry.insert(
                key,
                executor.read_registry_value(entry.hive, &entry.path, &entry.name)?,
            );
        }
        let mut environment = BTreeMap::new();
        for entry in manifest
            .environment
            .iter()
            .filter(|entry| component_selected(&entry.component, &plan.components))
        {
            let key = format!("{:?}:{}", entry.scope, entry.name);
            let hive = match entry.scope {
                EnvironmentScope::User => RegistryHive::Hkcu,
                EnvironmentScope::Machine => RegistryHive::Hklm,
            };
            let path = match entry.scope {
                EnvironmentScope::User => "Environment",
                EnvironmentScope::Machine => {
                    "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment"
                }
            };
            environment.insert(key, executor.read_registry_value(hive, path, &entry.name)?);
        }
        let mut associations = BTreeMap::new();
        for association in manifest
            .associations
            .iter()
            .filter(|entry| component_selected(&entry.component, &plan.components))
        {
            for (path, name) in [
                (format!("Software\\Classes\\{}", association.extension), ""),
                (
                    format!(
                        "Software\\Classes\\{}\\shell\\open\\command",
                        association.prog_id
                    ),
                    "",
                ),
                (
                    format!("Software\\Classes\\{}\\DefaultIcon", association.prog_id),
                    "",
                ),
            ] {
                associations.insert(
                    registry_key(RegistryHive::Hkcu, &path, name),
                    executor.read_registry_value(RegistryHive::Hkcu, &path, name)?,
                );
            }
        }
        let mut shortcut_snapshots = Vec::new();
        for (index, definition) in shortcuts.create.iter().enumerate() {
            let path = platform::shortcut_path(definition, scope)?;
            let guarded_create = shortcuts
                .guarded_create_keys
                .contains(&definition.choice_key());
            if guarded_create && !executor.mode().is_dry_run() {
                platform::require_shortcut_absent(definition, scope)?;
            }
            let backup = if !guarded_create && path.exists() {
                let backup = backup_directory.join(format!("shortcut-{index}.lnk"));
                executor.copy_file(&path, &backup)?;
                Some(backup)
            } else {
                None
            };
            shortcut_snapshots.push(ShortcutSnapshot {
                definition: definition.clone(),
                path,
                backup,
                guarded_remove: None,
                guarded_create,
                created_identity: None,
            });
        }
        for removal in shortcuts.remove {
            if shortcut_snapshots.iter().any(|row| {
                row.path
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&removal.path.to_string_lossy())
            }) {
                return Err(Error::Validation(
                    "The same shortcut was selected for both creation and removal".into(),
                ));
            }
            let backup =
                backup_directory.join(format!("shortcut-{}-owned.lnk", shortcut_snapshots.len()));
            // Preserve the exact bytes read under the ownership proof, not a
            // second path lookup that could silently back up a foreign link.
            executor.write_bytes(&backup, &removal.bytes)?;
            shortcut_snapshots.push(ShortcutSnapshot {
                definition: removal.definition.clone(),
                path: removal.path.clone(),
                backup: Some(backup),
                guarded_remove: Some(removal.identity.clone()),
                guarded_create: false,
                created_identity: None,
            });
        }
        for rename in shortcuts.rename {
            if shortcut_snapshots.iter().any(|row| {
                row.path
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&rename.old_path.to_string_lossy())
                    || row
                        .path
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&rename.new_path.to_string_lossy())
            }) {
                return Err(Error::Validation(
                    "Shortcut rename overlaps another integration".into(),
                ));
            }
            if !executor.mode().is_dry_run() {
                rename.verify_restore()?;
            }
        }
        let services = manifest
            .services
            .iter()
            .filter(|entry| component_selected(&entry.component, &plan.components))
            .map(|definition| ServiceSnapshot {
                definition: definition.clone(),
                existed: executor.service_exists(definition),
            })
            .collect();
        let firewall = manifest
            .firewall
            .iter()
            .filter(|entry| component_selected(&entry.component, &plan.components))
            .map(|definition| FirewallSnapshot {
                definition: definition.clone(),
                existed: executor.firewall_rule_exists(definition),
            })
            .collect();
        Ok(Self {
            registry,
            environment,
            associations,
            shortcuts: shortcut_snapshots,
            guarded_renames: shortcuts.rename.to_vec(),
            guarded_alias_contract: shortcuts.alias_contract,
            guarded_alias_choices: shortcuts.alias_choices.clone(),
            services,
            firewall,
            arp,
        })
    }

    pub fn save(&self, executor: &dyn InstallerExecutor, path: &Path) -> Result<()> {
        write_json_atomic(executor, path, self)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).context(path)?;
        serde_json::from_slice(&bytes).map_err(Error::from)
    }

    pub(crate) fn has_guarded_shortcuts(&self) -> bool {
        self.guarded_alias_contract
            || !self.guarded_alias_choices.is_empty()
            || !self.guarded_renames.is_empty()
            || self.shortcuts.iter().any(|row| row.guarded_create)
    }
    pub(crate) fn verify_guarded_shortcut_restore(
        &self,
        executor: &dyn InstallerExecutor,
        root: &Path,
        version: &appwrap_core::Version,
    ) -> Result<()> {
        if executor.mode().is_dry_run() {
            return Ok(());
        }
        for rename in &self.guarded_renames {
            rename.verify_signed_command(root, version)?;
        }
        for row in self
            .shortcuts
            .iter()
            .filter(|r| r.guarded_create && r.created_identity.is_some())
        {
            if platform::shortcut_path(&row.definition, InstallScope::PerUser)? != row.path {
                return Err(Error::Integrity(
                    "Guarded create restore path differs".into(),
                ));
            }
            platform::verify_guarded_shortcut_command(
                root,
                &row.definition,
                version,
                &row.path,
                row.created_identity.as_ref(),
            )?;
        }
        Ok(())
    }
    pub(crate) fn apply_guarded_renames(&self, executor: &dyn InstallerExecutor) -> Result<()> {
        if !executor.mode().is_dry_run() {
            for rename in &self.guarded_renames {
                rename.apply()?;
            }
        }
        Ok(())
    }
    pub fn apply_owned_shortcut_removals(&self, executor: &dyn InstallerExecutor) -> Result<()> {
        for row in &self.shortcuts {
            if let Some(identity) = &row.guarded_remove {
                if platform::shortcut_path(&row.definition, InstallScope::PerUser)? != row.path {
                    return Err(Error::Integrity(
                        "Guarded shortcut path no longer matches its recorded definition".into(),
                    ));
                }
                executor.remove_verified_shortcut(&row.path, identity)?;
            }
        }
        Ok(())
    }
    pub fn restore(&self, executor: &dyn InstallerExecutor) -> Result<()> {
        if !executor.mode().is_dry_run() {
            for rename in &self.guarded_renames {
                rename.restore()?;
            }
            for row in self.shortcuts.iter().filter(|row| row.guarded_create) {
                if platform::shortcut_path(&row.definition, InstallScope::PerUser)? != row.path {
                    return Err(Error::Integrity(
                        "Guarded create rollback path differs".into(),
                    ));
                }
                platform::restore_guarded_shortcut_create(
                    &row.path,
                    row.created_identity.as_ref(),
                )?;
            }
        }
        let mut failures = Vec::new();
        let mut attempt = |step: &str, result: Result<()>| {
            if let Err(error) = result {
                failures.push(format!("{step}: {error}"));
            }
        };
        for (key, value) in &self.registry {
            attempt(
                "restore registry value",
                parse_registry_key(key).and_then(|(hive, path, name)| {
                    restore_registry_value(executor, hive, path, name, value)
                }),
            );
        }
        for (key, value) in &self.environment {
            let result = (|| -> Result<()> {
                let (scope, name) = key
                    .split_once(':')
                    .ok_or_else(|| Error::Format("invalid environment snapshot key".into()))?;
                let hive = match scope {
                    "User" => RegistryHive::Hkcu,
                    "Machine" => RegistryHive::Hklm,
                    _ => return Err(Error::Format("invalid environment scope".into())),
                };
                let path = if hive == RegistryHive::Hkcu {
                    "Environment"
                } else {
                    "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment"
                };
                restore_registry_value(executor, hive, path, name, value)
            })();
            attempt("restore environment value", result);
        }
        for (key, value) in &self.associations {
            attempt(
                "restore association",
                parse_registry_key(key).and_then(|(hive, path, name)| {
                    restore_registry_value(executor, hive, path, name, value)
                }),
            );
        }
        for shortcut in &self.shortcuts {
            if shortcut.guarded_create {
                continue;
            }
            let result = if let Some(identity) = &shortcut.guarded_remove {
                match &shortcut.backup {
                    Some(backup) => {
                        platform::shortcut_path(&shortcut.definition, InstallScope::PerUser)
                            .and_then(|path| {
                                if path != shortcut.path {
                                    return Err(Error::Integrity(
                                        "Guarded shortcut rollback path changed".into(),
                                    ));
                                }
                                executor.restore_verified_shortcut(&path, backup, identity)
                            })
                    }
                    None => Err(Error::Integrity(
                        "A guarded shortcut snapshot has no backup".into(),
                    )),
                }
            } else {
                match &shortcut.backup {
                    Some(backup) => executor.copy_file(backup, &shortcut.path),
                    None => executor.remove_shortcut(&shortcut.path),
                }
            };
            attempt("restore shortcut", result);
        }
        for service in &self.services {
            if !service.existed {
                attempt(
                    "remove new service",
                    executor.remove_service(&service.definition),
                );
            }
        }
        for rule in &self.firewall {
            if !rule.existed {
                attempt(
                    "remove new firewall rule",
                    executor.remove_firewall(&rule.definition),
                );
            }
        }
        if let Some(receipt) = &self.arp {
            attempt("restore uninstall entry", executor.register_arp(receipt));
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(Error::message(format!(
                "integration recovery incomplete: {}",
                failures.join("; ")
            )))
        }
    }
}

fn restore_registry_value(
    executor: &dyn InstallerExecutor,
    hive: appwrap_core::condition::RegistryHive,
    path: &str,
    name: &str,
    value: &Option<RegistryValue>,
) -> Result<()> {
    match value {
        Some(value) => executor.write_registry(hive, path, name, value),
        // A failed delete means the entry may still be present after
        // rollback; report it instead of claiming the restore succeeded.
        None => executor.delete_registry(hive, path, name),
    }
}

pub fn registry_key(hive: RegistryHive, path: &str, name: &str) -> String {
    format!("{}\u{1f}{}\u{1f}{}", hive.label(), path, name)
}

fn parse_registry_key(key: &str) -> Result<(RegistryHive, &str, &str)> {
    let mut parts = key.split('\u{1f}');
    let hive = parts
        .next()
        .ok_or_else(|| Error::Format("invalid registry snapshot key".into()))?;
    let path = parts
        .next()
        .ok_or_else(|| Error::Format("invalid registry snapshot key".into()))?;
    let name = parts
        .next()
        .ok_or_else(|| Error::Format("invalid registry snapshot key".into()))?;
    if parts.next().is_some() {
        return Err(Error::Format("invalid registry snapshot key".into()));
    }
    let hive = match hive {
        "HKCU" => RegistryHive::Hkcu,
        "HKLM" => RegistryHive::Hklm,
        _ => return Err(Error::Format("invalid registry hive".into())),
    };
    Ok((hive, path, name))
}

pub fn copy_file(source: &Path, destination: &Path) -> Result<()> {
    validate_no_links(source)?;
    validate_no_links(destination)?;
    if !fs::symlink_metadata(source).context(source)?.is_file() {
        return Err(Error::Validation(
            "copy source is not a regular file".into(),
        ));
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).context(parent)?;
    }
    static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = destination.with_file_name(format!(
        ".{}.appwrap-{}-{}.tmp",
        destination
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("file"),
        std::process::id(),
        sequence
    ));
    let result = (|| -> Result<()> {
        fs::copy(source, &temporary).context(&temporary)?;
        if destination.exists() {
            fs::remove_file(destination).context(destination)?;
        }
        fs::rename(&temporary, destination).context(destination)?;
        Ok(())
    })();
    if result.is_err() {
        // Never strand the in-flight temporary file next to the target.
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Atomic write of raw bytes: write to a sibling temporary file, then swap
/// it into place. Used by the live executor for journals and receipts.
pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context(parent)?;
    }
    static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = path.with_file_name(format!(
        ".{}.appwrap-{}-{}.tmp",
        path.file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("file"),
        std::process::id(),
        sequence
    ));
    let mut temporary_created = false;
    let result = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .context(&temporary)?;
        temporary_created = true;
        file.write_all(bytes).context(&temporary)?;
        file.sync_all().context(&temporary)?;
        drop(file);
        if fs::read(&temporary).context(&temporary)? != bytes {
            return Err(Error::Integrity(
                "journal or receipt write verification failed".into(),
            ));
        }
        // Rust's rename replaces an existing file on Windows and Unix. Never
        // unlink the last good journal/receipt before its replacement is ready.
        fs::rename(&temporary, path).context(path)?;
        Ok(())
    })();
    if result.is_err() && temporary_created {
        // Never strand the in-flight temporary file next to the target.
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    validate_no_links(source)?;
    validate_no_links(destination)?;
    if !fs::symlink_metadata(source).context(source)?.is_dir() {
        return Err(Error::Validation("backup source is not a directory".into()));
    }
    fs::create_dir_all(destination).context(destination)?;
    for entry in fs::read_dir(source).context(source)? {
        let entry = entry.context(source)?;
        let source = entry.path();
        let destination = destination.join(entry.file_name());
        validate_no_links(&source)?;
        validate_no_links(&destination)?;
        let metadata = fs::symlink_metadata(&source).context(&source)?;
        if metadata.is_dir() {
            copy_tree(&source, &destination)?;
        } else if metadata.is_file() {
            copy_file(&source, &destination)?;
        } else {
            return Err(Error::Validation(
                "backup contains a non-regular entry".into(),
            ));
        }
    }
    Ok(())
}

/// Reject links in every existing component before backup traversal. Missing
/// destination components are allowed; other metadata failures are not.
pub(crate) fn validate_no_links(path: &Path) -> Result<()> {
    let ancestors: Vec<_> = path
        .ancestors()
        .filter(|part| !part.as_os_str().is_empty())
        .collect();
    for ancestor in ancestors.into_iter().rev() {
        let metadata = match fs::symlink_metadata(ancestor) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(Error::Io {
                    path: ancestor.to_path_buf(),
                    source: error,
                })
            }
        };
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let reparse = false;
        if metadata.file_type().is_symlink() || reparse {
            return Err(Error::Validation(format!(
                "backup path contains a link or reparse point: {}",
                ancestor.display()
            )));
        }
    }
    Ok(())
}

fn component_selected(
    component: &Option<String>,
    selected: &std::collections::BTreeSet<String>,
) -> bool {
    component
        .as_ref()
        .map(|id| selected.contains(id))
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_snapshot_keys_round_trip() {
        let key = registry_key(RegistryHive::Hkcu, "Software\\Demo", "Value");
        assert_eq!(
            parse_registry_key(&key).unwrap(),
            (RegistryHive::Hkcu, "Software\\Demo", "Value")
        );
    }
}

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
    pub services: Vec<ServiceSnapshot>,
    pub firewall: Vec<FirewallSnapshot>,
    pub arp: Option<InstallReceipt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortcutSnapshot {
    pub definition: ShortcutDefinition,
    pub path: PathBuf,
    pub backup: Option<PathBuf>,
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

impl IntegrationSnapshot {
    pub fn capture(
        executor: &dyn InstallerExecutor,
        manifest: &PackageManifest,
        plan: &InstallPlan,
        root: &Path,
        scope: InstallScope,
        shortcuts: &[ShortcutDefinition],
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
        for (index, definition) in shortcuts.iter().enumerate() {
            let path = shortcut_path(
                root,
                definition,
                scope,
                &manifest.package.version,
                appwrap_core::Architecture::current(),
            )?;
            let backup = if path.exists() {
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
            });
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

    pub fn restore(&self, executor: &dyn InstallerExecutor) -> Result<()> {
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
            let result = match &shortcut.backup {
                Some(backup) => executor.copy_file(backup, &shortcut.path),
                None => executor.remove_shortcut(&shortcut.path),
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
        match &self.arp {
            Some(receipt) => attempt("restore uninstall entry", executor.register_arp(receipt)),
            None => {}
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

pub fn shortcut_path(
    root: &Path,
    definition: &ShortcutDefinition,
    scope: InstallScope,
    version: &appwrap_core::Version,
    arch: appwrap_core::Architecture,
) -> Result<PathBuf> {
    let target = platform::resolve_target(root, &definition.target, version, arch)?;
    let _ = target;
    // The platform helper owns the shell-specific location resolution. Creating
    // and immediately removing a shortcut would mutate the host, so resolve the
    // same well-known directories here for snapshotting.
    let directory = match definition.location {
        appwrap_core::manifest::ShortcutLocation::Desktop => platform::desktop_directory(scope),
        appwrap_core::manifest::ShortcutLocation::StartMenu => {
            platform::start_menu_directory(scope)
        }
        appwrap_core::manifest::ShortcutLocation::Startup => platform::startup_directory(scope),
    }?;
    Ok(directory.join(format!("{}.lnk", definition.name)))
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

fn component_selected(
    component: &Option<String>,
    selected: &std::collections::BTreeSet<String>,
) -> bool {
    component
        .as_ref()
        .map(|id| selected.contains(id))
        .unwrap_or(true)
}

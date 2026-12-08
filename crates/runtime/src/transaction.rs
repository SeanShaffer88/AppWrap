use appwrap_core::error::IoContext;
use std::collections::BTreeMap;
use std::fs;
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
        manifest: &PackageManifest,
        plan: &InstallPlan,
        root: &Path,
        scope: InstallScope,
        shortcuts: &[ShortcutDefinition],
        backup_directory: &Path,
        arp: Option<InstallReceipt>,
    ) -> Result<Self> {
        fs::create_dir_all(backup_directory).context(backup_directory)?;
        let mut registry = BTreeMap::new();
        for entry in manifest
            .registry
            .iter()
            .filter(|entry| component_selected(&entry.component, &plan.components))
        {
            let key = registry_key(entry.hive, &entry.path, &entry.name);
            registry.insert(
                key,
                platform::read_registry_value(entry.hive, &entry.path, &entry.name)?,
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
            environment.insert(key, platform::read_registry_value(hive, path, &entry.name)?);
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
                    platform::read_registry_value(RegistryHive::Hkcu, &path, name)?,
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
                copy_file(&path, &backup)?;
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
                existed: platform::service_exists(definition),
            })
            .collect();
        let firewall = manifest
            .firewall
            .iter()
            .filter(|entry| component_selected(&entry.component, &plan.components))
            .map(|definition| FirewallSnapshot {
                definition: definition.clone(),
                existed: platform::firewall_rule_exists(definition),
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

    pub fn save(&self, path: &Path) -> Result<()> {
        appwrap_core::journal::atomic_write_json(path, self)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).context(path)?;
        serde_json::from_slice(&bytes).map_err(Error::from)
    }

    pub fn restore(&self) -> Result<()> {
        for (key, value) in &self.registry {
            let (hive, path, name) = parse_registry_key(key)?;
            restore_registry_value(hive, path, name, value)?;
        }
        for (key, value) in &self.environment {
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
            restore_registry_value(hive, path, name, value)?;
        }
        for (key, value) in &self.associations {
            let (hive, path, name) = parse_registry_key(key)?;
            restore_registry_value(hive, path, name, value)?;
        }
        for shortcut in &self.shortcuts {
            match &shortcut.backup {
                Some(backup) => copy_file(backup, &shortcut.path)?,
                None => {
                    let _ = platform::remove_shortcut(&shortcut.path);
                }
            }
        }
        for service in &self.services {
            if !service.existed {
                let _ = platform::remove_service(&service.definition);
            }
        }
        for rule in &self.firewall {
            if !rule.existed {
                let _ = platform::remove_firewall(&rule.definition);
            }
        }
        match &self.arp {
            Some(receipt) => platform::register_arp(receipt)?,
            None => {}
        }
        Ok(())
    }
}

fn restore_registry_value(
    hive: appwrap_core::condition::RegistryHive,
    path: &str,
    name: &str,
    value: &Option<RegistryValue>,
) -> Result<()> {
    match value {
        Some(value) => platform::write_registry(hive, path, name, value),
        None => match platform::delete_registry(hive, path, name) {
            Ok(()) => Ok(()),
            Err(_) => Ok(()),
        },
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
        appwrap_core::manifest::ShortcutLocation::Desktop => match scope {
            InstallScope::PerUser => {
                std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("Desktop"))
            }
            InstallScope::PerMachine => {
                std::env::var_os("PUBLIC").map(|public| PathBuf::from(public).join("Desktop"))
            }
        },
        appwrap_core::manifest::ShortcutLocation::StartMenu => match scope {
            InstallScope::PerUser => std::env::var_os("APPDATA"),
            InstallScope::PerMachine => std::env::var_os("ProgramData"),
        }
        .map(|base| PathBuf::from(base).join("Microsoft\\Windows\\Start Menu\\Programs")),
        appwrap_core::manifest::ShortcutLocation::Startup => match scope {
            InstallScope::PerUser => std::env::var_os("APPDATA"),
            InstallScope::PerMachine => std::env::var_os("ProgramData"),
        }
        .map(|base| PathBuf::from(base).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup")),
    }
    .ok_or_else(|| Error::message("shortcut location is unavailable"))?;
    Ok(directory.join(format!("{}.lnk", definition.name)))
}

pub fn copy_file(source: &Path, destination: &Path) -> Result<()> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).context(parent)?;
    }
    let temporary = destination.with_file_name(format!(
        ".{}.appwrap-{}.tmp",
        destination
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("file"),
        std::process::id()
    ));
    fs::copy(source, &temporary).context(&temporary)?;
    if destination.exists() {
        fs::remove_file(destination).context(destination)?;
    }
    fs::rename(&temporary, destination).context(destination)?;
    Ok(())
}

pub fn copy_tree(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination).context(destination)?;
    for entry in fs::read_dir(source).context(source)? {
        let entry = entry.context(source)?;
        let source = entry.path();
        let destination = destination.join(entry.file_name());
        if source.is_dir() {
            copy_tree(&source, &destination)?;
        } else {
            copy_file(&source, &destination)?;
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

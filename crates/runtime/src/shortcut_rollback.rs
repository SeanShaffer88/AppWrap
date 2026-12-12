//! Ownership records for precisely the stock AppWrap Start Menu link.
//! A matching target alone cannot authorize replacing a user-edited link.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use appwrap_core::condition::Condition;
use appwrap_core::error::IoContext;
use appwrap_core::integrity::{sha256, sha256_file};
use appwrap_core::journal::{atomic_write_bytes, InstallReceipt};
use appwrap_core::manifest::{InstallScope, PackageManifest, ShortcutDefinition, ShortcutLocation};
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Architecture, Error, Result};
use serde::{Deserialize, Serialize};

use crate::install_journal::reject_linked_path;
use crate::model::LoadedInstaller;
use crate::platform;

pub(crate) const PREVIOUS_LINK: &str = "prior-AppWrap.lnk";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LinkIdentity {
    schema_version: u32,
    receipt_sha256: [u8; 32],
    package_sha256: [u8; 32],
    link_sha256: [u8; 32],
    path: PathBuf,
}

pub(crate) fn stock(manifest: &PackageManifest) -> Option<&ShortcutDefinition> {
    let [shortcut] = manifest.install.shortcuts.as_slice() else {
        return None;
    };
    if manifest.package.id == "appwrap"
        && manifest.package.main_executable.as_deref() == Some("AppWrap.exe")
        && shortcut.name == "AppWrap"
        && shortcut.target == "{app}/AppWrap.exe"
        && shortcut.location == ShortcutLocation::StartMenu
        && shortcut.default_enabled
        && shortcut.condition == Condition::Always(true)
        && shortcut.arguments.is_empty()
        && shortcut.working_dir.is_none()
        && shortcut.icon.is_none()
    {
        Some(shortcut)
    } else {
        None
    }
}

fn refusal(detail: &str) -> Error {
    Error::Validation(format!("{detail} AppWrap did not start rollback."))
}

fn regular_bytes(path: &Path, limit: u64) -> Result<Vec<u8>> {
    reject_linked_path(path)?;
    let meta = fs::symlink_metadata(path).context(path)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > limit {
        return Err(refusal(
            "The AppWrap Start Menu shortcut or its record is not a supported regular file.",
        ));
    }
    let bytes = fs::read(path).context(path)?;
    if (bytes.len() as u64) != meta.len() {
        return Err(refusal(
            "The AppWrap Start Menu shortcut or its record changed while being checked.",
        ));
    }
    Ok(bytes)
}

fn read_link_bytes(path: &Path) -> Result<Vec<u8>> {
    regular_bytes(path, 128 * 1024)
}

fn inspect_link(
    path: &Path,
    paths: &InstallPaths,
    definition: &ShortcutDefinition,
    receipt: &InstallReceipt,
) -> Result<()> {
    let target = platform::resolve_target(
        &paths.root,
        &definition.target,
        &receipt.version,
        Architecture::current(),
    )?;
    let parent = target
        .parent()
        .ok_or_else(|| refusal("The AppWrap shortcut working folder cannot be verified."))?;
    let data = serde_json::json!({
        "link": platform::shortcut_local_path(path)?,
        "target": platform::shortcut_local_path(&target)?,
        "working_dir": platform::shortcut_local_path(parent)?,
        "arguments": definition.arguments,
    });
    let argument = hex::encode(serde_json::to_vec(&data)?);
    let result = platform::run_powershell_text(
        include_str!("platform/check-default-shortcut.ps1"),
        &[argument],
        Duration::from_secs(30),
    )?;
    if !result.status.success() {
        return Err(refusal("The AppWrap Start Menu shortcut does not match its verified target, working folder, or arguments."));
    }
    Ok(())
}

fn record_path(paths: &InstallPaths, receipt_hash: &[u8; 32]) -> PathBuf {
    paths
        .state
        .join(format!("stock-shortcut-{}.json", hex::encode(receipt_hash)))
}

/// Record a newly created stock link only when the runtime actually executed
/// the selected default integration and the uninstaller is the same Setup.
pub(crate) fn record_install(
    loaded: &LoadedInstaller,
    paths: &InstallPaths,
    selected: &[ShortcutDefinition],
    receipt: &InstallReceipt,
    receipt_bytes: &[u8],
) -> Result<()> {
    let Some(definition) = stock(&loaded.manifest) else {
        return Ok(());
    };
    if paths.per_machine
        || !loaded.trusted
        || selected.len() != 1
        || selected[0].name != definition.name
        || paths.root
            != InstallPaths::resolve(
                InstallScope::PerUser,
                &receipt.app_id,
                None,
                &receipt.version,
            )?
            .root
    {
        return Ok(());
    }
    crate::registered_image::verify_slot(
        &paths.state,
        &receipt.uninstaller,
        &appwrap_core::archive::read_overlay(&loaded.path)?,
    )?;
    let package_sha256 = sha256_file(&receipt.uninstaller)?;
    if package_sha256 != sha256_file(&loaded.path)? {
        return Ok(());
    }
    let path = platform::shortcut_path(definition, InstallScope::PerUser)?;
    let identity = LinkIdentity {
        schema_version: 1,
        receipt_sha256: sha256(receipt_bytes),
        package_sha256,
        link_sha256: sha256(&read_link_bytes(&path)?),
        path,
    };
    inspect_link(&identity.path, paths, definition, receipt)?;
    if sha256(&read_link_bytes(&identity.path)?) != identity.link_sha256 {
        return Err(refusal(
            "The newly installed AppWrap shortcut changed before its identity was recorded.",
        ));
    }
    let path = record_path(paths, &identity.receipt_sha256);
    reject_linked_path(&path)?;
    atomic_write_bytes(&path, &serde_json::to_vec_pretty(&identity)?)?;
    Ok(())
}

fn read_owned(
    paths: &InstallPaths,
    manifest: &PackageManifest,
    receipt: &InstallReceipt,
    receipt_bytes: &[u8],
    package_sha256: [u8; 32],
) -> Result<(LinkIdentity, Vec<u8>)> {
    let definition = stock(manifest).ok_or_else(|| {
        refusal("The package does not use the standard AppWrap Start Menu shortcut.")
    })?;
    let path = platform::shortcut_path(definition, InstallScope::PerUser)?;
    let receipt_hash = sha256(receipt_bytes);
    let record = record_path(paths, &receipt_hash);
    let identity: LinkIdentity =
        serde_json::from_slice(&regular_bytes(&record, 16 * 1024).map_err(|_| {
            refusal("There is no verified record for the installed AppWrap Start Menu shortcut.")
        })?)?;
    let link = read_link_bytes(&path).map_err(|_| {
        refusal("The installed AppWrap Start Menu shortcut is missing or unreadable.")
    })?;
    if identity.schema_version != 1
        || identity.receipt_sha256 != receipt_hash
        || identity.package_sha256 != package_sha256
        || identity.path != path
        || identity.link_sha256 != sha256(&link)
    {
        return Err(refusal(
            "The installed AppWrap Start Menu shortcut is not the exact installer-owned copy.",
        ));
    }
    inspect_link(&path, paths, definition, receipt)?;
    if read_link_bytes(&path)? != link {
        return Err(refusal(
            "The AppWrap Start Menu shortcut changed while being checked.",
        ));
    }
    Ok((identity, link))
}

pub(crate) fn verify_restored_record(paths: &InstallPaths, identity: &LinkIdentity) -> Result<()> {
    let record = record_path(paths, &identity.receipt_sha256);
    let restored: LinkIdentity = serde_json::from_slice(&regular_bytes(&record, 16 * 1024)?)?;
    if &restored != identity || sha256(&read_link_bytes(&identity.path)?) != identity.link_sha256 {
        return Err(Error::Integrity(
            "Setup did not restore the exact saved Start Menu shortcut and ownership record."
                .into(),
        ));
    }
    Ok(())
}

pub(crate) fn save_previous(
    paths: &InstallPaths,
    metadata: &Path,
    manifest: &PackageManifest,
    receipt: &InstallReceipt,
    receipt_bytes: &[u8],
    package_sha256: [u8; 32],
) -> Result<LinkIdentity> {
    let (identity, link) = read_owned(paths, manifest, receipt, receipt_bytes, package_sha256)?;
    let saved = metadata.join(PREVIOUS_LINK);
    reject_linked_path(&saved)?;
    atomic_write_bytes(&saved, &link)?;
    Ok(identity)
}

pub(crate) struct PreparedLink {
    pub(crate) path: PathBuf,
    pub(crate) previous: Vec<u8>,
    pub(crate) current: Vec<u8>,
}

impl PreparedLink {
    pub(crate) fn verify_current(&self) -> Result<()> {
        if read_link_bytes(&self.path)? != self.current {
            return Err(refusal(
                "The installed AppWrap Start Menu shortcut changed before rollback.",
            ));
        }
        Ok(())
    }

    pub(crate) fn verify_previous(
        &self,
        paths: &InstallPaths,
        receipt: &InstallReceipt,
        manifest: &PackageManifest,
    ) -> Result<()> {
        if read_link_bytes(&self.path)? != self.previous {
            return Err(Error::Integrity(
                "AppWrap did not restore the exact saved Start Menu shortcut.".into(),
            ));
        }
        inspect_link(
            &self.path,
            paths,
            stock(manifest).ok_or_else(|| {
                Error::Integrity("The saved AppWrap shortcut definition is missing.".into())
            })?,
            receipt,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare(
    paths: &InstallPaths,
    metadata: &Path,
    snapshot: &crate::transaction::IntegrationSnapshot,
    previous_binding: Option<&LinkIdentity>,
    previous_manifest: &PackageManifest,
    previous_receipt: &InstallReceipt,
    previous_receipt_bytes: &[u8],
    previous_package_sha: [u8; 32],
    current_manifest: &PackageManifest,
    current_receipt: &InstallReceipt,
    current_receipt_bytes: &[u8],
    current_package_sha: [u8; 32],
) -> Result<Option<PreparedLink>> {
    if previous_manifest.install.shortcuts.is_empty()
        && current_manifest.install.shortcuts.is_empty()
        && snapshot.shortcuts.is_empty()
    {
        return Ok(None);
    }
    let (Some(previous), Some(current), [saved]) = (
        stock(previous_manifest),
        stock(current_manifest),
        snapshot.shortcuts.as_slice(),
    ) else {
        return Err(refusal(
            "This set of Windows shortcuts is not supported for manual rollback.",
        ));
    };
    let path = platform::shortcut_path(current, InstallScope::PerUser)?;
    if platform::shortcut_path(previous, InstallScope::PerUser)? != path
        || saved.path != path
        || serde_json::to_value(&saved.definition)? != serde_json::to_value(current)?
    {
        return Err(refusal(
            "The saved AppWrap shortcut does not match the fixed Start Menu path.",
        ));
    }
    let binding = previous_binding.ok_or_else(|| {
        refusal("There is no verified predecessor copy of the AppWrap Start Menu shortcut.")
    })?;
    let previous_record = record_path(paths, &sha256(previous_receipt_bytes));
    let recorded: LinkIdentity =
        serde_json::from_slice(&regular_bytes(&previous_record, 16 * 1024).map_err(|_| {
            refusal("The previous AppWrap shortcut ownership record is missing or unreadable.")
        })?)?;
    let saved_link = metadata.join(PREVIOUS_LINK);
    let previous_bytes = read_link_bytes(&saved_link)
        .map_err(|_| refusal("The saved AppWrap Start Menu shortcut is missing or unreadable."))?;
    if binding.schema_version != 1
        || binding != &recorded
        || binding.path != path
        || binding.receipt_sha256 != sha256(previous_receipt_bytes)
        || binding.package_sha256 != previous_package_sha
        || binding.link_sha256 != sha256(&previous_bytes)
    {
        return Err(refusal("The saved AppWrap Start Menu shortcut does not match its recorded installer-owned copy."));
    }
    inspect_link(&saved_link, paths, previous, previous_receipt)?;
    let (_, current_bytes) = read_owned(
        paths,
        current_manifest,
        current_receipt,
        current_receipt_bytes,
        current_package_sha,
    )?;
    Ok(Some(PreparedLink {
        path,
        previous: previous_bytes,
        current: current_bytes,
    }))
}

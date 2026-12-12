//! Manual rollback restores one verified native install. Older backups remain
//! useful for recovery, but an unproved uninstall identity cannot be activated.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use appwrap_core::archive::{payload_archive_path, read_overlay, ArchiveReader};
use appwrap_core::condition::{Condition, RegistryHive};
use appwrap_core::error::IoContext;
use appwrap_core::integrity::{sha256, sha256_file};
use appwrap_core::journal::{
    atomic_write_bytes, InstallJournal, InstallReceipt, JournalStage, RecoveryRecord,
};
use appwrap_core::manifest::{InstallScope, PackageManifest, RegistryValue};
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Error, Result, Version};

use crate::backup_metadata::{self, PredecessorProof};
use crate::install_journal::{reject_linked_path, same_recorded_version, select_attempt};
use crate::model::LoadedInstaller;
use crate::platform;
use crate::policy;
use crate::shortcut_rollback::{self, PreparedLink};
use crate::sink::{from_mode, ExecutionMode, InstallerExecutor};

const OLD_RECEIPT: &str = "prior-receipt.json";
pub(crate) const OLD_INSTALLER: &str = "prior-installer.exe";

fn refusal(detail: &str) -> Error {
    Error::Validation(format!("{detail} AppWrap did not start rollback."))
}

fn verify_image(path: &Path, receipt: &InstallReceipt, pins: &[[u8; 32]]) -> Result<ArchiveReader> {
    reject_linked_path(path)?;
    let meta = fs::symlink_metadata(path).context(path)?;
    if !meta.is_file() || meta.len() > 512 * 1024 * 1024 {
        return Err(refusal(
            "The recorded installer is not a supported regular file.",
        ));
    }
    let overlay = read_overlay(path)?;
    if !overlay.verify_signature(pins)? {
        return Err(refusal("The recorded installer signer is not trusted."));
    }
    let reader = ArchiveReader::open_overlay(path, &overlay)?;
    let package = &reader.manifest().package;
    if receipt.schema_version != 1
        || receipt.app_id != package.id
        || receipt.name != package.name
        || receipt.publisher != package.publisher
        || !same_recorded_version(&receipt.version, &package.version)
    {
        return Err(refusal(
            "The verified installer does not match the recorded application.",
        ));
    }
    Ok(reader)
}

/// Best-effort evidence collection. Upgrades and separate automatic
/// rollback can still use an ordinary backup, but manual activation must
/// refuse it if this proof was unavailable.
pub(crate) fn capture_predecessor(
    executor: &dyn InstallerExecutor,
    paths: &InstallPaths,
    backup: &Path,
    receipt: &InstallReceipt,
    bytes: &[u8],
    trusted_keys: &[[u8; 32]],
) -> Result<Option<PredecessorProof>> {
    if executor.mode().is_dry_run()
        || paths.per_machine
        || receipt.uninstaller != paths.state.join("uninstall.exe")
        || receipt.scope != InstallScope::PerUser.label()
        || bytes.len() > 1024 * 1024
        || verify_registration(receipt).is_err()
    {
        return Ok(None);
    }
    let Ok(previous_image) = verify_image(&receipt.uninstaller, receipt, trusted_keys) else {
        return Ok(None);
    };
    let directory = backup_metadata::metadata_dir(backup)?;
    let previous_receipt = directory.join(OLD_RECEIPT);
    let previous_installer = directory.join(OLD_INSTALLER);
    reject_linked_path(&previous_receipt)?;
    reject_linked_path(&previous_installer)?;
    let uninstall_sha256 = sha256_file(&receipt.uninstaller)?;
    executor.write_bytes(&previous_receipt, bytes)?;
    executor.copy_file(&receipt.uninstaller, &previous_installer)?;
    if sha256_file(&previous_installer)? != uninstall_sha256 {
        return Err(Error::Integrity(
            "The saved installer changed while it was copied.".into(),
        ));
    }
    // An unproved prior link does not make the ordinary upgrade fail, but
    // it cannot supply a link for a later manual rollback.
    let shortcut = if shortcut_rollback::stock(previous_image.manifest()).is_some() {
        shortcut_rollback::save_previous(
            paths,
            &directory,
            previous_image.manifest(),
            receipt,
            bytes,
            uninstall_sha256,
        )
        .ok()
    } else {
        None
    };
    Ok(Some(PredecessorProof {
        receipt_sha256: sha256(bytes),
        uninstall_sha256,
        shortcut,
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fingerprint(u64, [u8; 32]);

#[derive(Default, PartialEq, Eq)]
struct Tree {
    files: BTreeMap<PathBuf, Fingerprint>,
    folders: BTreeSet<PathBuf>,
}

fn inventory(root: &Path) -> Result<Tree> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    reject_linked_path(root)?;
    let mut tree = Tree::default();
    let mut scan = vec![root.to_path_buf()];
    let mut size = 0u64;
    while let Some(directory) = scan.pop() {
        for item in fs::read_dir(&directory).context(&directory)? {
            let item = item.context(&directory)?;
            let path = item.path();
            let relative = path
                .strip_prefix(root)
                .map_err(|_| refusal("A file is outside the rollback folder."))?;
            let meta = fs::symlink_metadata(&path).context(&path)?;
            if relative.components().count() > 32
                || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                return Err(refusal(
                    "The rollback files contain a linked or unsupported path.",
                ));
            }
            if meta.is_dir() {
                tree.folders.insert(relative.to_path_buf());
                scan.push(path);
            } else if meta.is_file() {
                size = size.saturating_add(meta.len());
                if size > 2 * 1024 * 1024 * 1024 {
                    return Err(refusal(
                        "The rollback files are too large to verify safely.",
                    ));
                }
                tree.files.insert(
                    relative.to_path_buf(),
                    Fingerprint(meta.len(), sha256_file(&path)?),
                );
            } else {
                return Err(refusal("The rollback files contain an unsupported item."));
            }
            if tree.files.len() + tree.folders.len() > 8192 {
                return Err(refusal(
                    "The rollback folders contain too many items to verify safely.",
                ));
            }
        }
    }
    Ok(tree)
}

fn owned_files(
    reader: &ArchiveReader,
    receipt: &InstallReceipt,
) -> Result<BTreeMap<PathBuf, Fingerprint>> {
    let mut owned = BTreeMap::new();
    let entries: BTreeMap<_, _> = reader
        .entries()
        .iter()
        .filter(|entry| entry.chunk_index == 0)
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    for file in &reader.manifest().files {
        if file
            .component
            .as_ref()
            .is_some_and(|id| !receipt.component_ids.contains(id))
        {
            continue;
        }
        if !matches!(file.condition, Condition::Always(true)) {
            return Err(refusal(
                "A conditional file cannot be uniquely verified for rollback.",
            ));
        }
        let key = payload_archive_path(&file.destination)?;
        let relative = key
            .strip_prefix("payload/app/")
            .ok_or_else(|| refusal("A package file is outside the application folder."))?;
        let entry = entries
            .get(key.as_str())
            .ok_or_else(|| refusal("A package file is missing from its archive."))?;
        if owned
            .insert(
                PathBuf::from(relative.replace('/', "\\")),
                Fingerprint(entry.full_size, entry.file_hash),
            )
            .is_some()
        {
            return Err(refusal("Multiple package files name the same destination."));
        }
    }
    Ok(owned)
}

fn simple_integrations(manifest: &PackageManifest) -> bool {
    manifest.registry.is_empty()
        && manifest.environment.is_empty()
        && manifest.associations.is_empty()
        && manifest.services.is_empty()
        && manifest.firewall.is_empty()
        && manifest.actions.is_empty()
        && manifest.plugins.is_empty()
        && manifest.migration.crimson_install.is_none()
}

fn verify_files(
    prior: &Tree,
    current: &Tree,
    prior_owned: &BTreeMap<PathBuf, Fingerprint>,
    current_owned: &BTreeMap<PathBuf, Fingerprint>,
) -> Result<()> {
    let unsafe_files = || {
        refusal("Files changed outside the verified installer payload. Keep your current files or restore them separately.")
    };
    for (tree, owned) in [(prior, prior_owned), (current, current_owned)] {
        if owned
            .iter()
            .any(|(path, digest)| tree.files.get(path) != Some(digest))
        {
            return Err(unsafe_files());
        }
    }
    for (tree, other, owned) in [
        (prior, current, prior_owned),
        (current, prior, current_owned),
    ] {
        for (path, digest) in &tree.files {
            if other.files.get(path) != Some(digest)
                && (!owned.contains_key(path)
                    || (other.files.contains_key(path)
                        && (!prior_owned.contains_key(path) || !current_owned.contains_key(path))))
            {
                return Err(unsafe_files());
            }
        }
        for path in tree.folders.difference(&other.folders) {
            if !owned.keys().any(|file| file.starts_with(path)) {
                return Err(unsafe_files());
            }
        }
    }
    Ok(())
}

pub(crate) fn verify_registration(receipt: &InstallReceipt) -> Result<()> {
    let key = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        receipt.app_id
    );
    let uninstaller = format!(
        "\"{}\" --cli uninstall --app-id {} --silent",
        receipt.uninstaller.display(),
        receipt.app_id
    );
    let machine32 = format!(
        "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        receipt.app_id
    );
    if platform::read_registry(RegistryHive::Hklm, &key, "DisplayVersion")?.is_some()
        || platform::read_registry(RegistryHive::Hklm, &machine32, "DisplayVersion")?.is_some()
    {
        return Err(refusal(
            "A second Windows install is registered for this application.",
        ));
    }
    for (name, value) in [
        ("DisplayVersion", receipt.version.to_string()),
        ("DisplayName", receipt.name.clone()),
        ("Publisher", receipt.publisher.clone()),
        (
            "InstallLocation",
            receipt.install_root.to_string_lossy().into_owned(),
        ),
        ("UninstallString", uninstaller.clone()),
        ("QuietUninstallString", uninstaller),
    ] {
        if platform::read_registry(RegistryHive::Hkcu, &key, name)?.as_deref()
            != Some(value.as_str())
        {
            return Err(refusal(
                "The Installed Apps entry does not match the recorded package.",
            ));
        }
    }
    let size = (receipt.estimated_size / 1024).min(u32::MAX as u64) as u32;
    if !matches!(
        platform::read_registry_value(RegistryHive::Hkcu, &key, "EstimatedSize")?,
        Some(RegistryValue::DWord(recorded)) if recorded == size
    ) {
        return Err(refusal(
            "The Installed Apps size does not match the recorded package.",
        ));
    }
    Ok(())
}

pub(crate) fn restore(
    loaded: &LoadedInstaller,
    scope: InstallScope,
    target: &Version,
    trusted_keys: &[[u8; 32]],
    dry_run: bool,
) -> Result<()> {
    let current = &loaded.manifest.package.version;
    let app_id = &loaded.manifest.package.id;
    if scope != InstallScope::PerUser
        || !loaded.trusted
        || !crate::version_backups::rollback_target(target, current)
    {
        return Err(refusal("Rollback requires a trusted installer, a default per-user install, and a different version that is not newer."));
    }
    let paths = InstallPaths::resolve(scope, app_id, None, current)?;
    let _mutex = platform::acquire_instance_mutex(app_id, false)?;
    let uninstall = paths.state.join("uninstall.exe");
    let receipt_path = paths.receipt();
    let journal_path = paths.journal();
    let backup = crate::version_backups::select(&paths, app_id, scope, target)?;
    for path in [
        &uninstall,
        &receipt_path,
        &journal_path,
        &backup,
        &paths.root,
    ] {
        reject_linked_path(path)?;
    }
    let Some((receipt, current_bytes)) =
        policy::load_validated_receipt_bytes(&receipt_path, app_id, Some(current))?
    else {
        return Err(refusal("The current install receipt is missing."));
    };
    let saved_journal = fs::read(&journal_path).context(&journal_path)?;
    let journal: InstallJournal = serde_json::from_slice(&saved_journal)?;
    if receipt.install_root != paths.root
        || receipt.scope != scope.label()
        || receipt.uninstaller != uninstall
        || journal.schema_version != 1
        || select_attempt(
            Some(journal.clone()),
            &paths,
            Some(&receipt),
            app_id,
            current,
            scope,
            false,
        )?
        .is_some()
    {
        return Err(refusal(
            "The current install, registration, and journal do not agree.",
        ));
    }
    let same_app_uninstall = std::env::current_exe()
        .is_ok_and(|path| fs::canonicalize(path).ok() == fs::canonicalize(&uninstall).ok());
    if same_app_uninstall {
        return Err(refusal(
            "Run rollback from the original Setup, not the registered uninstall program.",
        ));
    }
    verify_registration(&receipt)?;
    let mut pins = trusted_keys.to_vec();
    pins.push(appwrap_core::crypto::parse_public_key(&loaded.public_key)?.to_bytes());
    let current_image = verify_image(&uninstall, &receipt, &pins)?;
    let current_uninstall_hash = sha256_file(&uninstall)?;
    if current_uninstall_hash != sha256_file(&loaded.path)? {
        return Err(refusal(
            "The selected Setup is not the exact package registered for this installation.",
        ));
    }
    let proof = backup_metadata::predecessor(&backup)?;
    let snapshot = backup_metadata::load(&backup)?;
    let directory = backup_metadata::metadata_dir(&backup)?;
    let prior_receipt_path = directory.join(OLD_RECEIPT);
    let prior_installer = directory.join(OLD_INSTALLER);
    reject_linked_path(&prior_receipt_path)?;
    let meta = fs::symlink_metadata(&prior_receipt_path).context(&prior_receipt_path)?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return Err(refusal(
            "The saved previous receipt is not a supported regular file.",
        ));
    }
    let previous_bytes = fs::read(&prior_receipt_path).context(&prior_receipt_path)?;
    if sha256(&previous_bytes) != proof.receipt_sha256 {
        return Err(refusal(
            "The saved previous receipt does not match its backup record.",
        ));
    }
    let prior: InstallReceipt = serde_json::from_slice(&previous_bytes)?;
    if prior.app_id != *app_id
        || prior.scope != scope.label()
        || prior.install_root != paths.root
        || prior.uninstaller != uninstall
        || !same_recorded_version(&prior.version, target)
        || serde_json::to_value(snapshot.arp.as_ref())? != serde_json::to_value(&prior)?
        || !snapshot.registry.is_empty()
        || !snapshot.environment.is_empty()
        || !snapshot.associations.is_empty()
        || !snapshot.services.is_empty()
        || !snapshot.firewall.is_empty()
    {
        return Err(refusal(
            "The saved previous receipt or Windows integration cannot be verified.",
        ));
    }
    let previous_image = verify_image(&prior_installer, &prior, &pins)?;
    if sha256_file(&prior_installer)? != proof.uninstall_sha256 {
        return Err(refusal(
            "The saved previous installer does not match its backup record.",
        ));
    }
    if !simple_integrations(current_image.manifest())
        || !simple_integrations(previous_image.manifest())
    {
        return Err(refusal(
            "This installer uses Windows integrations that cannot be safely rolled back yet.",
        ));
    }
    let previous_tree = inventory(&backup)?;
    let current_tree = inventory(&paths.root)?;
    verify_files(
        &previous_tree,
        &current_tree,
        &owned_files(&previous_image, &prior)?,
        &owned_files(&current_image, &receipt)?,
    )?;
    let link = shortcut_rollback::prepare(
        &paths,
        &directory,
        &snapshot,
        proof.shortcut.as_ref(),
        previous_image.manifest(),
        &prior,
        &previous_bytes,
        proof.uninstall_sha256,
        current_image.manifest(),
        &receipt,
        &current_bytes,
        current_uninstall_hash,
    )?;
    if dry_run {
        return Ok(());
    }
    let previous_manifest = previous_image.manifest().clone();
    drop(previous_image);
    drop(current_image);
    if let Some(executable) = &loaded.manifest.package.main_executable {
        platform::stop_application_processes(executable, &paths.root)?;
    }
    if inventory(&paths.root)? != current_tree {
        return Err(refusal(
            "The application files changed while preparing rollback.",
        ));
    }
    commit(
        &paths,
        receipt,
        current_bytes,
        saved_journal,
        journal,
        prior,
        previous_bytes,
        &backup,
        previous_tree,
        current_tree,
        current_uninstall_hash,
        &prior_installer,
        proof,
        link,
        &previous_manifest,
    )
}

#[allow(clippy::too_many_arguments)]
fn commit(
    paths: &InstallPaths,
    current: InstallReceipt,
    current_bytes: Vec<u8>,
    saved_journal: Vec<u8>,
    mut interrupted: InstallJournal,
    prior: InstallReceipt,
    previous_bytes: Vec<u8>,
    backup: &Path,
    previous_tree: Tree,
    current_tree: Tree,
    old_hash: [u8; 32],
    prior_installer: &Path,
    proof: PredecessorProof,
    link: Option<PreparedLink>,
    previous_manifest: &PackageManifest,
) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let recovery = paths.state.join(format!(
        "ManualRollback-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&recovery).context(&recovery)?;
    let original_tree = recovery.join("replaced-app");
    let new_tree = recovery.join("prior-app");
    let original_uninstall = recovery.join("replaced-uninstall.exe");
    let new_uninstall = recovery.join("prior-uninstall.exe");
    let executor = from_mode(ExecutionMode::Live);
    executor.copy_tree(backup, &new_tree)?;
    if inventory(&new_tree)? != previous_tree {
        return Err(refusal(
            "The copied backup does not match the verified files.",
        ));
    }
    executor.copy_file(&current.uninstaller, &original_uninstall)?;
    if old_hash != sha256_file(&original_uninstall)? {
        return Err(refusal(
            "The current installer changed while preparing rollback.",
        ));
    }
    executor.copy_file(prior_installer, &new_uninstall)?;
    if sha256_file(&new_uninstall)? != proof.uninstall_sha256 {
        return Err(refusal(
            "The saved previous installer changed while preparing rollback.",
        ));
    }
    let receipt_path = paths.receipt();
    let journal_path = paths.journal();
    atomic_write_bytes(recovery.join("replaced-receipt.json"), &current_bytes)?;
    atomic_write_bytes(recovery.join("replaced-journal.json"), &saved_journal)?;
    if let Some(link) = &link {
        link.verify_current()?;
        atomic_write_bytes(recovery.join("replaced-AppWrap.lnk"), &link.current)?;
    }
    if inventory(&paths.root)? != current_tree
        || sha256_file(&current.uninstaller)? != old_hash
        || fs::read(&receipt_path).context(&receipt_path)? != current_bytes
        || fs::read(&journal_path).context(&journal_path)? != saved_journal
    {
        return Err(refusal(
            "The current install changed while preparing rollback.",
        ));
    }
    verify_registration(&current)?;
    interrupted.stage = JournalStage::Failed;
    interrupted.recovery = Some(RecoveryRecord {
        reason: "Manual rollback did not finish.".into(),
        backup_path: Some(recovery.clone()),
        failed_steps: vec![
            "Verify and restore the original application and install records.".into(),
        ],
    });
    atomic_write_bytes(&journal_path, &serde_json::to_vec_pretty(&interrupted)?)?;
    let mut moved_app = false;
    let mut installed_prior = false;
    let mut changed_image = false;
    let mut changed_link = false;
    let result = (|| -> Result<()> {
        fs::rename(&paths.root, &original_tree).context(&original_tree)?;
        moved_app = true;
        fs::rename(&new_tree, &paths.root).context(&paths.root)?;
        installed_prior = true;
        fs::rename(&new_uninstall, &current.uninstaller).context(&current.uninstaller)?;
        changed_image = true;
        atomic_write_bytes(&receipt_path, &previous_bytes)?;
        if let Some(link) = &link {
            link.verify_current()?;
            atomic_write_bytes(&link.path, &link.previous)?;
            changed_link = true;
            link.verify_previous(paths, &prior, previous_manifest)?;
        }
        platform::register_arp(&prior)?;
        verify_registration(&prior)?;
        if sha256_file(&prior.uninstaller)? != proof.uninstall_sha256
            || fs::read(&receipt_path).context(&receipt_path)? != previous_bytes
            || inventory(&paths.root)? != previous_tree
        {
            return Err(Error::Integrity(
                "The restored installation differs from the verified backup.".into(),
            ));
        }
        let mut complete = InstallJournal::new(
            &prior.app_id,
            prior.version.clone(),
            prior.previous_version.clone(),
            paths.root.clone(),
            paths.staging.clone(),
            paths.state.join("integration-before.json"),
        );
        complete.stage = JournalStage::Complete;
        atomic_write_bytes(&journal_path, &serde_json::to_vec_pretty(&complete)?)?;
        Ok(())
    })();
    if let Err(error) = result {
        let compensation = (|| -> Result<()> {
            if installed_prior {
                fs::rename(&paths.root, &new_tree).context(&new_tree)?;
            }
            if moved_app {
                fs::rename(&original_tree, &paths.root).context(&paths.root)?;
            }
            if changed_image {
                fs::rename(&original_uninstall, &current.uninstaller)
                    .context(&current.uninstaller)?;
            }
            if changed_link {
                if let Some(link) = &link {
                    reject_linked_path(&link.path)?;
                    atomic_write_bytes(&link.path, &link.current)?;
                    link.verify_current()?;
                }
            }
            if sha256_file(&current.uninstaller)? != old_hash {
                return Err(Error::Integrity(
                    "Could not recover the current installer image.".into(),
                ));
            }
            atomic_write_bytes(&receipt_path, &current_bytes)?;
            platform::register_arp(&current)?;
            verify_registration(&current)?;
            atomic_write_bytes(&journal_path, &saved_journal)?;
            Ok(())
        })();
        return match compensation {
            Ok(()) => Err(error),
            Err(repair) => Err(Error::message(format!(
                "{error}; recovery is incomplete: {repair}. AppWrap kept the recovery files."
            ))),
        };
    }
    // Keep the displaced tree and records outside the live install. No
    // user file is deleted by this held lifecycle prototype.
    Ok(())
}

//! Guard the registered Setup image during a native default per-user upgrade.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use appwrap_core::error::IoContext;
use appwrap_core::integrity::{sha256, sha256_file};
use appwrap_core::journal::InstallReceipt;
use appwrap_core::manifest::InstallScope;
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Error, Result};

use crate::backup_metadata::{self, PredecessorProof};
use crate::install_journal::reject_linked_path;
use crate::manual_rollback::OLD_INSTALLER;
use crate::model::LoadedInstaller;
use crate::shortcut_rollback::{self, LinkIdentity};
use crate::sink::InstallerExecutor;

pub(crate) struct NativeImage {
    path: PathBuf,
    source: PathBuf,
    previous_sha: [u8; 32],
    incoming_sha: [u8; 32],
    saved: Option<PathBuf>,
    shortcut: Option<LinkIdentity>,
}

fn digest(path: &Path) -> Result<Option<[u8; 32]>> {
    reject_linked_path(path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata)
            if metadata.is_file() && metadata.len() > 0 && metadata.len() <= 512 * 1024 * 1024 =>
        {
            Ok(Some(sha256_file(path)?))
        }
        Ok(_) => Err(Error::Validation(
            "The registered Setup is not a supported regular file.".into(),
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context(path),
    }
}

impl NativeImage {
    pub(crate) fn prepare(
        loaded: &LoadedInstaller,
        paths: &InstallPaths,
        receipt: &InstallReceipt,
        receipt_bytes: &[u8],
        backup: &Path,
        proof: Option<&PredecessorProof>,
    ) -> Result<Option<Self>> {
        let scope = InstallScope::PerUser;
        if paths.per_machine
            || paths.root
                != InstallPaths::resolve(scope, &receipt.app_id, None, &receipt.version)?.root
        {
            // Keeping the wider legacy scope is separate from qualifying it.
            return Ok(None);
        }
        let refusal = || {
            Error::Validation(
            "Setup cannot prove it can restore the original registered installer. The existing app files were not changed.".into()
        )
        };
        let path = paths.state.join("uninstall.exe");
        if receipt.uninstaller != path || receipt.scope != scope.label() {
            return Err(refusal());
        }
        let source = std::env::current_exe().context("current Setup")?;
        let previous_sha = digest(&path)?.ok_or_else(refusal)?;
        let incoming_sha = digest(&source)?.ok_or_else(refusal)?;
        let saved = if previous_sha == incoming_sha {
            // The older standalone compiler CLI can perform a no-image-change
            // upgrade. It cannot replace a distinct installed signed image.
            None
        } else {
            let proof = proof.ok_or_else(refusal)?;
            let saved = backup_metadata::metadata_dir(backup)?.join(OLD_INSTALLER);
            if !loaded.trusted
                || proof.receipt_sha256 != sha256(receipt_bytes)
                || proof.uninstall_sha256 != previous_sha
                || digest(&saved)? != Some(previous_sha)
                || digest(&loaded.path)? != Some(incoming_sha)
            {
                return Err(refusal());
            }
            Some(saved)
        };
        Ok(Some(Self {
            path,
            source,
            previous_sha,
            incoming_sha,
            saved,
            shortcut: proof.and_then(|proof| proof.shortcut.clone()),
        }))
    }

    pub(crate) fn install(&self, executor: &dyn InstallerExecutor) -> Result<PathBuf> {
        if digest(&self.path)? != Some(self.previous_sha) {
            return Err(Error::Integrity(
                "The registered installer changed while preparing the update.".into(),
            ));
        }
        if let Some(saved) = &self.saved {
            self.replace(
                executor,
                &self.source,
                &saved.with_file_name("incoming-image.tmp"),
                self.incoming_sha,
            )?;
        }
        Ok(self.path.clone())
    }

    pub(crate) fn restore(
        &self,
        executor: &dyn InstallerExecutor,
        replacement_attempted: bool,
    ) -> Result<()> {
        match digest(&self.path)? {
            Some(current) if current == self.previous_sha => return Ok(()),
            current if replacement_attempted && (current == Some(self.incoming_sha) || current.is_none()) => (),
            _ => return Err(Error::Integrity("The registered installer changed unexpectedly; Setup kept the original image in the backup.".into())),
        }
        let saved = self.saved.as_ref().ok_or_else(|| {
            Error::Integrity(
                "The original registered installer is not available in this backup.".into(),
            )
        })?;
        self.replace(
            executor,
            saved,
            &saved.with_file_name("restore-image.tmp"),
            self.previous_sha,
        )
    }

    fn replace(
        &self,
        executor: &dyn InstallerExecutor,
        source: &Path,
        staged: &Path,
        expected: [u8; 32],
    ) -> Result<()> {
        reject_linked_path(staged)?;
        reject_linked_path(&self.path)?;
        if staged.exists() {
            return Err(Error::Validation(
                "The registered installer staging path is already occupied.".into(),
            ));
        }
        executor.copy_file(source, staged)?;
        if digest(staged)? != Some(expected) {
            return Err(Error::Integrity(
                "The staged registered installer does not match the verified image.".into(),
            ));
        }
        // Both paths live in this app's state volume. Rename replaces the
        // validated file without first unlinking it. The verified predecessor
        // is a separate copy and is not moved or changed by this operation.
        fs::rename(staged, &self.path).context(&self.path)?;
        if digest(&self.path)? != Some(expected) {
            return Err(Error::Integrity(
                "The registered installer does not match the verified image after replacement."
                    .into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn verify_shortcut(&self, paths: &InstallPaths) -> Result<()> {
        if let Some(identity) = &self.shortcut {
            shortcut_rollback::verify_restored_record(paths, identity)?;
        }
        Ok(())
    }

    pub(crate) fn saved_path(&self) -> Option<&Path> {
        self.saved.as_deref()
    }
}

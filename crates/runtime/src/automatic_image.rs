//! Validate the prior immutable Setup slot before and after automatic recovery.

use std::path::{Path, PathBuf};

use appwrap_core::integrity::{sha256, sha256_file};
use appwrap_core::journal::InstallReceipt;
use appwrap_core::manifest::InstallScope;
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Error, Result};

use crate::backup_metadata::{self, PredecessorProof};
use crate::install_journal::reject_linked_path;
use crate::manual_rollback::OLD_INSTALLER;
use crate::shortcut_rollback::{self, LinkIdentity};

pub(crate) struct NativeImage {
    active: PathBuf,
    saved: PathBuf,
    hash: [u8; 32],
    shortcut: Option<LinkIdentity>,
}

impl NativeImage {
    pub(crate) fn prepare(
        paths: &InstallPaths,
        receipt: &InstallReceipt,
        receipt_bytes: &[u8],
        backup: &Path,
        proof: Option<&PredecessorProof>,
    ) -> Result<Option<Self>> {
        let scope = InstallScope::PerUser;
        let refusal = || {
            Error::Validation(
            "Setup cannot prove it can restore the original registered installer. The existing app files were not changed.".into()
        )
        };
        // The named format is required for every native predecessor before
        // any stop or file replacement. The recovery guarantee below is
        // scoped more narrowly, to the default per-user install only.
        crate::registered_image::verify_slot_shape(&paths.state, &receipt.uninstaller)
            .map_err(|_| refusal())?;
        if paths.per_machine
            || paths.root
                != InstallPaths::resolve(scope, &receipt.app_id, None, &receipt.version)?.root
        {
            return Ok(None);
        }
        // This proof exists only when receipt and Windows registration
        // match the signed package's immutable slot.
        let proof = proof.ok_or_else(refusal)?;
        let saved = backup_metadata::metadata_dir(backup)?.join(OLD_INSTALLER);
        reject_linked_path(&saved)?;
        reject_linked_path(&receipt.uninstaller)?;
        if proof.receipt_sha256 != sha256(receipt_bytes)
            || sha256_file(&receipt.uninstaller)? != proof.uninstall_sha256
            || sha256_file(&saved)? != proof.uninstall_sha256
        {
            return Err(refusal());
        }
        Ok(Some(Self {
            active: receipt.uninstaller.clone(),
            saved,
            hash: proof.uninstall_sha256,
            shortcut: proof.shortcut.clone(),
        }))
    }

    pub(crate) fn verify_intact(&self) -> Result<()> {
        reject_linked_path(&self.active)?;
        if sha256_file(&self.active)? != self.hash {
            return Err(Error::Integrity(
                "The original registered Setup is no longer intact. Setup kept the saved copy."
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

    pub(crate) fn saved_path(&self) -> &Path {
        &self.saved
    }
}

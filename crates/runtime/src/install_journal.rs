//! Decide whether a previous install is finished or still needs recovery.

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use appwrap_core::error::IoContext;
use appwrap_core::journal::{InstallJournal, InstallReceipt, JournalStage};
use appwrap_core::manifest::InstallScope;
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Error, Result, Version};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

pub(crate) fn reject_linked_path(path: &Path) -> Result<()> {
    for ancestor in path.ancestors().filter(|part| !part.as_os_str().is_empty()) {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
                return Err(Error::Validation(
                    "The installation or recovery path contains a link. AppWrap did not start a new install.".into(),
                ));
            }
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error).context(ancestor),
        }
    }
    Ok(())
}

pub(crate) fn select_attempt(
    journal: Option<InstallJournal>,
    paths: &InstallPaths,
    receipt: Option<&InstallReceipt>,
    app_id: &str,
    version: &Version,
    scope: InstallScope,
    resume: bool,
) -> Result<Option<InstallJournal>> {
    let Some(journal) = journal else {
        return if resume {
            Err(Error::Validation(
                "no interrupted installation was found".into(),
            ))
        } else {
            Ok(None)
        };
    };
    if journal.app_id != app_id
        || journal.install_root != paths.root
        || journal.staging_root != paths.staging
        || journal.registry_backup != paths.state.join("integration-before.json")
    {
        return Err(Error::Validation(
            "The install journal does not match this app or its recovery paths. AppWrap kept it unchanged.".into(),
        ));
    }
    if journal.recovery.is_some() || journal.stage == JournalStage::Failed {
        return Err(Error::Validation(
            "The last install has a recovery problem. Restore the previous installation before installing again.".into(),
        ));
    }
    let previous_version = match journal.stage {
        JournalStage::Complete => Some(&journal.version),
        JournalStage::RolledBack => journal.previous_version.as_ref(),
        _ => {
            if !resume {
                return Err(Error::Validation(
                    "an interrupted installation exists; choose Resume or roll back before installing again".into(),
                ));
            }
            if &journal.version != version {
                return Err(Error::Validation(
                    "the interrupted installation belongs to a different package or version".into(),
                ));
            }
            return Ok(Some(journal));
        }
    };
    if resume {
        return Err(Error::Validation(
            "The last install has finished. Do not use Resume. Check the existing installation before continuing.".into(),
        ));
    }

    // A completed upgrade/reinstall leaves a journal in app/scope state,
    // not a version-specific directory. Do not treat its version as the
    // incoming version. Prove it identifies the installed predecessor.
    reject_linked_path(&paths.root)?;
    let root_exists = match fs::symlink_metadata(&paths.root) {
        Ok(metadata) if metadata.is_dir() => true,
        Ok(_) => {
            return Err(Error::Validation(
                "The recorded install folder is not a directory.".into(),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).context(&paths.root),
    };
    let agrees = match (previous_version, receipt, root_exists) {
        (Some(previous), Some(receipt), true) => {
            receipt.schema_version == 1
                && receipt.app_id == app_id
                && &receipt.version == previous
                && receipt.install_root == paths.root
                && receipt.scope == scope.label()
        }
        (None, None, false) => true,
        _ => false,
    };
    if !agrees {
        return Err(Error::Validation(
            "The install journal, receipt, and install folder do not agree. AppWrap kept the existing state unchanged.".into(),
        ));
    }
    Ok(None)
}

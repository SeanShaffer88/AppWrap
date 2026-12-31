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

pub(crate) fn same_recorded_version(left: &Version, right: &Version) -> bool {
    // Version ordering ignores build metadata and equivalent numeric
    // spellings. Two records made for one transaction must agree exactly.
    left.numbers == right.numbers
        && left.prerelease == right.prerelease
        && left.build == right.build
}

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

/// A verified legacy predecessor can stand in for a native receipt only
/// after rollback. Never use it to resume or admit a completed AppWrap attempt.
pub(crate) fn receipt_for_retry<'a>(
    journal: Option<&InstallJournal>,
    native: Option<&'a InstallReceipt>,
    verified_legacy: Option<&'a InstallReceipt>,
    resume: bool,
) -> Option<&'a InstallReceipt> {
    native.or_else(|| {
        if !resume && journal.is_some_and(|journal| journal.stage == JournalStage::RolledBack) {
            verified_legacy
        } else {
            None
        }
    })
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
            if !same_recorded_version(&journal.version, version) {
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
                && same_recorded_version(&receipt.version, previous)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new() -> Self {
            let leaf = format!(
                "appwrap-install-journal-test-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(leaf);
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn paths(&self) -> InstallPaths {
            let state = self.0.join("state");
            InstallPaths {
                root: self.0.join("app"),
                staging: state.join("Staging"),
                rollback: state.join("Versions"),
                logs: state.join("Logs"),
                state,
                per_machine: false,
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn version(n: u32) -> Version {
        Version::parse(&format!("{n}.0.0")).unwrap()
    }

    fn journal(
        paths: &InstallPaths,
        stage: JournalStage,
        whole: u32,
        previous: Option<u32>,
    ) -> InstallJournal {
        let mut journal = InstallJournal::new(
            "fixture",
            version(whole),
            previous.map(version),
            paths.root.clone(),
            paths.staging.clone(),
            paths.state.join("integration-before.json"),
        );
        journal.stage = stage;
        journal
    }

    fn receipt(paths: &InstallPaths) -> InstallReceipt {
        InstallReceipt {
            schema_version: 1,
            app_id: "fixture".into(),
            namespaced_arp: false,
            name: "Fixture".into(),
            version: version(1),
            publisher: "Fixture owner".into(),
            install_root: paths.root.clone(),
            scope: "per-user".into(),
            installed_at: 0,
            uninstaller: paths.state.join("Uninstall.exe"),
            estimated_size: 0,
            component_ids: Vec::new(),
            previous_version: None,
            rollback_available: false,
            license_accepted: false,
            shortcut_choices: None,
            guarded_shortcut_identities: Default::default(),
        }
    }

    fn choose(
        paths: &InstallPaths,
        journal: InstallJournal,
        receipt: Option<&InstallReceipt>,
        resume: bool,
    ) -> Result<Option<InstallJournal>> {
        select_attempt(
            Some(journal),
            paths,
            receipt,
            "fixture",
            &version(2),
            InstallScope::PerUser,
            resume,
        )
    }

    #[test]
    fn live_legacy_evidence_only_helps_a_matching_rolled_back_attempt() {
        let directory = Fixture::new();
        let paths = directory.paths();
        fs::create_dir(&paths.root).unwrap();
        let legacy = receipt(&paths);
        let old = journal(&paths, JournalStage::RolledBack, 2, Some(1));
        let proof = receipt_for_retry(Some(&old), None, Some(&legacy), false);
        assert!(choose(&paths, old.clone(), proof, false).unwrap().is_none());
        let wrong = journal(&paths, JournalStage::RolledBack, 2, Some(2));
        let proof = receipt_for_retry(Some(&wrong), None, Some(&legacy), false);
        assert!(choose(&paths, wrong, proof, false).is_err());
        assert!(choose(&paths, old.clone(), None, false).is_err());
        assert!(receipt_for_retry(Some(&old), None, Some(&legacy), true).is_none());
        let complete = journal(&paths, JournalStage::Complete, 2, Some(1));
        assert!(receipt_for_retry(Some(&complete), None, Some(&legacy), false).is_none());
    }

    #[test]
    fn completed_matching_predecessor_allows_a_new_attempt_not_resume() {
        let directory = Fixture::new();
        let paths = directory.paths();
        fs::create_dir(&paths.root).unwrap();
        let old = journal(&paths, JournalStage::Complete, 1, None);
        let receipt = receipt(&paths);
        assert!(choose(&paths, old.clone(), Some(&receipt), false)
            .unwrap()
            .is_none());
        assert!(choose(&paths, old, Some(&receipt), true).is_err());
    }

    #[test]
    fn never_accepts_mismatched_receipt_or_recovery_paths() {
        let directory = Fixture::new();
        let paths = directory.paths();
        fs::create_dir(&paths.root).unwrap();
        let old = journal(&paths, JournalStage::Complete, 1, None);
        let receipt = receipt(&paths);
        for bad in [
            None,
            Some(InstallReceipt {
                version: version(2),
                ..receipt.clone()
            }),
            Some(InstallReceipt {
                version: Version::parse("1.0.0+other-build").unwrap(),
                ..receipt.clone()
            }),
            Some(InstallReceipt {
                scope: "per-machine".into(),
                ..receipt.clone()
            }),
            Some(InstallReceipt {
                app_id: "wrong".into(),
                ..receipt.clone()
            }),
            Some(InstallReceipt {
                schema_version: 9,
                ..receipt.clone()
            }),
            Some(InstallReceipt {
                install_root: directory.0.join("wrong"),
                ..receipt.clone()
            }),
        ] {
            assert!(choose(&paths, old.clone(), bad.as_ref(), false)
                .unwrap_err()
                .to_string()
                .contains("do not agree"));
        }
        let wrong = InstallJournal {
            staging_root: directory.0.join("wrong"),
            ..old
        };
        assert!(choose(&paths, wrong, Some(&receipt), false)
            .unwrap_err()
            .to_string()
            .contains("recovery paths"));
    }

    #[test]
    fn active_requires_same_version_resume_and_failed_recovery_blocks() {
        let directory = Fixture::new();
        let paths = directory.paths();
        let active = journal(&paths, JournalStage::Integrating, 2, Some(1));
        assert!(choose(&paths, active.clone(), None, false)
            .unwrap_err()
            .to_string()
            .contains("interrupted"));
        assert!(choose(&paths, active, None, true).unwrap().is_some());
        let old = journal(&paths, JournalStage::Integrating, 1, None);
        assert!(choose(&paths, old, None, true)
            .unwrap_err()
            .to_string()
            .contains("different package or version"));
        let failed = journal(&paths, JournalStage::Failed, 2, Some(1));
        assert!(choose(&paths, failed, None, true)
            .unwrap_err()
            .to_string()
            .contains("recovery problem"));
    }

    #[test]
    fn rolled_back_requires_actual_predecessor_or_empty_fresh_install() {
        let directory = Fixture::new();
        let paths = directory.paths();
        let fresh = journal(&paths, JournalStage::RolledBack, 2, None);
        assert!(choose(&paths, fresh.clone(), None, false)
            .unwrap()
            .is_none());
        fs::create_dir(&paths.root).unwrap();
        assert!(choose(&paths, fresh, None, false).is_err());
        let restored = journal(&paths, JournalStage::RolledBack, 2, Some(1));
        assert!(choose(&paths, restored.clone(), None, false).is_err());
        assert!(choose(&paths, restored, Some(&receipt(&paths)), false)
            .unwrap()
            .is_none());
    }
}

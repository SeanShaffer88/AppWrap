//! Transactional generated-installer runtime.
//!
//! Every host mutation is journaled. Payload and embedded signatures are
//! verified before extraction, system integration is snapshotted before change,
//! and failures restore the previous installation instead of leaving a partial
//! application registered in Windows.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use appwrap_core::archive::{asset_archive_path, payload_archive_path, ArchiveReader, OverlayInfo};
use appwrap_core::crypto::{hardware_key, parse_public_key};
use appwrap_core::health::{HealthLevel, HealthMonitor};
use appwrap_core::journal::{InstallJournal, InstallReceipt, JournalStage};
use appwrap_core::manifest::{
    ActionPhase, ActionRunAs, CustomAction, CustomActionKind, EnvironmentOperation, FinishAction,
    InstallScope, PackageManifest, RollbackAction, ShortcutDefinition,
};
use appwrap_core::paths::InstallPaths;
use appwrap_core::planner::{create_plan, InstallPlan};
use appwrap_core::preview::preview;
use appwrap_core::profiler::Profiler;
use appwrap_core::telemetry::TelemetryStore;
use appwrap_core::update::{check_local_feed, scan_local_feed, UpdateCheckResult};
use appwrap_core::{error::IoContext, Error, Result, Version};

use crate::migration;
use crate::model::{
    EventSink, InstallEvent, InstallRequest, InstallSummary, LoadedInstaller, RuntimeContext,
    DRY_RUN_BANNER,
};
use crate::platform;
use crate::policy;
use crate::sink::{from_mode, write_json_atomic, ExecutionMode, InstallerExecutor, ProcessOutcome};
use crate::transaction::{self, IntegrationSnapshot};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UninstallSummary {
    pub app_id: String,
    pub version: Version,
    pub install_root: PathBuf,
    pub removed_files: usize,
    /// True when the uninstall was dry-run: `planned_actions` lists what
    /// would have been removed and nothing on the host was changed.
    #[serde(default)]
    pub is_dry_run: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planned_actions: Vec<crate::model::PlannedAction>,
    /// Intentional retained user/recovery data, including a running uninstaller.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained_state: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleanup_warnings: Vec<String>,
}

pub fn load_installer(
    path: impl AsRef<Path>,
    trusted_keys: &[[u8; 32]],
) -> Result<LoadedInstaller> {
    load_installer_with_reader(path, trusted_keys).map(|(loaded, _reader)| loaded)
}

/// Loads the verified installer and keeps its archive reader open so UI startup
/// can read branding assets without hashing and reopening the same overlay.
pub fn load_installer_with_reader(
    path: impl AsRef<Path>,
    trusted_keys: &[[u8; 32]],
) -> Result<(LoadedInstaller, ArchiveReader)> {
    let path = path.as_ref();
    let overlay = read_overlay(path)?;
    let reader = ArchiveReader::open_overlay(path, &overlay)?;
    let manifest = reader.manifest().clone();
    let mut keys = trusted_keys.to_vec();
    for key in &manifest.security.trusted_public_keys {
        keys.push(parse_public_key(key)?.to_bytes());
    }
    let trusted = overlay.verify_signature(&keys)?;
    Ok((
        LoadedInstaller {
            path: path.to_path_buf(),
            manifest,
            trusted,
            key_id: overlay.key_id,
            public_key: hex::encode(overlay.public_key.to_bytes()),
        },
        reader,
    ))
}

pub fn install(request: InstallRequest, sink: &dyn EventSink) -> Result<InstallSummary> {
    let mut profiler = Profiler::default();
    profiler.start();
    validate_request(&request)?;
    let mode = ExecutionMode::for_request(request.simulate);
    let dry_run = mode.is_dry_run();
    let executor = from_mode(mode);
    executor.set_step("verify");
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: "Verifying installer signature and archive".into(),
    });
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    let loaded = profiler.measure("verify", 1, || {
        load_installer(&request.installer, &request.trusted_keys)
    })?;
    sink.emit(InstallEvent::Trust {
        trusted: loaded.trusted,
        key_id: loaded.key_id.clone(),
        public_key: loaded.public_key.clone(),
    });
    if loaded.manifest.security.require_payload_signature
        && !loaded.trusted
        && !request.allow_untrusted
    {
        return Err(Error::Validation(if request.silent {
            "silent installation refuses an untrusted payload signer".into()
        } else {
            "the payload signer is not pinned; verify the publisher key and explicitly allow this signer".into()
        }));
    }
    if loaded.manifest.package.license.require_acceptance && !request.license_accepted && !dry_run {
        return Err(Error::Validation(
            "this package requires license acceptance; pass --accept-license or confirm in the installer UI".into(),
        ));
    }
    let overlay = read_overlay(&request.installer)?;
    let reader = ArchiveReader::open_overlay(&request.installer, &overlay)?;
    let cipher = match &loaded.manifest.security.hardware_binding {
        Some(binding) => Some(hardware_key(
            binding,
            &platform::hardware_id()?,
            request.hardware_secret.as_deref(),
        )?),
        None => None,
    };
    profiler.measure_bytes(
        "verify_archive",
        std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1),
        fs::metadata(&request.installer)
            .context(&request.installer)?
            .len(),
        || reader.verify(cipher.as_ref(), None),
    )?;

    let scope = request
        .scope
        .unwrap_or(loaded.manifest.install.default_scope);
    let mut request = request;
    request.scope = Some(scope);

    // --- Same-app CrimsonInstall adoption (explicit and verified) ----------
    // A package that declares [migration.crimson_install] may be the same
    // application as an existing CrimsonInstall installation. In that case
    // the existing folder is adopted in place (scope, custom location,
    // data, associations and shortcuts are kept) instead of installing a
    // duplicate copy elsewhere. Nothing about the unknown-folder receipt
    // check is relaxed: rejected or absent candidates change nothing here.
    let mut migration_adoption: Option<migration::CrimsonInstallCandidate> = None;
    if let Some(declaration) = &loaded.manifest.migration.crimson_install {
        if dry_run {
            sink.emit(InstallEvent::Log {
                level: "info".into(),
                message: format!(
                    "This package can adopt an existing CrimsonInstall installation of '{}'. Adoption is detected during a live install; a dry-run cannot read the live registry or files.",
                    declaration.program_name
                ),
            });
        } else {
            match migration::probe_crimson_install(executor.as_ref(), declaration) {
                migration::CrimsonInstallProbe::NotFound => {}
                migration::CrimsonInstallProbe::Present(candidate) => {
                    if let Some(requested) = &request.install_root {
                        if platform::normalize_image_path(requested)
                            != platform::normalize_image_path(&candidate.install_dir)
                        {
                            return Err(Error::Validation(format!(
                                "this machine already has a CrimsonInstall installation of {} at {}. Re-run with --install-root {} to adopt it, or uninstall it first.",
                                declaration.program_name,
                                candidate.install_dir.display(),
                                candidate.install_dir.display()
                            )));
                        }
                    }
                    let install_dir = candidate.install_dir.display().to_string();
                    request.install_root = Some(candidate.install_dir.clone());
                    // Adoption upgrades the existing copy in place.
                    request.update = true;
                    let preview = candidate.preview();
                    sink.emit(InstallEvent::Log {
                        level: "warning".into(),
                        message: format!(
                            "Adopting the existing CrimsonInstall installation of {} at {install_dir} — it will be upgraded in place; nothing is copied to a new location.",
                            declaration.program_name
                        ),
                    });
                    for item in &preview.keeps {
                        sink.emit(InstallEvent::Log {
                            level: "info".into(),
                            message: format!("  keeps: {item}"),
                        });
                    }
                    for item in &preview.removes {
                        sink.emit(InstallEvent::Log {
                            level: "info".into(),
                            message: format!("  removes: {item}"),
                        });
                    }
                    sink.emit(InstallEvent::Log {
                        level: "info".into(),
                        message: format!("  rollback: {}", preview.rollback),
                    });
                    migration_adoption = Some(*candidate);
                }
                migration::CrimsonInstallProbe::Rejected { reasons } => {
                    sink.emit(InstallEvent::Log {
                        level: "warning".into(),
                        message: format!(
                            "A CrimsonInstall installation of '{}' was found but could not be verified; it will NOT be adopted or overwritten:\n- {}",
                            declaration.program_name,
                            reasons.join("\n- ")
                        ),
                    });
                }
            }
        }
    }

    request.install_root = Some(
        request
            .install_root
            .clone()
            .or_else(|| {
                appwrap_core::paths::default_install_root(
                    scope,
                    &loaded.manifest.package.id,
                    &loaded.manifest.package.version,
                )
                .ok()
            })
            .ok_or_else(|| Error::message("the default installation directory is unavailable"))?,
    );
    let elevated = platform::is_elevated();
    if scope == InstallScope::PerMachine && !elevated {
        return Err(Error::ElevationRequired);
    }
    let mut runtime_context = runtime_context()?;
    runtime_context.evaluation.per_machine = scope == InstallScope::PerMachine;
    let plan = create_plan(
        &loaded.manifest,
        &runtime_context.evaluation,
        request.components.as_ref(),
    )?;
    let paths = InstallPaths::resolve(
        scope,
        &loaded.manifest.package.id,
        request.install_root.as_deref(),
        &loaded.manifest.package.version,
    )?;
    validate_install_root(&paths.root, &loaded.manifest)?;
    request.install_root = Some(paths.root.clone());
    let _mutex = platform::acquire_instance_mutex(
        &loaded.manifest.package.id,
        scope == InstallScope::PerMachine,
    )?;
    let mut health = HealthMonitor::default();
    health.start();
    let existing_journal = InstallJournal::load(paths.journal())?
        .filter(|journal| !terminal_journal_matches(journal, &loaded.manifest.package.id, &paths));
    let mut journal = match existing_journal {
        Some(journal) => {
            if !request.resume {
                return Err(Error::Validation("an interrupted installation exists; choose Resume or roll back before installing again".into()));
            }
            if journal.app_id != loaded.manifest.package.id
                || journal.version != loaded.manifest.package.version
            {
                return Err(Error::Validation(
                    "the interrupted installation belongs to a different package or version".into(),
                ));
            }
            journal
        }
        None => {
            if request.resume {
                return Err(Error::Validation(
                    "no interrupted installation was found".into(),
                ));
            }
            InstallJournal::new(
                &loaded.manifest.package.id,
                loaded.manifest.package.version.clone(),
                policy::load_validated_receipt(
                    &paths.receipt(),
                    &loaded.manifest.package.id,
                    None,
                )?
                .map(|receipt| receipt.version),
                paths.root.clone(),
                paths.staging.clone(),
                paths.state.join("integration-before.json"),
            )
        }
    };
    if journal.install_root != paths.root
        || journal.staging_root != paths.staging
        || journal.registry_backup != paths.state.join("integration-before.json")
    {
        return Err(Error::Validation(
            "the interrupted journal points to different recovery paths".into(),
        ));
    }
    if request.resume {
        transaction::validate_no_links(&journal.registry_backup)?;
    }
    let resumed_snapshot = if request.resume && journal.registry_backup.exists() {
        Some(IntegrationSnapshot::load(&journal.registry_backup)?)
    } else {
        if request.resume
            && !matches!(
                journal.stage,
                JournalStage::Prepared | JournalStage::Extracting
            )
        {
            return Err(Error::Validation("the original integration snapshot is missing; recovery must be completed before resuming".into()));
        }
        None
    };
    let previous_receipt = if let Some(snapshot) = &resumed_snapshot {
        if snapshot.arp.as_ref().map(|receipt| &receipt.version)
            != journal.previous_version.as_ref()
            || snapshot.arp.as_ref().is_some_and(|receipt| {
                receipt.app_id != journal.app_id || receipt.install_root != paths.root
            })
        {
            return Err(Error::Validation(
                "the original integration snapshot does not match the interrupted installation"
                    .into(),
            ));
        }
        snapshot.arp.clone()
    } else {
        match &migration_adoption {
            // A verified CrimsonInstall installation is the "previous
            // installation" to upgrade: the folder is backed up before any
            // payload is written, exactly like an AppWrap-to-AppWrap upgrade.
            Some(candidate) => Some(candidate.previous_receipt(&loaded.manifest.package.id)),
            None => {
                policy::load_validated_receipt(&paths.receipt(), &loaded.manifest.package.id, None)?
            }
        }
    };
    let root_existed = if request.resume {
        journal.previous_version.is_some()
    } else {
        paths.root.exists()
    };
    let mut root_backup = None;
    if request.resume && journal.previous_version.is_some() {
        let backup = paths.version_backup(
            journal
                .previous_version
                .as_ref()
                .expect("checked previous version"),
        );
        if let Some(recorded) = journal
            .recovery
            .as_ref()
            .and_then(|recovery| recovery.backup_path.as_ref())
        {
            if recorded != &backup {
                return Err(Error::Validation(
                    "the recovery backup does not match the journal's previous version".into(),
                ));
            }
        }
        transaction::validate_no_links(&backup)?;
        if !backup.is_dir() || resumed_snapshot.is_none() {
            return Err(Error::Validation("the original installation backup or integration snapshot is unavailable; refusing to replace it with the interrupted installation".into()));
        }
        root_backup = Some(backup);
        stop_for_update(executor.as_ref(), &loaded.manifest, &paths.root)?;
    } else if root_existed {
        let receipt = previous_receipt.as_ref().ok_or_else(|| {
            Error::Validation(
                "the installation folder has no AppWrap receipt; refusing to overwrite it".into(),
            )
        })?;
        if receipt.install_root != paths.root {
            return Err(Error::Validation(
                "the existing receipt points to a different installation folder".into(),
            ));
        }
        if !request.update && receipt.version == loaded.manifest.package.version {
            return Err(Error::Validation(
                "this version is already installed; use update mode or uninstall it first".into(),
            ));
        }
        // Eligibility is established before a new Prepared journal is written.
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;
        stop_for_update(executor.as_ref(), &loaded.manifest, &paths.root)?;
        let backup = paths.version_backup(&receipt.version);
        if backup.exists() {
            executor.remove_dir_all(&backup)?;
        }
        profiler.measure("backup", 1, || executor.copy_tree(&paths.root, &backup))?;
        root_backup = Some(backup);
    }
    if !root_existed && !request.resume {
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;
    }

    executor.set_step("extract");
    sink.emit(InstallEvent::StepStarted {
        step: "extract".into(),
        label: "Extracting payload".into(),
    });
    let extraction_result = extract_payload(
        executor.as_ref(),
        &plan,
        &paths,
        &reader,
        cipher.as_ref(),
        &mut health,
        sink,
    );
    if extraction_result.is_ok() {
        sink.emit(InstallEvent::StepCompleted {
            step: "extract".into(),
        });
    }
    if let Err(error) = extraction_result {
        // A new run has only staged files. A resumed run may already have a
        // partial root, so restore its original snapshot and backup instead.
        return Err(
            match rollback_after_failure(
                &paths,
                root_existed,
                root_backup.as_deref(),
                &mut journal,
                resumed_snapshot.as_ref(),
                request.resume,
                Vec::new(),
                sink,
                executor.as_ref(),
            ) {
                Ok(()) => error,
                Err(recovery) => {
                    Error::message(format!("{error}; recovery incomplete: {recovery}"))
                }
            },
        );
    }
    journal.stage = JournalStage::Integrating;
    write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;

    let shortcuts = selected_shortcuts(
        &loaded.manifest,
        &runtime_context.evaluation,
        &request.shortcuts,
    );
    executor.set_step("integration");
    // Snapshot the Windows integrations before any of them are touched.
    // Capture/save failures happen before the install root is modified, so
    // roll back with restore_files = false instead of propagating past the
    // recovery path entirely.
    let snapshot_result = if let Some(snapshot) = resumed_snapshot {
        Ok(snapshot)
    } else {
        IntegrationSnapshot::capture(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            &paths.root,
            scope,
            &shortcuts,
            &paths.state.join("ShortcutBackup"),
            previous_receipt.clone(),
        )
        .and_then(|snapshot| {
            snapshot.save(
                executor.as_ref(),
                &paths.state.join("integration-before.json"),
            )?;
            if let Some(backup) = &root_backup {
                snapshot.save(executor.as_ref(), &backup.join("integration.json"))?;
            }
            Ok(snapshot)
        })
    };
    let snapshot = match snapshot_result {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let recovery = rollback_after_failure(
                &paths,
                root_existed,
                root_backup.as_deref(),
                &mut journal,
                None,
                false,
                Vec::new(),
                sink,
                executor.as_ref(),
            );
            return Err(match recovery {
                Ok(()) => error,
                Err(recovery) => {
                    Error::message(format!("{error}; recovery incomplete: {recovery}"))
                }
            });
        }
    };

    let mut completed_actions = Vec::new();
    let result = (|| -> Result<InstallSummary> {
        let installed = install_files(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            &paths,
            &runtime_context.evaluation,
            sink,
        )?;
        sink.emit(InstallEvent::Progress {
            stage: "integrating".into(),
            completed: installed.1,
            total: installed.1,
        });
        sink.emit(InstallEvent::StepStarted {
            step: "integration".into(),
            label: "Applying integrations".into(),
        });
        apply_integrations(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            &paths.root,
            scope,
            &runtime_context.evaluation,
            &shortcuts,
            sink,
        )?;
        sink.emit(InstallEvent::StepCompleted {
            step: "integration".into(),
        });
        journal.stage = JournalStage::Actions;
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;
        sink.emit(InstallEvent::StepStarted {
            step: "actions".into(),
            label: "Running custom actions".into(),
        });
        completed_actions.extend(run_actions(
            executor.as_ref(),
            &loaded.manifest,
            &plan,
            &paths.staging,
            ActionPhase::Install,
            &request,
            sink,
        )?);
        sink.emit(InstallEvent::StepCompleted {
            step: "actions".into(),
        });
        executor.set_step("receipt");
        let receipt = InstallReceipt {
            schema_version: 1,
            app_id: loaded.manifest.package.id.clone(),
            name: loaded.manifest.package.name.clone(),
            version: loaded.manifest.package.version.clone(),
            publisher: loaded.manifest.package.publisher.clone(),
            install_root: paths.root.clone(),
            scope: scope.label().into(),
            installed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            uninstaller: ensure_uninstaller(executor.as_ref(), &paths.state, &loaded)?,
            estimated_size: installed.1,
            component_ids: plan.components.iter().cloned().collect(),
            previous_version: previous_receipt
                .as_ref()
                .map(|receipt| receipt.version.clone()),
            rollback_available: root_backup.is_some(),
            license_accepted: request.license_accepted
                || !loaded.manifest.package.license.require_acceptance,
        };
        executor.register_arp(&receipt)?;
        write_json_atomic(executor.as_ref(), &paths.receipt(), &receipt)?;
        // The AppWrap entry is now registered and the receipt written. Only
        // now may the superseded CrimsonInstall entry be retired and the
        // stale Uninstall.exe be renamed aside. A failure
        // here rolls the whole adoption back to the pre-migration backup;
        // the old copy and its uninstaller stay usable.
        if let Some(candidate) = &migration_adoption {
            migration::finalize_adoption(executor.as_ref(), candidate, &paths.state, sink)?;
        }
        journal.stage = JournalStage::Complete;
        journal.profile_path = Some(paths.state.join("profile.json"));
        write_json_atomic(executor.as_ref(), &paths.journal(), &journal)?;
        sink.emit(InstallEvent::StepCompleted {
            step: "receipt".into(),
        });
        if request.launch && !request.no_launch && loaded.manifest.install.launch_after_install {
            if let Some(executable) = &loaded.manifest.package.main_executable {
                executor.launch_application(
                    &paths.root,
                    executable,
                    &request.passthrough_arguments,
                    &loaded.manifest.package.version,
                    runtime_context.evaluation.architecture,
                )?;
            }
        }
        if !dry_run {
            let telemetry = TelemetryStore::new(&paths.logs, &loaded.manifest.telemetry)?;
            telemetry.record(
                "install_complete",
                &[
                    "app_version",
                    "installer_version",
                    "os_version",
                    "architecture",
                    "scope",
                    "duration_ms",
                    "result",
                    "component_count",
                ],
            )?;
        }
        let health_snapshot = health.snapshot(installed.1, installed.1, installed.0, installed.0);
        sink.emit(InstallEvent::Health {
            snapshot: health_snapshot.clone(),
        });
        let summary = InstallSummary {
            app_id: loaded.manifest.package.id.clone(),
            name: loaded.manifest.package.name.clone(),
            version: loaded.manifest.package.version.clone(),
            previous_version: previous_receipt
                .as_ref()
                .map(|receipt| receipt.version.clone()),
            install_root: paths.root.clone(),
            scope,
            components: plan.components.clone(),
            installed_files: installed.0,
            installed_bytes: installed.1,
            simulated: dry_run,
            is_dry_run: dry_run,
            planned_actions: executor.planned_actions(),
            resumed: request.resume,
            profile: profiler.finish(0),
            preview: if dry_run {
                preview(&loaded.manifest, &plan, &paths.root).ok()
            } else {
                None
            },
            health: health_snapshot,
        };
        sink.emit(InstallEvent::Complete {
            summary: summary.clone(),
        });
        Ok(summary)
    })();

    if let Err(error) = result {
        let mut rollback_failures = Vec::new();
        for action in completed_actions.iter().rev() {
            if let Some(rollback) = &action.rollback {
                if let Err(recovery) = execute_rollback(
                    executor.as_ref(),
                    &loaded.manifest,
                    action,
                    rollback,
                    &paths.staging,
                    &request,
                ) {
                    rollback_failures
                        .push(format!("rollback action '{}': {recovery}", action.name));
                }
            }
        }
        rollback_after_failure(
            &paths,
            root_existed,
            root_backup.as_deref(),
            &mut journal,
            Some(&snapshot),
            true,
            rollback_failures,
            sink,
            executor.as_ref(),
        )
        .map_err(|recovery| Error::message(format!("{error}; recovery incomplete: {recovery}")))?;
        return Err(error);
    }

    Ok(result.expect("checked result"))
}

fn extract_payload(
    executor: &dyn InstallerExecutor,
    plan: &InstallPlan,
    paths: &InstallPaths,
    reader: &ArchiveReader,
    cipher: Option<&appwrap_core::archive::ArchiveCipher>,
    health: &mut HealthMonitor,
    sink: &dyn EventSink,
) -> Result<Vec<PathBuf>> {
    executor.remove_dir_all(&paths.staging)?;
    executor.ensure_dir(&paths.staging)?;
    let selected: BTreeSet<String> = plan
        .files
        .iter()
        .map(|file| payload_archive_path(&file.destination))
        .collect::<Result<_>>()?;
    let callback = |done: u64, total: u64| {
        let stage = if done < total {
            "extracting"
        } else {
            "extracted"
        };
        sink.emit(InstallEvent::Progress {
            stage: stage.into(),
            completed: done,
            total,
        });
    };
    // Both backends report through the same callback, so the progress UI
    // animates identically for live installs and dry-runs.
    let extracted =
        executor.extract_archive(&paths.staging, reader, cipher, &selected, &callback)?;
    health.record(
        HealthLevel::Good,
        "extract",
        format!("Extracted {} files", extracted.len()),
    );
    Ok(extracted)
}

fn install_files(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    plan: &InstallPlan,
    paths: &InstallPaths,
    context: &appwrap_core::EvaluationContext,
    sink: &dyn EventSink,
) -> Result<(usize, u64)> {
    executor.set_step("files");
    sink.emit(InstallEvent::StepStarted {
        step: "files".into(),
        label: "Installing files".into(),
    });
    let dry_run = executor.mode().is_dry_run();
    let mut count = 0usize;
    let mut bytes = 0u64;
    for file in &plan.files {
        if !manifest.file_is_selected(file, &plan.components, context) {
            continue;
        }
        let archive_path = payload_archive_path(&file.destination)?;
        let staged = appwrap_core::archive::safe_join(&paths.staging, &archive_path)?;
        let destination = destination_root(&paths.root, &file.destination)?;
        executor.ensure_dir(&destination)?;
        let relative = relative_destination(&file.destination)?;
        let target = appwrap_core::archive::safe_join(&destination, &relative)?;
        executor.copy_file(&staged, &target)?;
        if dry_run {
            sink.emit(InstallEvent::ItemSimulated {
                step: "files".into(),
                operation: "copy_file".into(),
                target: target.to_string_lossy().into_owned(),
                bytes: file.size,
            });
        }
        count += 1;
        bytes += file.size.unwrap_or(0);
    }
    sink.emit(InstallEvent::StepCompleted {
        step: "files".into(),
    });
    Ok((count, bytes))
}

fn destination_root(install_root: &Path, destination: &str) -> Result<PathBuf> {
    let normalized = destination.replace('\\', "/");
    if normalized.starts_with("{app}") {
        return Ok(install_root.to_path_buf());
    }
    if normalized.starts_with("{localappdata}") {
        return appwrap_core::paths::local_app_data();
    }
    if normalized.starts_with("{programdata}") {
        return appwrap_core::paths::program_data();
    }
    if normalized.starts_with("{programfiles}") {
        return appwrap_core::paths::program_files();
    }
    Ok(install_root.to_path_buf())
}

fn relative_destination(destination: &str) -> Result<String> {
    let normalized = destination.replace('\\', "/");
    for token in ["{app}", "{localappdata}", "{programdata}", "{programfiles}"] {
        if normalized == token {
            return Err(Error::Validation(
                "a file destination cannot be only a root token".into(),
            ));
        }
        if let Some(rest) = normalized.strip_prefix(token) {
            let rest = rest.trim_start_matches('/');
            appwrap_core::archive::validate_archive_path(rest)?;
            return Ok(rest.to_owned());
        }
    }
    appwrap_core::archive::validate_archive_path(&normalized)?;
    Ok(normalized)
}

fn apply_integrations(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    plan: &InstallPlan,
    root: &Path,
    scope: InstallScope,
    context: &appwrap_core::EvaluationContext,
    shortcuts: &[ShortcutDefinition],
    sink: &dyn EventSink,
) -> Result<()> {
    for entry in manifest.registry.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        executor.write_registry(entry.hive, &entry.path, &entry.name, &entry.value)?;
    }
    for entry in manifest.environment.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        if entry.scope == appwrap_core::manifest::EnvironmentScope::Machine
            && !platform::is_elevated()
        {
            return Err(Error::ElevationRequired);
        }
        executor.apply_environment(&entry.name, &entry.value, entry.scope, entry.operation)?;
    }
    for association in manifest.associations.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        executor.apply_association(
            root,
            association,
            &manifest.package.version,
            context.architecture,
        )?;
    }
    for service in manifest.services.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        if !platform::is_elevated() {
            return Err(Error::ElevationRequired);
        }
        executor.apply_service(
            root,
            service,
            &manifest.package.version,
            context.architecture,
        )?;
    }
    for rule in manifest.firewall.iter().filter(|entry| {
        entry.condition.evaluate(context)
            && entry
                .component
                .as_ref()
                .map(|id| plan.components.contains(id))
                .unwrap_or(true)
    }) {
        if !platform::is_elevated() {
            return Err(Error::ElevationRequired);
        }
        executor.apply_firewall(root, rule, &manifest.package.version, context.architecture)?;
    }
    for shortcut in shortcuts {
        executor.create_shortcut(
            root,
            shortcut,
            scope,
            &manifest.package.version,
            context.architecture,
        )?;
    }
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: if executor.mode().is_dry_run() {
            "Simulated Windows integration — no changes applied".into()
        } else {
            "Windows integration applied".into()
        },
    });
    Ok(())
}

fn selected_shortcuts(
    manifest: &PackageManifest,
    context: &appwrap_core::EvaluationContext,
    choices: &BTreeMap<String, bool>,
) -> Vec<ShortcutDefinition> {
    manifest
        .install
        .shortcuts
        .iter()
        .filter(|shortcut| shortcut.condition.evaluate(context))
        .filter(|shortcut| {
            choices
                .get(&shortcut.name)
                .copied()
                .unwrap_or(shortcut.default_enabled)
        })
        .cloned()
        .collect()
}

fn run_actions(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    plan: &InstallPlan,
    staging: &Path,
    phase: ActionPhase,
    request: &InstallRequest,
    sink: &dyn EventSink,
) -> Result<Vec<CustomAction>> {
    let mut completed = Vec::new();
    for action in &plan.actions {
        if !matches!(action.phase, ActionPhase::Both) && action.phase != phase {
            continue;
        }
        if action.require_approval && !request.approved_actions.contains(&action.id) {
            if request.silent {
                return Err(Error::Validation(format!(
                    "silent install requires approval for action '{}'",
                    action.id
                )));
            }
            return Err(Error::Validation(format!(
                "action '{}' requires explicit approval",
                action.id
            )));
        }
        if action.run_as != ActionRunAs::Invoker && !platform::is_elevated() {
            return Err(Error::ElevationRequired);
        }
        if action.run_as == ActionRunAs::System {
            return Err(Error::Validation("SYSTEM actions must run from a managed deployment service; the interactive installer refuses impersonation".into()));
        }
        if executor.mode().is_dry_run() {
            sink.emit(InstallEvent::ItemSimulated {
                step: "actions".into(),
                operation: "run_action".into(),
                target: action.name.clone(),
                bytes: None,
            });
        }
        sink.emit(InstallEvent::Log {
            level: "info".into(),
            message: format!("Running action '{}'", action.name),
        });
        execute_action(executor, manifest, action, staging, request, false)?;
        completed.push(action.clone());
    }
    Ok(completed)
}

fn execute_action(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    action: &CustomAction,
    staging: &Path,
    request: &InstallRequest,
    rollback: bool,
) -> Result<()> {
    let timeout = Duration::from_secs(action.timeout_seconds.max(1));
    match &action.kind {
        CustomActionKind::PowerShell { script, arguments } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(script)?)?;
            let result = executor.run_powershell(&path, arguments, timeout)?;
            ensure_success(&result, &action.name)?;
        }
        CustomActionKind::Executable {
            path,
            arguments,
            working_dir,
        } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(path)?)?;
            let directory = match working_dir {
                Some(directory) => {
                    appwrap_core::archive::safe_join(staging, &asset_archive_path(directory)?)?
                }
                None => path.parent().unwrap_or(staging).to_path_buf(),
            };
            let result = executor.run_process(&path, arguments, &directory, timeout)?;
            ensure_success(&result, &action.name)?;
        }
        CustomActionKind::Plugin {
            plugin,
            action: plugin_action,
            arguments,
        } => {
            let definition = manifest
                .plugins
                .iter()
                .find(|definition| definition.id == *plugin)
                .ok_or_else(|| Error::Validation(format!("unknown plugin '{plugin}'")))?;
            let path =
                appwrap_core::archive::safe_join(staging, &asset_archive_path(&definition.path)?)?;
            let plugin_request = appwrap_core::plugin::PluginRequest {
                action: plugin_action.clone(),
                install_root: request
                    .install_root
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                version: manifest.package.version.to_string(),
                scope: request
                    .scope
                    .map(|scope| scope.label().into())
                    .unwrap_or_else(|| manifest.install.default_scope.label().into()),
                arguments: arguments.clone(),
                approvals: request
                    .approved_actions
                    .iter()
                    .map(|id| (id.clone(), "approved".into()))
                    .collect(),
            };
            executor.run_plugin(
                definition,
                &path,
                plugin_request,
                request.approved_plugins.contains(plugin),
            )?;
        }
        CustomActionKind::Delay { milliseconds } => {
            std::thread::sleep(Duration::from_millis(*milliseconds))
        }
    }
    if !rollback {
        let _ = action;
    }
    Ok(())
}

fn execute_rollback(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    action: &CustomAction,
    rollback: &RollbackAction,
    staging: &Path,
    request: &InstallRequest,
) -> Result<()> {
    let timeout = Duration::from_secs(action.timeout_seconds.max(1));
    match rollback {
        RollbackAction::PowerShell { script, arguments } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(script)?)?;
            let result = executor.run_powershell(&path, arguments, timeout)?;
            ensure_success(&result, &action.name)?;
        }
        RollbackAction::Executable { path, arguments } => {
            let path = appwrap_core::archive::safe_join(staging, &asset_archive_path(path)?)?;
            let result = executor.run_process(
                &path,
                arguments,
                path.parent().unwrap_or(staging),
                timeout,
            )?;
            ensure_success(&result, &action.name)?;
        }
        RollbackAction::Plugin {
            plugin,
            action: plugin_action,
            arguments,
        } => {
            let definition = manifest
                .plugins
                .iter()
                .find(|definition| definition.id == *plugin)
                .ok_or_else(|| Error::Validation(format!("unknown plugin '{plugin}'")))?;
            let path =
                appwrap_core::archive::safe_join(staging, &asset_archive_path(&definition.path)?)?;
            let plugin_request = appwrap_core::plugin::PluginRequest {
                action: plugin_action.clone(),
                install_root: request
                    .install_root
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                version: manifest.package.version.to_string(),
                scope: manifest.install.default_scope.label().into(),
                arguments: arguments.clone(),
                approvals: request
                    .approved_actions
                    .iter()
                    .map(|id| (id.clone(), "approved".into()))
                    .collect(),
            };
            executor.run_plugin(
                definition,
                &path,
                plugin_request,
                request.approved_plugins.contains(plugin),
            )?;
        }
    }
    Ok(())
}

fn ensure_success(outcome: &ProcessOutcome, action: &str) -> Result<()> {
    if outcome.success {
        return Ok(());
    }
    let (code, stdout, stderr) = (
        outcome.code,
        outcome.stdout.as_str(),
        outcome.stderr.as_str(),
    );
    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    Err(Error::message(format!(
        "action '{action}' failed ({}): {detail}",
        code.map(|c| c.to_string())
            .unwrap_or_else(|| "unknown exit".into())
    )))
}

/// Restore the previous installation after a failure. Runs every restore
/// step even if an earlier one fails, verifies the result before recording
/// success, and never destroys the backup: a partially failed recovery is
/// journaled as `Failed` with a `RecoveryRecord` instead of `RolledBack`.
///
/// `restore_files` is false when the failure happened before the install
/// root was modified (payload extraction only touches staging), so a
/// healthy previous installation is left alone rather than pointlessly
/// deleted and re-renamed.
#[allow(clippy::too_many_arguments)]
fn rollback_after_failure(
    paths: &InstallPaths,
    root_existed: bool,
    root_backup: Option<&Path>,
    journal: &mut InstallJournal,
    snapshot: Option<&IntegrationSnapshot>,
    restore_files: bool,
    mut failed_steps: Vec<String>,
    sink: &dyn EventSink,
    executor: &dyn InstallerExecutor,
) -> Result<()> {
    sink.emit(InstallEvent::Log {
        level: "warning".into(),
        message: "Installation failed; rolling back".into(),
    });
    if let Some(snapshot) = snapshot {
        if let Err(error) = snapshot.restore(executor) {
            failed_steps.push(format!("restore Windows integrations: {error}"));
        }
    }
    if restore_files {
        if root_existed {
            match root_backup {
                Some(backup) => {
                    if paths.root.exists() {
                        if let Err(error) = executor.remove_dir_all(&paths.root) {
                            failed_steps.push(format!(
                                "remove the partial install at {}: {error}",
                                paths.root.display()
                            ));
                        }
                    }
                    if !paths.root.exists() {
                        if let Err(error) = executor.rename(backup, &paths.root) {
                            failed_steps.push(format!(
                                "restore the previous installation from {}: {error}",
                                backup.display()
                            ));
                        }
                    }
                }
                None => {
                    // A previous installation existed but no backup was made.
                    // Never delete what cannot be restored.
                    failed_steps.push(format!(
                        "the previous installation at {} has no backup; it was left untouched",
                        paths.root.display()
                    ));
                }
            }
        } else if paths.root.exists() {
            if let Err(error) = executor.remove_dir_all(&paths.root) {
                failed_steps.push(format!(
                    "remove the partial install at {}: {error}",
                    paths.root.display()
                ));
            }
        }
    }
    // Staging is transient working data. A cleanup failure here does not
    // endanger the user's installation, so it is only a warning.
    if let Err(error) = executor.remove_dir_all(&paths.staging) {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: format!(
                "The staging folder at {} could not be removed: {error}",
                paths.staging.display()
            ),
        });
    }
    // Verify the restoration before recording success.
    let verified = if restore_files {
        if root_existed {
            paths.root.is_dir()
        } else {
            !paths.root.exists()
        }
    } else {
        // The install root was never modified, so it is consistent by construction.
        true
    };
    if !verified {
        failed_steps.push(format!(
            "could not verify the installation folder at {}",
            paths.root.display()
        ));
    }
    if failed_steps.is_empty() {
        journal.stage = JournalStage::RolledBack;
        journal.recovery = None;
        let _ = write_json_atomic(executor, &paths.journal(), journal);
        sink.emit(InstallEvent::Log {
            level: "info".into(),
            message: "Recovery complete: the previous installation was restored.".into(),
        });
        sink.emit(InstallEvent::Health {
            snapshot: HealthMonitor::default().snapshot(0, 0, 0, 0),
        });
        return Ok(());
    }
    // Do not trust the install root; keep the backup and say so plainly.
    journal.stage = JournalStage::Failed;
    journal.recovery = Some(appwrap_core::journal::RecoveryRecord {
        reason: "Automatic recovery after a failed installation could not restore the previous installation.".into(),
        backup_path: root_backup.map(Path::to_path_buf),
        failed_steps: failed_steps.clone(),
    });
    let _ = write_json_atomic(executor, &paths.journal(), journal);
    let backup_note = root_backup
        .map(|backup| {
            format!(
                " The previous installation backup is kept at {}.",
                backup.display()
            )
        })
        .unwrap_or_default();
    let message = format!(
        "Recovery required: {}.{backup_note} Fix the problem, then re-run the installer to resume or restore from the backup, or restore it manually. Nothing was deleted automatically.",
        failed_steps.join("; ")
    );
    sink.emit(InstallEvent::Log {
        level: "error".into(),
        message: message.clone(),
    });
    sink.emit(InstallEvent::Health {
        snapshot: HealthMonitor::default().snapshot(0, 0, 0, 0),
    });
    Err(Error::message(message))
}

pub fn uninstall(
    app_id: &str,
    scope: InstallScope,
    silent: bool,
    dry_run: bool,
    sink: &dyn EventSink,
) -> Result<UninstallSummary> {
    let mode = ExecutionMode::for_request(dry_run);
    let executor = from_mode(mode);
    executor.set_step("uninstall");
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    let installer = std::env::current_exe().map_err(|source| Error::Io {
        path: PathBuf::from("current_exe"),
        source,
    })?;
    let (loaded, reader) = load_installer_with_reader(&installer, &[])?;
    if loaded.manifest.package.id != app_id {
        return Err(Error::Validation(
            "uninstall app id does not match this installer".into(),
        ));
    }
    let paths = InstallPaths::resolve(scope, app_id, None, &loaded.manifest.package.version)?;
    let mut paths = paths;
    let receipt: InstallReceipt = policy::load_validated_receipt(
        &paths.receipt(),
        app_id,
        Some(&loaded.manifest.package.version),
    )?
    .ok_or_else(|| Error::message("installation receipt not found"))?;
    paths.root = receipt.install_root.clone();
    validate_removal_root(&paths.root)?;
    transaction::validate_no_links(&paths.root)?;
    let receipt_identity = if dry_run {
        None
    } else {
        Some(state_file_identity(&paths.receipt())?)
    };
    let journal_identity = if !dry_run {
        transaction::validate_no_links(&paths.journal())?;
        match InstallJournal::load(paths.journal())? {
            Some(journal) if terminal_journal_matches(&journal, app_id, &paths) => {
                Some(state_file_identity(&paths.journal())?)
            }
            Some(_) => {
                return Err(Error::Validation(
                    "unfinished recovery must be resolved before uninstalling".into(),
                ))
            }
            None => None,
        }
    } else {
        None
    };
    let _mutex = platform::acquire_instance_mutex(app_id, scope == InstallScope::PerMachine)?;
    if let Some(executable) = &loaded.manifest.package.main_executable {
        executor.stop_application_processes(executable, &paths.root)?;
    }
    let request = InstallRequest {
        silent,
        approved_actions: loaded
            .manifest
            .actions
            .iter()
            .map(|action| action.id.clone())
            .collect(),
        ..InstallRequest::default()
    };
    let mut context = runtime_context()?.evaluation;
    context.per_machine = scope == InstallScope::PerMachine;
    let selected = receipt.component_ids.iter().cloned().collect();
    let plan = create_plan(&loaded.manifest, &context, Some(&selected))?;
    let staging = paths.staging.clone();
    let has_uninstall_actions = loaded
        .manifest
        .actions
        .iter()
        .any(|action| matches!(action.phase, ActionPhase::Uninstall | ActionPhase::Both));
    if !dry_run && has_uninstall_actions && !staging.exists() {
        return Err(Error::message(
            "uninstall assets are unavailable; restore the original installer before uninstalling",
        ));
    }
    let _ = run_actions(
        executor.as_ref(),
        &loaded.manifest,
        &plan,
        &staging,
        ActionPhase::Uninstall,
        &request,
        sink,
    )?;
    for shortcut in &loaded.manifest.install.shortcuts {
        let path = transaction::shortcut_path(
            &paths.root,
            shortcut,
            scope,
            &loaded.manifest.package.version,
            platform::architecture(),
        )?;
        executor.remove_shortcut(&path)?;
    }
    for entry in loaded
        .manifest
        .registry
        .iter()
        .filter(|entry| entry.delete_on_uninstall)
    {
        let _ = executor.delete_registry(entry.hive, &entry.path, &entry.name);
    }
    for entry in loaded.manifest.environment.iter() {
        let _ =
            executor.apply_environment(&entry.name, "", entry.scope, EnvironmentOperation::Remove);
    }
    for association in &loaded.manifest.associations {
        let _ = executor.remove_association(association);
    }
    for service in loaded
        .manifest
        .services
        .iter()
        .filter(|service| service.delete_on_uninstall)
    {
        let _ = executor.remove_service(service);
    }
    for rule in loaded
        .manifest
        .firewall
        .iter()
        .filter(|rule| rule.delete_on_uninstall)
    {
        let _ = executor.remove_firewall(rule);
    }
    let removed_files = remove_owned_install_files(
        executor.as_ref(),
        &loaded.manifest,
        &plan,
        &context,
        &paths.root,
        &reader,
        sink,
    )?;
    executor.remove_arp(app_id, scope)?;
    let (retained_state, cleanup_warnings) = cleanup_uninstall_state(
        executor.as_ref(),
        &paths,
        &receipt,
        &reader,
        &loaded.path,
        receipt_identity.as_ref(),
        journal_identity.as_ref(),
    )?;
    for warning in &cleanup_warnings {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: warning.clone(),
        });
    }
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: if dry_run {
            "Uninstall simulation complete; no application or state files were changed.".into()
        } else if retained_state.is_empty() {
            "Uninstall complete; no state remains in this app's state directory.".into()
        } else {
            format!(
                "Application uninstalled; user/recovery state retained at {}.",
                paths.state.display()
            )
        },
    });
    Ok(UninstallSummary {
        app_id: app_id.into(),
        version: receipt.version,
        install_root: paths.root,
        removed_files,
        is_dry_run: dry_run,
        planned_actions: executor.planned_actions(),
        retained_state,
        cleanup_warnings,
    })
}

pub fn list_rollback_versions(
    app_id: &str,
    scope: InstallScope,
    current: &Version,
) -> Result<Vec<Version>> {
    let paths = InstallPaths::resolve(scope, app_id, None, current)?;
    let mut versions = Vec::new();
    if paths.rollback.exists() {
        for entry in fs::read_dir(&paths.rollback).context(&paths.rollback)? {
            let entry = entry.context(&paths.rollback)?;
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if let Ok(version) = Version::parse(&name.replace('_', "-")) {
                        if version != *current {
                            versions.push(version);
                        }
                    }
                }
            }
        }
    }
    versions.sort();
    versions.dedup();
    Ok(versions)
}

pub fn rollback_to(
    app_id: &str,
    scope: InstallScope,
    current: &Version,
    target: &Version,
    dry_run: bool,
    sink: &dyn EventSink,
) -> Result<()> {
    let executor = from_mode(ExecutionMode::for_request(dry_run));
    executor.set_step("rollback");
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    if target >= current {
        return Err(Error::Validation(
            "rollback target must be older than the installed version".into(),
        ));
    }
    let paths = InstallPaths::resolve(scope, app_id, None, current)?;
    let source = paths.version_backup(target);
    if !source.is_dir() {
        return Err(Error::message(
            "the requested rollback version is not available locally",
        ));
    }
    let mut paths = paths;
    let mut receipt: InstallReceipt =
        policy::load_validated_receipt(&paths.receipt(), app_id, Some(current))?
            .ok_or_else(|| Error::message("installation receipt not found"))?;
    paths.root = receipt.install_root.clone();
    let _mutex = platform::acquire_instance_mutex(app_id, scope == InstallScope::PerMachine)?;
    let installer = std::env::current_exe().map_err(|source| Error::Io {
        path: PathBuf::from("current_exe"),
        source,
    })?;
    let loaded = load_installer(&installer, &[])?;
    if let Some(executable) = &loaded.manifest.package.main_executable {
        executor.stop_application_processes(executable, &paths.root)?;
    }
    let failed = paths.state.join("rollback-failed");
    if failed.exists() {
        executor.remove_dir_all(&failed)?;
    }
    if paths.root.exists() {
        executor.rename(&paths.root, &failed)?;
    }
    if let Err(error) = executor.copy_tree(&source, &paths.root) {
        if paths.root.exists() {
            let _ = executor.remove_dir_all(&paths.root);
        }
        let _ = executor.rename(&failed, &paths.root);
        return Err(error);
    }
    let snapshot = IntegrationSnapshot::load(&source.join("integration.json"))?;
    snapshot.restore(executor.as_ref())?;
    receipt.version = target.clone();
    receipt.previous_version = Some(current.clone());
    receipt.rollback_available = false;
    write_json_atomic(executor.as_ref(), &paths.receipt(), &receipt)?;
    executor.register_arp(&receipt)?;
    if failed.exists() {
        let _ = executor.remove_dir_all(&failed);
    }
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: format!("Rolled back to {target}"),
    });
    Ok(())
}

pub fn check_update(
    loaded: &LoadedInstaller,
    external_keys: &[[u8; 32]],
    sink: &dyn EventSink,
) -> Result<UpdateCheckResult> {
    let feed = loaded
        .manifest
        .update
        .local_feed
        .as_ref()
        .ok_or_else(|| Error::Validation("no local update feed is configured".into()))?;
    let mut keys = external_keys.to_vec();
    keys.extend(
        loaded
            .manifest
            .security
            .trusted_public_keys
            .iter()
            .map(|key| parse_public_key(key).map(|key| key.to_bytes()))
            .collect::<Result<Vec<_>>>()?,
    );
    let result = check_local_feed(
        feed,
        &loaded.manifest.package.version,
        &loaded.manifest.update.channel,
        &keys,
    )?;
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: if result.available_version.is_some() {
            "A signed local update is available".to_owned()
        } else {
            "No newer signed local update is available".to_owned()
        },
    });
    Ok(result)
}

pub fn apply_update(
    loaded: &LoadedInstaller,
    external_keys: &[[u8; 32]],
    dry_run: bool,
    sink: &dyn EventSink,
) -> Result<InstallSummary> {
    let feed = loaded
        .manifest
        .update
        .local_feed
        .as_ref()
        .ok_or_else(|| Error::Validation("no local update feed is configured".into()))?;
    let mut keys = external_keys.to_vec();
    keys.extend(
        loaded
            .manifest
            .security
            .trusted_public_keys
            .iter()
            .map(|key| parse_public_key(key).map(|key| key.to_bytes()))
            .collect::<Result<Vec<_>>>()?,
    );
    let update = scan_local_feed(
        feed,
        &loaded.manifest.package.version,
        &loaded.manifest.update.channel,
        &keys,
    )?
    .ok_or_else(|| Error::message("no newer signed local update is available"))?;
    // Updates must land in the same scope and root the user already installed,
    // resolved from the receipt — never silently at the package default.
    let installed = policy::locate_installation(
        &loaded.manifest.package.id,
        &loaded.manifest.package.version,
    )?;
    // The license the user accepted at install time carries into updates of
    // the same package. A missing receipt (untracked install) must pass the
    // acceptance gate like any other install.
    let license_accepted = installed
        .as_ref()
        .map(|found| found.receipt.license_accepted)
        .unwrap_or(false);
    let (scope, install_root) = match installed {
        Some(found) => (found.scope, Some(found.root())),
        None => (loaded.manifest.install.default_scope, None),
    };
    install(
        InstallRequest {
            installer: update.path,
            update: true,
            scope: Some(scope),
            install_root,
            trusted_keys: keys,
            allow_untrusted: false,
            license_accepted,
            simulate: dry_run,
            ..InstallRequest::default()
        },
        sink,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_finish_action(
    loaded: &LoadedInstaller,
    root: &Path,
    index: usize,
    arguments: &[String],
    sink: &dyn EventSink,
    allow_untrusted: bool,
    dry_run: bool,
) -> Result<()> {
    let executor = from_mode(ExecutionMode::for_request(dry_run));
    executor.set_step("finish");
    if dry_run {
        sink.emit(InstallEvent::Log {
            level: "warning".into(),
            message: DRY_RUN_BANNER.into(),
        });
    }
    // Finish actions can execute package-supplied content; they demand the
    // same signer pinning as installation itself.
    policy::require_pinned_signer_loaded(loaded, allow_untrusted, "run the finish action")?;
    let action = loaded
        .manifest
        .install
        .finish
        .get(index)
        .or_else(|| loaded.manifest.finish.get(index))
        .ok_or_else(|| Error::Validation("finish action index is invalid".into()))?;
    // Resolve the installation through its receipt in both scopes instead of
    // assuming the manifest's default scope.
    let installed = policy::locate_installation(
        &loaded.manifest.package.id,
        &loaded.manifest.package.version,
    )?;
    let (scope, root, staging) = match installed {
        Some(found) => (found.scope, found.root(), found.staging()),
        None => {
            let scope = loaded.manifest.install.default_scope;
            let root = if !root.as_os_str().is_empty() {
                root.to_path_buf()
            } else {
                appwrap_core::paths::default_install_root(
                    scope,
                    &loaded.manifest.package.id,
                    &loaded.manifest.package.version,
                )?
            };
            let paths = InstallPaths::resolve(
                scope,
                &loaded.manifest.package.id,
                None,
                &loaded.manifest.package.version,
            )?;
            (scope, root, paths.staging)
        }
    };
    let root = root.as_path();
    let version = &loaded.manifest.package.version;
    let arch = platform::architecture();
    match action {
        FinishAction::Run {
            target,
            arguments: configured,
            ..
        } => {
            // Defense in depth: the manifest is validated at load time, but
            // re-validate before executing anything.
            appwrap_core::manifest::validate_finish_run_target(target, "finish run.target")?;
            executor.launch_application(
                root,
                target,
                &merge_arguments(configured, arguments),
                version,
                arch,
            )?
        }
        FinishAction::OpenUrl { url, .. } => {
            appwrap_core::manifest::validate_finish_url(url, "finish open_url.url")?;
            executor.open_url(url)?
        }
        FinishAction::OpenFolder { path, .. } => {
            appwrap_core::manifest::validate_finish_folder(path, "finish open_folder.path")?;
            let expanded = appwrap_core::paths::expand_tokens(path, root, version, arch);
            executor.open_folder(Path::new(&expanded))?
        }
        FinishAction::Rollback { .. } => {
            let versions = list_rollback_versions(&loaded.manifest.package.id, scope, version)?;
            let previous = versions
                .last()
                .ok_or_else(|| Error::message("no previous version is available for rollback"))?;
            rollback_to(
                &loaded.manifest.package.id,
                scope,
                version,
                previous,
                dry_run,
                sink,
            )?;
        }
        FinishAction::Custom { action, .. } => {
            let custom = loaded
                .manifest
                .actions
                .iter()
                .find(|candidate| candidate.id == *action)
                .ok_or_else(|| {
                    Error::Validation("finish action does not reference a custom action".into())
                })?;
            // Mirror the execution policy of the install path: uninstall-phase
            // and SYSTEM actions are refused, and elevation rules are enforced.
            // The user's explicit invocation of the finish action stands in
            // for approval of this one action.
            if custom.phase == ActionPhase::Uninstall {
                return Err(Error::Validation(
                    "finish actions cannot run uninstall-phase actions".into(),
                ));
            }
            if custom.run_as == ActionRunAs::System {
                return Err(Error::Validation(
                    "SYSTEM actions must run from a managed deployment service; the interactive installer refuses impersonation".into(),
                ));
            }
            if custom.run_as != ActionRunAs::Invoker && !platform::is_elevated() {
                return Err(Error::ElevationRequired);
            }
            if !dry_run && !staging.is_dir() {
                return Err(Error::message(
                    "the package staging directory is unavailable; restore the installer state directory before running this finish action",
                ));
            }
            let request = InstallRequest {
                install_root: Some(root.to_path_buf()),
                scope: Some(scope),
                approved_actions: [custom.id.clone()].into_iter().collect(),
                allow_untrusted,
                ..InstallRequest::default()
            };
            execute_action(
                executor.as_ref(),
                &loaded.manifest,
                custom,
                &staging,
                &request,
                false,
            )?;
        }
    }
    Ok(())
}

fn merge_arguments(configured: &[String], supplied: &[String]) -> Vec<String> {
    let mut arguments = configured.to_vec();
    arguments.extend(supplied.iter().cloned());
    arguments
}

fn runtime_context() -> Result<RuntimeContext> {
    let (theme, accent) = platform::system_appearance();
    Ok(RuntimeContext {
        evaluation: appwrap_core::EvaluationContext {
            os_version: platform::os_version(),
            architecture: platform::architecture(),
            per_machine: false,
            elevated: platform::is_elevated(),
            ..Default::default()
        },
        elevated: platform::is_elevated(),
        system_theme: theme,
        accent_color: accent,
        webview2_available: platform::webview2_available(),
    })
}

fn validate_request(request: &InstallRequest) -> Result<()> {
    if request.installer.as_os_str().is_empty() || !request.installer.is_file() {
        return Err(Error::Validation("installer path does not exist".into()));
    }
    if request.launch && request.no_launch {
        return Err(Error::Validation("launch and no-launch conflict".into()));
    }
    if request.silent && request.quiet {
        return Err(Error::Validation(
            "silent and quiet modes are mutually exclusive".into(),
        ));
    }
    Ok(())
}

fn validate_install_root(root: &Path, manifest: &PackageManifest) -> Result<()> {
    if root.as_os_str().is_empty() || root.file_name().is_none() {
        return Err(Error::Validation("install root must name a folder".into()));
    }
    if root.to_string_lossy().contains(['{', '}']) {
        return Err(Error::Validation(
            "install root contains an unresolved token".into(),
        ));
    }
    let normalized = root.to_string_lossy().to_ascii_lowercase();
    for forbidden in [
        "c:\\",
        "c:/",
        "\\windows",
        "/windows",
        "\\program files",
        "/program files",
    ] {
        if normalized == forbidden
            || normalized.ends_with(forbidden)
                && ["c:\\", "c:/", "\\windows", "/windows"].contains(&forbidden)
        {
            return Err(Error::Validation(
                "refusing to use a protected Windows folder as the install root".into(),
            ));
        }
    }
    if !manifest.install.allowed_roots.is_empty() {
        let allowed = manifest
            .install
            .allowed_roots
            .iter()
            .any(|allowed| root.starts_with(allowed));
        if !allowed {
            return Err(Error::Validation(
                "install root is outside the package's allowed roots".into(),
            ));
        }
    }
    Ok(())
}

fn validate_removal_root(root: &Path) -> Result<()> {
    if root.file_name().is_none() || root.parent().is_none() {
        return Err(Error::Validation(
            "refusing to remove a drive or relative root".into(),
        ));
    }
    let normalized = root.to_string_lossy().to_ascii_lowercase();
    if [
        "c:\\",
        "c:/",
        "\\windows",
        "/windows",
        "\\program files",
        "/program files",
        "\\users",
        "/users",
    ]
    .iter()
    .any(|forbidden| normalized == *forbidden || normalized.ends_with(forbidden))
    {
        return Err(Error::Validation(
            "refusing to remove a protected Windows folder".into(),
        ));
    }
    Ok(())
}

fn stop_for_update(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    root: &Path,
) -> Result<()> {
    if let Some(executable) = &manifest.package.main_executable {
        executor.stop_application_processes(executable, root)?;
    }
    Ok(())
}

fn ensure_uninstaller(
    executor: &dyn InstallerExecutor,
    state: &Path,
    loaded: &LoadedInstaller,
) -> Result<PathBuf> {
    let current = &loaded.path;
    let source_hash = appwrap_core::integrity::sha256_file(current)?;
    let destination = uninstaller_destination(state, &source_hash);
    if executor.mode().is_dry_run() {
        if current != &destination {
            executor.copy_file(current, &destination)?;
        }
        return Ok(destination);
    }
    transaction::validate_no_links(current)?;
    let verified = load_installer(current, &[parse_public_key(&loaded.public_key)?.to_bytes()])?;
    if !verified.trusted
        || verified.key_id != loaded.key_id
        || serde_json::to_vec(&verified.manifest)? != serde_json::to_vec(&loaded.manifest)?
    {
        return Err(Error::Integrity(
            "the verified source installer changed before uninstaller preparation".into(),
        ));
    }
    if current != &destination {
        match fs::symlink_metadata(&destination) {
            Ok(_) => {
                transaction::validate_no_links(&destination)?;
                if appwrap_core::integrity::sha256_file(&destination)? != source_hash {
                    return Err(Error::Integrity(
                        "an immutable uninstaller path contains different bytes".into(),
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                executor.copy_file(current, &destination)?
            }
            Err(error) => {
                return Err(Error::Io {
                    path: destination,
                    source: error,
                })
            }
        }
    }
    if appwrap_core::integrity::sha256_file(current)? != source_hash
        || appwrap_core::integrity::sha256_file(&destination)? != source_hash
    {
        return Err(Error::Integrity(
            "uninstaller does not match the verified source installer".into(),
        ));
    }
    Ok(destination)
}

fn uninstaller_destination(state: &Path, source_hash: &[u8; 32]) -> PathBuf {
    state
        .join("Uninstallers")
        .join(hex::encode(source_hash))
        .join("uninstall.exe")
}

type StateFileIdentity = (u64, [u8; 32]);
fn state_file_identity(path: &Path) -> Result<StateFileIdentity> {
    transaction::validate_no_links(path)?;
    let metadata = fs::symlink_metadata(path).context(path)?;
    if !metadata.is_file() {
        return Err(Error::Validation(
            "state cleanup requires a regular file".into(),
        ));
    }
    Ok((metadata.len(), appwrap_core::integrity::sha256_file(path)?))
}
fn remove_verified_state_file(
    executor: &dyn InstallerExecutor,
    path: &Path,
    expected: &StateFileIdentity,
) -> Result<()> {
    transaction::validate_no_links(path)?;
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(Error::Io {
                path: path.into(),
                source: error,
            })
        }
        Ok(_) => {}
    }
    if state_file_identity(path)? != *expected {
        return Err(Error::Integrity(format!(
            "Changed state file retained: {}",
            path.display()
        )));
    }
    executor.remove_file(path)
}

#[allow(clippy::too_many_arguments)]
fn cleanup_uninstall_state(
    executor: &dyn InstallerExecutor,
    paths: &InstallPaths,
    receipt: &InstallReceipt,
    reader: &ArchiveReader,
    running_installer: &Path,
    receipt_identity: Option<&StateFileIdentity>,
    journal_identity: Option<&StateFileIdentity>,
) -> Result<(Vec<PathBuf>, Vec<String>)> {
    if executor.mode().is_dry_run() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let mut directories = BTreeSet::new();
    let entries: BTreeMap<_, _> = reader
        .entries()
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    for (relative, entry) in entries {
        let attempt = (|| -> Result<()> {
            let target = appwrap_core::archive::safe_join(&paths.staging, relative)?;
            remove_verified_state_file(executor, &target, &(entry.full_size, entry.file_hash))?;
            for parent in target.parent().into_iter().flat_map(Path::ancestors) {
                if !parent.starts_with(&paths.staging) {
                    break;
                }
                directories.insert(parent.to_path_buf());
            }
            Ok(())
        })();
        if let Err(error) = attempt {
            failures.push(error.to_string());
        }
    }
    // Empty preimages contain no preexisting user/system data. Nonempty
    // snapshots and rollback versions remain available for explicit recovery.
    let preimage = paths.state.join("integration-before.json");
    let attempt = (|| -> Result<()> {
        transaction::validate_no_links(&preimage)?;
        match fs::symlink_metadata(&preimage) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(Error::Io {
                    path: preimage.clone(),
                    source: error,
                })
            }
            Ok(metadata) if metadata.len() > 8 * 1024 * 1024 || !metadata.is_file() => {
                return Err(Error::Validation(
                    "unexpected integration preimage retained".into(),
                ))
            }
            Ok(_) => {}
        }
        let identity = state_file_identity(&preimage)?;
        let snapshot = IntegrationSnapshot::load(&preimage)?;
        if snapshot.registry.is_empty()
            && snapshot.environment.is_empty()
            && snapshot.associations.is_empty()
            && snapshot.shortcuts.is_empty()
            && snapshot.services.is_empty()
            && snapshot.firewall.is_empty()
            && snapshot.arp.is_none()
        {
            remove_verified_state_file(executor, &preimage, &identity)?;
        } else {
            warnings.push(format!(
                "Prior user/system integration data retained: {}",
                preimage.display()
            ));
        }
        Ok(())
    })();
    if let Err(error) = attempt {
        failures.push(error.to_string());
    }
    let uninstaller = &receipt.uninstaller;
    if !uninstaller.starts_with(&paths.state)
        || uninstaller
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        failures.push("uninstaller state path is outside its owned state directory".into());
    } else if platform::normalize_image_path(uninstaller)
        == platform::normalize_image_path(running_installer)
    {
        warnings.push(format!(
            "Running uninstaller retained until a separate reviewed cleanup: {}",
            uninstaller.display()
        ));
    } else {
        match state_file_identity(running_installer)
            .and_then(|identity| remove_verified_state_file(executor, uninstaller, &identity))
        {
            Ok(()) => {}
            Err(error) => failures.push(error.to_string()),
        }
    }
    if failures.is_empty() {
        for (path, identity) in [
            (paths.receipt(), receipt_identity),
            (paths.journal(), journal_identity),
        ] {
            if let Some(identity) = identity {
                if let Err(error) = remove_verified_state_file(executor, &path, identity) {
                    failures.push(error.to_string());
                }
            }
        }
    }
    directories.extend([
        paths.staging.clone(),
        paths.state.join("ShortcutBackup"),
        paths.logs.clone(),
        paths.rollback.clone(),
        paths.state.join("Uninstallers"),
        paths.state.clone(),
    ]);
    if uninstaller.starts_with(&paths.state) {
        if let Some(parent) = uninstaller.parent() {
            directories.insert(parent.to_path_buf());
        }
    }
    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in directories {
        let attempt =
            transaction::validate_no_links(&directory).and_then(|()| {
                match fs::remove_dir(&directory) {
                    Ok(()) => Ok(()),
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                        ) =>
                    {
                        Ok(())
                    }
                    Err(error) => Err(Error::Io {
                        path: directory.clone(),
                        source: error,
                    }),
                }
            });
        if let Err(error) = attempt {
            failures.push(error.to_string());
        }
    }
    let mut retained = Vec::new();
    let listing = transaction::validate_no_links(&paths.state)
        .and_then(|()| fs::read_dir(&paths.state).context(&paths.state));
    match listing {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry) if retained.len() < 64 => retained.push(entry.path()),
                    Ok(_) => {
                        retained = vec![paths.state.clone()];
                        break;
                    }
                    Err(error) => failures.push(error.to_string()),
                }
            }
        }
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => failures.push(error.to_string()),
    }
    retained.sort();
    for path in &retained {
        warnings.push(format!(
            "Uninstall preserved state or unknown/user content: {}",
            path.display()
        ));
    }
    if !failures.is_empty() {
        return Err(Error::message(format!(
            "Application removal finished, but state cleanup is incomplete: {}. Retained state: {}",
            failures.join("; "),
            paths.state.display()
        )));
    }
    Ok((retained, warnings))
}

fn terminal_journal_matches(journal: &InstallJournal, app_id: &str, paths: &InstallPaths) -> bool {
    journal.schema_version == 1
        && journal.app_id == app_id
        && journal.install_root == paths.root
        && journal.staging_root == paths.staging
        && journal.registry_backup == paths.state.join("integration-before.json")
        && journal.recovery.is_none()
        && matches!(
            journal.stage,
            JournalStage::Complete | JournalStage::RolledBack
        )
}

#[allow(clippy::too_many_arguments)]
fn remove_owned_install_files(
    executor: &dyn InstallerExecutor,
    manifest: &PackageManifest,
    plan: &InstallPlan,
    context: &appwrap_core::EvaluationContext,
    root: &Path,
    reader: &ArchiveReader,
    sink: &dyn EventSink,
) -> Result<usize> {
    let mut count = 0usize;
    let mut directories = BTreeSet::new();
    let archive: BTreeMap<_, _> = reader
        .entries()
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    for file in &plan.files {
        if !manifest.file_is_selected(file, &plan.components, context) {
            continue;
        }
        let destination = destination_root(root, &file.destination)?;
        // External data roots are not part of uninstall's program-file scope.
        if destination != root {
            continue;
        }
        let target =
            appwrap_core::archive::safe_join(root, &relative_destination(&file.destination)?)?;
        transaction::validate_no_links(&target)?;
        let archive_path = payload_archive_path(&file.destination)?;
        let entry = archive.get(archive_path.as_str()).ok_or_else(|| {
            Error::Integrity("installed file has no matching archive entry".into())
        })?;
        if executor.mode().is_dry_run() {
            executor.remove_file(&target)?;
            continue;
        }
        let metadata = match fs::symlink_metadata(&target) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(Error::Io {
                    path: target,
                    source: error,
                })
            }
        };
        if !metadata.is_file()
            || metadata.len() != entry.full_size
            || appwrap_core::integrity::sha256_file(&target)? != entry.file_hash
        {
            sink.emit(InstallEvent::Log {
                level: "warning".into(),
                message: format!("Preserved changed installed file: {}", target.display()),
            });
            continue;
        }
        executor.remove_file(&target)?;
        count += 1;
        for directory in target.parent().into_iter().flat_map(Path::ancestors) {
            if !directory.starts_with(root) {
                break;
            }
            directories.insert(directory.to_path_buf());
        }
    }
    // Non-recursive removal cannot consume a newly created user file.
    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in directories {
        transaction::validate_no_links(&directory)?;
        match fs::remove_dir(&directory) {
            Ok(()) => {}
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    || error.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
            Err(error) => {
                return Err(Error::Io {
                    path: directory,
                    source: error,
                })
            }
        }
    }
    Ok(count)
}

fn read_overlay(path: &Path) -> Result<OverlayInfo> {
    appwrap_core::archive::read_overlay(path)
}

#[cfg(test)]
mod recovery_eligibility_tests {
    use super::*;
    fn owned_fixture_directory(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "appwrap-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        path
    }
    #[test]
    fn different_installer_versions_never_share_uninstaller_bytes() {
        let root = owned_fixture_directory("uninstaller-identities");
        let old = uninstaller_destination(&root, &appwrap_core::integrity::sha256(b"v1"));
        let new = uninstaller_destination(&root, &appwrap_core::integrity::sha256(b"v2"));
        assert_ne!(old, new);
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        fs::write(&old, b"v1").unwrap();
        fs::write(&new, b"v2").unwrap();
        // Even when v2 fails later, its preparation cannot alter v1's ARP target.
        assert_eq!(fs::read(&old).unwrap(), b"v1");
        fs::remove_file(&old).unwrap();
        fs::remove_file(&new).unwrap();
        fs::remove_dir(old.parent().unwrap()).unwrap();
        fs::remove_dir(new.parent().unwrap()).unwrap();
        fs::remove_dir(root.join("Uninstallers")).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn state_cleanup_refuses_modified_bytes_and_leaves_unknown_content() {
        let root = owned_fixture_directory("state-cleanup");
        let known = root.join("known");
        let unknown = root.join("user-data");
        fs::write(&known, b"verified").unwrap();
        fs::write(&unknown, b"user content").unwrap();
        let identity = state_file_identity(&known).unwrap();
        fs::write(&known, b"changed").unwrap();
        let executor = from_mode(ExecutionMode::for_request(false));
        assert!(remove_verified_state_file(executor.as_ref(), &known, &identity).is_err());
        assert_eq!(fs::read(&known).unwrap(), b"changed");
        assert_eq!(fs::read(&unknown).unwrap(), b"user content");
        let actual = state_file_identity(&known).unwrap();
        remove_verified_state_file(executor.as_ref(), &known, &actual).unwrap();
        assert!(!known.exists());
        assert!(unknown.exists());
        fs::remove_file(unknown).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn terminal_journal_reuse_requires_matching_owned_paths_and_no_recovery() {
        let paths = InstallPaths {
            root: PathBuf::from("owned/app"),
            staging: PathBuf::from("owned/state/Staging"),
            state: PathBuf::from("owned/state"),
            rollback: PathBuf::from("owned/state/Versions"),
            logs: PathBuf::from("owned/state/Logs"),
        };
        let mut journal = InstallJournal::new(
            "fixture",
            Version::parse("1.0.0").unwrap(),
            None,
            paths.root.clone(),
            paths.staging.clone(),
            paths.state.join("integration-before.json"),
        );
        assert!(!terminal_journal_matches(&journal, "fixture", &paths));
        for stage in [JournalStage::Complete, JournalStage::RolledBack] {
            journal.stage = stage;
            assert!(terminal_journal_matches(&journal, "fixture", &paths));
            assert!(!terminal_journal_matches(&journal, "other", &paths));
            let mut foreign = journal.clone();
            foreign.install_root = PathBuf::from("foreign");
            assert!(!terminal_journal_matches(&foreign, "fixture", &paths));
            let mut unresolved = journal.clone();
            unresolved.recovery = Some(appwrap_core::journal::RecoveryRecord {
                reason: "unresolved".into(),
                backup_path: None,
                failed_steps: vec!["failed".into()],
            });
            assert!(!terminal_journal_matches(&unresolved, "fixture", &paths));
        }
        journal.stage = JournalStage::Failed;
        assert!(!terminal_journal_matches(&journal, "fixture", &paths));
    }
}

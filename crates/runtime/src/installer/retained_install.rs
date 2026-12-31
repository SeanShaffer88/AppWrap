//! Explicit, narrow pilot; never routes into the general install or rollback path.

use super::*;
use crate::retained_directory::{self, HeldLocation, StateFile};

fn pending_path(paths: &InstallPaths) -> PathBuf {
    paths.state.join("retained-install-incomplete")
}

pub(super) fn reject_pending(paths: &InstallPaths) -> Result<()> {
    super::legacy_alias_fence::reject_companion(paths)?;
    let path = pending_path(paths);
    transaction::validate_no_links(&path)?;
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context(path),
        Ok(_) => Err(Error::Validation(
            "An unfinished retained reinstall needs review. AppWrap did not change the installed files.".into(),
        )),
    }
}

fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context(path),
        Ok(_) => Err(Error::Validation(
            "Active install or recovery state exists.".into(),
        )),
    }
}

fn unsupported() -> Error {
    Error::Validation("Retained reinstall supports only a pinned, default per-user package without extra install effects. Nothing was changed.".into())
}

pub(super) fn install(request: &InstallRequest, sink: &dyn EventSink) -> Result<InstallSummary> {
    if ExecutionMode::for_request(request.simulate).is_dry_run()
        || request.update
        || request.allow_untrusted
        || request.install_root.is_some()
        || request.scope == Some(InstallScope::PerMachine)
        || request.trusted_keys.is_empty()
        || !request.no_launch
        || request.launch
        || request.components.is_some()
        || !request.shortcuts.is_empty()
        || !request.approved_actions.is_empty()
        || !request.approved_plugins.is_empty()
        || request.hardware_secret.is_some()
        || !request.passthrough_arguments.is_empty()
        || platform::is_elevated()
    {
        return Err(unsupported());
    }
    let (Some(evidence_path), source_path) = (&request.retained_evidence, &request.installer)
    else {
        return Err(unsupported());
    };
    let source_lock = HeldLocation::open_for_publish(source_path, false)?;
    let (loaded, mut reader, overlay) =
        load_verified_installer(source_path, &request.trusted_keys)?;
    if !overlay.verify_signature(&request.trusted_keys)? {
        return Err(unsupported());
    }
    let manifest = &loaded.manifest;
    if manifest.install.default_scope != InstallScope::PerUser
        || manifest.install.launch_after_install
        || !manifest.install.shortcuts.is_empty()
        || !manifest.install.shortcut_renames.is_empty()
        || !manifest.registry.is_empty()
        || !manifest.associations.is_empty()
        || !manifest.environment.is_empty()
        || !manifest.services.is_empty()
        || !manifest.firewall.is_empty()
        || !manifest.actions.is_empty()
        || !manifest.plugins.is_empty()
        || !manifest.prerequisites.is_empty()
        || !manifest.finish.is_empty()
        || !manifest.install.finish.is_empty()
        || manifest.security.hardware_binding.is_some()
        || manifest.telemetry.opt_in
        || (manifest.package.license.require_acceptance && !request.license_accepted)
        || manifest.install.retain_on_uninstall.is_empty()
    {
        return Err(unsupported());
    }

    let scope = InstallScope::PerUser;
    let package = &manifest.package;
    let paths = InstallPaths::resolve(scope, &package.id, None, &package.version)?;
    let manifest_root = appwrap_core::paths::expand_install_root(
        Path::new(&manifest.install.default_dir),
        &package.id,
        &package.version,
    )?;
    if platform::normalize_image_path(&manifest_root) != platform::normalize_image_path(&paths.root)
    {
        return Err(unsupported());
    }
    validate_install_root(&paths.root, manifest)?;
    let context = runtime_context()?;
    if manifest
        .install
        .webview2
        .as_ref()
        .is_some_and(|config| config.required)
        && !context.webview2_available
    {
        return Err(Error::Validation(
            "Required WebView2 runtime was not found.".into(),
        ));
    }
    if manifest.install.min_windows.is_some()
        || (!manifest.install.architectures.is_empty()
            && !manifest
                .install
                .architectures
                .contains(&platform::architecture()))
    {
        return Err(unsupported());
    }
    let result: UninstallSummary =
        serde_json::from_slice(&HeldLocation::open(evidence_path, false)?.read_small(64 * 1024)?)?;
    let observed = result.retained_removal.ok_or_else(unsupported)?;
    if result.is_dry_run
        || result.app_id != package.id
        || result.version != package.version
        || result.install_root.as_os_str() != paths.root.as_os_str()
        || observed.schema != 1
        || observed.package_archive_sha256 != hex::encode(overlay.archive_hash)
    {
        return Err(unsupported());
    }
    let plan = create_plan(manifest, &context.evaluation, None)?;
    let inventory = crate::uninstall_ownership::build_inventory(&plan, &reader)?;
    if plan.files.len() != inventory.len() || !plan.excluded.is_empty() {
        return Err(unsupported());
    }

    let _mutex = platform::acquire_instance_mutex(&package.id, false)?;
    super::legacy_alias_fence::reject_companion(&paths)?;
    let state = HeldLocation::open_for_publish(&paths.state, true)?;
    let marker_path = pending_path(&paths);
    let resumable = inventory.len() == 1;
    if request.resume && !resumable {
        return Err(unsupported());
    }
    require_absent(&paths.journal())?;
    let installed_at = if request.resume {
        retained_directory::recovery::recorded_time(&marker_path)?
    } else {
        reject_pending(&paths)?;
        require_absent(&paths.receipt())?;
        if !platform::user_arp_absent(&package.id)?
            || !platform::user_arp_absent(&appwrap_core::journal::uninstall_key_name(
                &package.id,
                true,
            ))?
        {
            return Err(unsupported());
        }
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    };
    let executor = from_mode(ExecutionMode::Live);
    let mut retention = crate::uninstall_ownership::Retention {
        directories: manifest
            .install
            .retain_on_uninstall
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect(),
        ..Default::default()
    };
    if let Some(declaration) = &manifest.migration.crimson_install {
        if !matches!(
            migration::probe_crimson_install(executor.as_ref(), declaration),
            migration::CrimsonInstallProbe::NotFound
        ) {
            return Err(unsupported());
        }
        retention.legacy_files = migration::retained_legacy_files(&paths, scope, declaration)?;
    }
    // Require the exact existing registered remover from the original package.
    // A rebuild with a different runtime image/key is not a valid shortcut.
    let uninstaller = registered_uninstaller_path(&paths.state, &overlay);
    let remover = HeldLocation::open_for_publish(&uninstaller, false)?;
    let carrier_sha256 = appwrap_core::integrity::sha256_file(source_path)?;
    if appwrap_core::integrity::sha256_file(&uninstaller)? != carrier_sha256 {
        return Err(unsupported());
    }
    let installed_bytes = inventory.values().map(|entry| entry.size).sum();
    let receipt = InstallReceipt {
        schema_version: 1,
        app_id: package.id.clone(),
        namespaced_arp: !retention.legacy_files.is_empty()
            && manifest
                .migration
                .crimson_install
                .as_ref()
                .is_some_and(|declaration| {
                    declaration.program_name.eq_ignore_ascii_case(&package.id)
                }),
        name: package.name.clone(),
        version: package.version.clone(),
        publisher: package.publisher.clone(),
        install_root: paths.root.clone(),
        scope: scope.label().into(),
        installed_at,
        uninstaller,
        estimated_size: installed_bytes,
        component_ids: plan.components.iter().cloned().collect(),
        previous_version: None,
        rollback_available: false,
        license_accepted: true,
        shortcut_choices: None,
        guarded_shortcut_identities: Default::default(),
    };
    let receipt_bytes = serde_json::to_vec_pretty(&receipt)?;
    if let Some((name, signed)) = inventory.first_key_value().filter(|_| resumable) {
        retained_directory::recovery::apply(
            retained_directory::recovery::Plan {
                root: &paths.root,
                state: &paths.state,
                marker: marker_path,
                actual_receipt: &paths.receipt(),
                original_observation: observed.location,
                retention: &retention,
                name,
                signed: *signed,
                archive_sha256: overlay.archive_hash,
                carrier_sha256,
                receipt_bytes: &receipt_bytes,
                created_at: installed_at,
                resume: request.resume,
            },
            &mut reader,
            |operation| {
                state.recheck()?;
                source_lock.recheck()?;
                remover.recheck()?;
                require_absent(&paths.journal())?;
                platform::finish_retained_arp(&receipt, Some(operation), request.resume)
            },
        )?;
    } else {
        let marker = retained_directory::write_installed_payload(
            &paths.root,
            observed.location,
            &retention,
            &mut reader,
            &inventory,
            pending_path(&paths),
            || {
                state.recheck()?;
                source_lock.recheck()?;
                remover.recheck()?;
                require_absent(&paths.journal())?;
                let mut owned_receipt = StateFile::create(paths.receipt())?;
                let result = owned_receipt
                    .write(&receipt_bytes)
                    .and_then(|()| platform::create_retained_arp(&receipt));
                if let Err(error) = result {
                    return match owned_receipt.remove() {
                        Ok(()) => Err(error),
                        Err(cleanup) => Err(Error::message(format!(
                            "{error}; receipt cleanup incomplete: {cleanup}"
                        ))),
                    };
                }
                Ok(())
            },
        )?;
        marker.remove()?;
    }
    sink.emit(InstallEvent::Log {
        level: "info".into(),
        message: "Reinstalled into the existing folder without replacing kept data.".into(),
    });
    let summary = InstallSummary {
        app_id: package.id.clone(),
        name: package.name.clone(),
        version: package.version.clone(),
        previous_version: None,
        install_root: paths.root,
        scope,
        components: plan.components,
        installed_files: inventory.len(),
        installed_bytes,
        simulated: false,
        is_dry_run: false,
        planned_actions: Vec::new(),
        resumed: request.resume,
        profile: Default::default(),
        preview: None,
        restarted_previous_instance: false,
        restart_warning: None,
        health: HealthMonitor::default().snapshot(
            installed_bytes,
            installed_bytes,
            inventory.len(),
            inventory.len(),
        ),
    };
    sink.emit(InstallEvent::Complete {
        summary: summary.clone(),
    });
    Ok(summary)
}

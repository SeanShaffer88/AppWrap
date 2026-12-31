use super::*;
use crate::retained_directory::{DefaultRootCaseProof, HeldLocation, StateFile};

const PRIOR_SETUP: &str = "4015512d3bf78003be34a19abfb3d06d7b7b43e15c0c2a4b400f6be208d49f2b";
const PRIOR_RUNTIME: &str = "38922c81101aef1a8c2e3d1752d66e4cb154de71ba02a489d17281f9c475f716";
const PRIOR_MANIFEST: &str = "0255b5b500bbb85174271a9349ad738a5c6557a1de563ba103ca6c55cefcce2d";
const PRIOR_ARCHIVE: &str = "5d9696f0d243ba62907223cf74952c3a9b4c52838bef18c4f8de4c6774e9bdf3";
const PUBLISHER_PIN: &str = "f482341f05d581aef50306a5481cb97e0bb30ce2f78024bba3d181a412660700";
const FENCE_NAME: &str = "retained-install-incomplete";
const RECORD_NAME: &str = "guarded-shortcut-recovery";
const DOMAIN: &str = "appwrap-guarded-shortcut-recovery-v1";

fn refuse(reason: &str) -> Error {
    preparation_error(&format!("TrayPad guarded shortcut recovery: {reason}. Keep existing recovery records and backups unchanged"))
}

pub(super) fn reject_companion(paths: &InstallPaths) -> Result<()> {
    let path = paths.state.join(RECORD_NAME);
    install_journal::reject_linked_path(&path)?;
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context(&path),
        Ok(_) => Err(refuse("an incomplete guarded recovery record exists")),
    }
}

fn harmless_traypad_manifest(manifest: &PackageManifest, version: &str) -> bool {
    let exact_version = Version::parse(version).is_ok_and(|expected| {
        install_journal::same_recorded_version(&manifest.package.version, &expected)
    });
    exact_version
        && manifest.package.id == "traypad"
        && manifest.package.name == "TrayPad"
        && manifest.package.publisher == "Sean Shaffer"
        && manifest.package.main_executable.as_deref() == Some("TrayPad.exe")
        && manifest.install.default_scope == InstallScope::PerUser
        && manifest.install.default_dir == "{localappdata}/Programs/TrayPad"
        && manifest.security.require_payload_signature
        && manifest.security.trusted_public_keys.len() == 1
        && manifest
            .security
            .trusted_public_keys
            .first()
            .map(String::as_str)
            == Some(PUBLISHER_PIN)
        && manifest.security.hardware_binding.is_none()
        && manifest.update.local_feed.is_none()
        && !manifest.update.installer_self_update
        && manifest.install.retain_on_uninstall.is_empty()
        && manifest.migration.crimson_install.is_none()
        && manifest.actions.is_empty()
        && manifest.plugins.is_empty()
        && manifest.prerequisites.is_empty()
        && manifest.registry.is_empty()
        && manifest.environment.is_empty()
        && manifest.associations.is_empty()
        && manifest.services.is_empty()
        && manifest.firewall.is_empty()
        && manifest.finish.is_empty()
        && matches!(manifest.install.finish.as_slice(), [FinishAction::Run {target,arguments,..}]
            if target == "{app}/TrayPad.exe" && arguments.is_empty())
}

const SUCCESSOR_PAYLOAD: &str = "25dcae9457e9da79e1371b370201264303baaabcaa6023203153e50e6af7ec85";
const LICENSE_HASH: &str = "1e14fe013d2915938dc3ffc78968e3b3e30e45a02cf8c18632bddc2fd4a50771";

fn exact_fenced_successor(manifest: &PackageManifest) -> bool {
    let file_matches = |name: &str, digest: &str, size: u64, executable: bool| {
        manifest
            .files
            .iter()
            .filter(|f| {
                f.source.as_path() == Path::new(name)
                    && f.destination == format!("{{app}}/{name}")
                    && f.component.as_deref() == Some("core")
                    && f.condition == appwrap_core::Condition::Always(true)
                    && f.sha256
                        .as_deref()
                        .is_some_and(|hash| hash.eq_ignore_ascii_case(digest))
                    && f.size == Some(size)
                    && f.executable == executable
                    && !f.overwrite
            })
            .count()
            == 1
    };
    let shortcut_matches = |location: ShortcutLocation, name: &str, args: &str, enabled: bool| {
        manifest
            .install
            .shortcuts
            .iter()
            .filter(|s| {
                s.location == location
                    && s.name == name
                    && s.target == "{app}/TrayPad.exe"
                    && s.arguments == args
                    && s.working_dir.is_none()
                    && s.icon.is_none()
                    && s.condition == appwrap_core::Condition::Always(true)
                    && s.default_enabled == enabled
            })
            .count()
            == 1
    };
    harmless_traypad_manifest(manifest, "1.6.0")
        && matches!(manifest.install.shortcut_renames.as_slice(), [alias]
            if alias.location == ShortcutLocation::Desktop && alias.previous_name == "TrayPad Desktop" && alias.name == "TrayPad")
        && manifest.install.architectures.as_slice() == [appwrap_core::condition::Architecture::X64]
        && manifest.install.webview2.is_none()
        && manifest.components.len() == 1
        && manifest.components[0].id == "core"
        && manifest.components[0].required
        && manifest.components[0].default
        && manifest.components[0].condition == appwrap_core::Condition::Always(true)
        && manifest.components[0].depends_on.is_empty()
        && manifest.files.len() == 2
        && file_matches("TrayPad.exe", SUCCESSOR_PAYLOAD, 506368, true)
        && file_matches("LICENSE", LICENSE_HASH, 1090, false)
        && manifest.install.shortcuts.len() == 3
        && shortcut_matches(ShortcutLocation::Desktop, "TrayPad", "", true)
        && shortcut_matches(ShortcutLocation::StartMenu, "TrayPad", "", true)
        && shortcut_matches(
            ShortcutLocation::Startup,
            "Start TrayPad at login",
            "--tray",
            false,
        )
}

/// Old 1.16.4 ordinary install/progress/uninstall/rollback paths refuse the
/// retained-install marker by existence; its retained resume additionally
/// needs a missing journal and its own schema. This is not a general legacy
/// runtime promise. A signed ordinary app Run is not an installer mutation.
pub(super) fn admit_history(
    paths: &InstallPaths,
    prior: Option<&InstallReceipt>,
    incoming: &PackageManifest,
    overlay: &OverlayInfo,
    resume: bool,
) -> Result<bool> {
    let reserved = if resume {
        None
    } else {
        prior.map(|r| paths.version_backup(&r.version))
    };
    let strict = backup_metadata::admit_guarded_alias_history(&paths.rollback, reserved.as_deref());
    let Err(strict_error) = strict else {
        return Ok(false);
    };
    if resume
        || !exact_fenced_successor(incoming)
        || hex::encode(overlay.public_key.as_bytes()) != PUBLISHER_PIN
    {
        return Err(strict_error);
    }
    let Some(prior) = prior else {
        return Err(strict_error);
    };
    if prior.app_id != "traypad"
        || prior.name != "TrayPad"
        || prior.publisher != "Sean Shaffer"
        || prior.scope != "per-user"
        || prior.namespaced_arp
        || prior.install_root != paths.root
        || prior.uninstaller.parent() != Some(paths.state.as_path())
        || !install_journal::same_recorded_version(&prior.version, &Version::parse("1.5.0")?)
        || !prior.guarded_shortcut_identities.is_empty()
    {
        return Err(strict_error);
    }
    let default = appwrap_core::paths::default_install_root(
        InstallScope::PerUser,
        &prior.app_id,
        &prior.version,
    )?;
    let _case = if default == paths.root {
        None
    } else {
        Some(DefaultRootCaseProof::hold(&paths.root, &default)?)
    };
    let prior_lock = HeldLocation::open_for_publish(&prior.uninstaller, false)?;
    if hex::encode(appwrap_core::integrity::sha256_file(&prior.uninstaller)?) != PRIOR_SETUP {
        return Err(strict_error);
    }
    let (old, old_reader, old_overlay) = load_verified_installer(&prior.uninstaller, &[])?;
    verify_registered_uninstaller(
        &prior.uninstaller,
        &paths.state,
        &prior.uninstaller,
        &old_overlay,
    )?;
    if hex::encode(old_overlay.runtime_hash) != PRIOR_RUNTIME
        || hex::encode(old_overlay.archive_hash) != PRIOR_ARCHIVE
        || hex::encode(old_overlay.manifest_hash) != PRIOR_MANIFEST
        || hex::encode(old_overlay.public_key.as_bytes()) != PUBLISHER_PIN
        || !old.trusted
        || old_overlay.public_key != overlay.public_key
        || !old_overlay.verify_signature(&[*overlay.public_key.as_bytes()])?
        || !harmless_traypad_manifest(&old.manifest, "1.5.0")
        || !old.manifest.install.shortcut_renames.is_empty()
        || shortcut_alias_contract(&old.manifest, incoming)?.is_none()
    {
        return Err(strict_error);
    }
    let components = prior.component_ids.iter().cloned().collect::<BTreeSet<_>>();
    let evaluation = runtime_context()?.evaluation;
    let old_plan = create_plan(&old.manifest, &evaluation, Some(&components))?;
    if old_plan.components != components {
        return Err(strict_error);
    }
    let inventory = crate::uninstall_ownership::build_inventory(&old_plan, &old_reader)?;
    let proof = crate::uninstall_ownership::inspect(&paths.root, &inventory, &Default::default())?;
    if inventory.len() != 2 || proof.files.len() != inventory.len() {
        return Err(strict_error);
    }
    platform::verify_owned_user_arp(prior)?;
    prior_lock.recheck()?;
    backup_metadata::admit_fenced_traypad_history(&paths.rollback, reserved.as_deref(), prior)?;
    Ok(true)
}

struct FenceRecords {
    old_marker: StateFile,
    old_marker_bytes: Vec<u8>,
    record: StateFile,
    record_bytes: Vec<u8>,
}

impl FenceRecords {
    fn create(
        paths: &InstallPaths,
        state: &HeldLocation,
        old_marker_bytes: Vec<u8>,
    ) -> Result<Self> {
        retained_install::reject_pending(paths)?;
        let mut old_marker = StateFile::create(paths.state.join(FENCE_NAME))?;
        old_marker.write(&old_marker_bytes)?;
        let marker_proof = old_marker.attest(&old_marker_bytes)?;
        state.recheck()?;
        let record_bytes = serde_json::to_vec_pretty(&serde_json::json!({
            "schema": DOMAIN, "marker_name": FENCE_NAME,
            "marker_identity": marker_proof, "transaction": serde_json::from_slice::<serde_json::Value>(&old_marker_bytes)?
        }))?;
        let mut record = StateFile::create(paths.state.join(RECORD_NAME))?;
        record.write(&record_bytes)?;
        record.attest(&record_bytes)?;
        state.recheck()?;
        Ok(Self {
            old_marker,
            old_marker_bytes,
            record,
            record_bytes,
        })
    }

    fn attest(&mut self) -> Result<()> {
        self.old_marker.attest(&self.old_marker_bytes)?;
        self.record.attest(&self.record_bytes)?;
        Ok(())
    }

    fn remove_exact(self) -> Result<()> {
        // Called only after durable terminal proof by Fence::release.
        // Companion first: if final removal fails or process dies, the
        // legacy runtime's existence fence remains.
        self.record.remove()?;
        self.old_marker.remove()?;
        Ok(())
    }
}

pub(super) struct Fence {
    state: HeldLocation,
    prior_uninstaller: HeldLocation,
    incoming_installer: HeldLocation,
    prior_receipt: InstallReceipt,
    prior_receipt_bytes: Vec<u8>,
    records: FenceRecords,
    incoming_sha256: [u8; 32],
}

impl Fence {
    pub(super) fn create(
        paths: &InstallPaths,
        prior: &InstallReceipt,
        incoming: &LoadedInstaller,
        overlay: &OverlayInfo,
        choices: &BTreeMap<String, bool>,
        prior_bytes: &[u8],
    ) -> Result<Self> {
        // Repeat exact admission inside the already owned application mutex.
        // No existing historical payload, companion or legacy marker is moved.
        if !admit_history(paths, Some(prior), &incoming.manifest, overlay, false)? {
            return Err(refuse(
                "the historical backup admission changed before fencing",
            ));
        }
        retained_install::reject_pending(paths)?;
        let state = HeldLocation::open_for_publish(&paths.state, true)?;
        let incoming_lock = HeldLocation::open_for_publish(&incoming.path, false)?;
        let prior_uninstaller = HeldLocation::open_for_publish(&prior.uninstaller, false)?;
        if hex::encode(appwrap_core::integrity::sha256_file(&prior.uninstaller)?) != PRIOR_SETUP {
            return Err(refuse("the published predecessor changed before fencing"));
        }
        let (locked_incoming, _, locked_overlay) = load_verified_installer(&incoming.path, &[])?;
        if !locked_incoming.trusted
            || !exact_fenced_successor(&locked_incoming.manifest)
            || locked_overlay.signature_message() != overlay.signature_message()
            || locked_overlay.public_key != overlay.public_key
            || locked_overlay.signature != overlay.signature
            || locked_overlay.key_id != overlay.key_id
        {
            return Err(refuse("the incoming signed setup changed before fencing"));
        }
        let incoming_sha256 = appwrap_core::integrity::sha256_file(&incoming.path)?;
        let receipt_hold = HeldLocation::open_for_publish(&paths.receipt(), false)?;
        let journal_hold = HeldLocation::open_for_publish(&paths.journal(), false)?;
        if fs::read(paths.receipt()).context(paths.receipt())? != prior_bytes {
            return Err(refuse("the preceding receipt changed"));
        }
        let before = InstallJournal::load(paths.journal())?
            .ok_or_else(|| refuse("the predecessor journal is missing"))?;
        if before.stage != JournalStage::Complete
            || !terminal_journal_matches(&before, &prior.app_id, paths)
            || !install_journal::same_recorded_version(&before.version, &prior.version)
        {
            return Err(refuse("the predecessor journal is not terminal and exact"));
        }
        let old_marker_bytes = serde_json::to_vec_pretty(&serde_json::json!({
            "schema": DOMAIN,
            "app_id": prior.app_id,
            "prior_version": prior.version.to_string(),
            "incoming_version": incoming.manifest.package.version.to_string(),
            "prior_receipt_sha256": appwrap_core::integrity::sha256_hex(prior_bytes),
            "prior_setup_sha256": PRIOR_SETUP,
            "prior_journal_sha256": appwrap_core::integrity::sha256_hex(&fs::read(paths.journal()).context(paths.journal())?),
            "incoming_setup_sha256": hex::encode(incoming_sha256),
            "install_root": &paths.root,
            "alias_choices": choices
        }))?;
        // The old path is an existence-only fence, NOT its retained reinstall
        // payload schema. Create and sync the fence before the companion.
        let records = FenceRecords::create(paths, &state, old_marker_bytes)?;
        incoming_lock.recheck()?;
        prior_uninstaller.recheck()?;
        receipt_hold.recheck()?;
        journal_hold.recheck()?;
        state.recheck()?;
        // Dropping the returned object on failure only closes handles. It
        // never deletes either record; a later process cannot auto-resume.
        Ok(Self {
            state,
            prior_uninstaller,
            incoming_installer: incoming_lock,
            prior_receipt: prior.clone(),
            prior_receipt_bytes: prior_bytes.to_vec(),
            records,
            incoming_sha256,
        })
    }

    pub(super) fn release(
        mut self,
        paths: &InstallPaths,
        incoming: &LoadedInstaller,
        overlay: &OverlayInfo,
        expected_receipt_bytes: &[u8],
        plan: &InstallPlan,
        reader: &ArchiveReader,
        expected_choices: &BTreeMap<String, bool>,
    ) -> Result<()> {
        self.state.recheck()?;
        self.records.attest()?;
        self.prior_uninstaller.recheck()?;
        self.incoming_installer.recheck()?;
        // The earlier ordinary backups remain in place. The new immediate
        // backup must be exact guarded metadata, not ordinary fallback.
        backup_metadata::admit_fenced_traypad_history(&paths.rollback, None, &self.prior_receipt)?;
        let immediate = paths.version_backup(&self.prior_receipt.version);
        let snapshot = backup_metadata::load(&immediate)?;
        let (_, saved_prior_bytes) =
            backup_metadata::load_predecessor_checked(&immediate, |prior| {
                prior.app_id == self.prior_receipt.app_id
                    && prior.scope == self.prior_receipt.scope
                    && prior.install_root == self.prior_receipt.install_root
                    && prior.uninstaller == self.prior_receipt.uninstaller
                    && install_journal::same_recorded_version(
                        &prior.version,
                        &self.prior_receipt.version,
                    )
            })?;
        if !snapshot.guarded_alias_contract
            || &snapshot.guarded_alias_choices != expected_choices
            || saved_prior_bytes != self.prior_receipt_bytes
        {
            return Err(refuse("the guarded predecessor backup differs"));
        }
        let receipt_hold = HeldLocation::open_for_publish(&paths.receipt(), false)?;
        let journal_hold = HeldLocation::open_for_publish(&paths.journal(), false)?;
        let (receipt, bytes) = policy::load_validated_receipt_bytes(
            &paths.receipt(),
            &incoming.manifest.package.id,
            Some(&incoming.manifest.package.version),
        )?
        .ok_or_else(|| refuse("the completed receipt is missing"))?;
        if bytes != expected_receipt_bytes
            || receipt.install_root != paths.root
            || receipt.scope != "per-user"
            || receipt.namespaced_arp
            || !install_journal::same_recorded_version(
                &receipt.version,
                &incoming.manifest.package.version,
            )
        {
            return Err(refuse("the completed receipt differs"));
        }
        let durable = InstallJournal::load(paths.journal())?
            .ok_or_else(|| refuse("the completed journal is missing"))?;
        if durable.stage != JournalStage::Complete
            || !terminal_journal_matches(&durable, &receipt.app_id, paths)
            || !install_journal::same_recorded_version(&durable.version, &receipt.version)
        {
            return Err(refuse("the completed journal differs"));
        }
        verify_registered_uninstaller(
            &receipt.uninstaller,
            &paths.state,
            &receipt.uninstaller,
            overlay,
        )?;
        let uninstaller_hold = HeldLocation::open_for_publish(&receipt.uninstaller, false)?;
        if appwrap_core::integrity::sha256_file(&receipt.uninstaller)? != self.incoming_sha256 {
            return Err(refuse("the completed uninstaller bytes differ"));
        }
        platform::verify_owned_user_arp(&receipt)?;
        let actual_choices = alias_choices(
            &incoming.manifest,
            receipt
                .shortcut_choices
                .as_ref()
                .ok_or_else(|| refuse("completed shortcut choices are missing"))?,
        )?;
        if &actual_choices != expected_choices {
            return Err(refuse("completed shortcut choices differ"));
        }
        for alias in &incoming.manifest.install.shortcut_renames {
            let key = alias.key();
            let identity = guarded_uninstall_identity(&receipt, &key)?;
            if let Some(identity) = identity {
                let definition = incoming
                    .manifest
                    .install
                    .shortcuts
                    .iter()
                    .find(|s| s.choice_key() == key)
                    .ok_or_else(|| refuse("completed shortcut definition missing"))?;
                if !platform::verify_guarded_shortcut_command(
                    &paths.root,
                    definition,
                    &receipt.version,
                    &platform::shortcut_path(definition, InstallScope::PerUser)?,
                    Some(identity),
                )? {
                    return Err(refuse("completed shortcut identity missing"));
                }
            }
        }
        for (relative, signed) in crate::uninstall_ownership::build_inventory(plan, reader)? {
            crate::uninstall_ownership::verify_file(
                &paths.root.join(&relative),
                &relative,
                signed,
            )?;
        }
        self.prior_uninstaller.recheck()?;
        self.incoming_installer.recheck()?;
        receipt_hold.recheck()?;
        journal_hold.recheck()?;
        uninstaller_hold.recheck()?;
        self.state.recheck()?;
        self.records.attest()?;
        // Remove only both exact objects continuously held since this
        // transaction created them. Companion first means a failure/crash
        // before final removal still leaves the older-runtime fence.
        self.records.remove_exact()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appwrap_core::manifest::ManifestFormat;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn paths() -> InstallPaths {
        let base = std::env::temp_dir().join(format!(
            "appwrap-guarded-fence-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&base).unwrap();
        let state = base.join("State");
        fs::create_dir(&state).unwrap();
        InstallPaths {
            root: base.join("App"),
            state: state.clone(),
            staging: state.join("Staging"),
            rollback: state.join("Versions"),
            logs: state.join("Logs"),
            per_machine: false,
        }
    }
    fn marker() -> Vec<u8> {
        serde_json::to_vec_pretty(&serde_json::json!({"schema":DOMAIN, "fixture":true})).unwrap()
    }

    #[test]
    fn distinct_marker_fences_old_paths_and_never_adopts_foreign_marker_or_crash_records() {
        let paths = paths();
        let old = paths.state.join(FENCE_NAME);
        let companion = paths.state.join(RECORD_NAME);
        let state = HeldLocation::open_for_publish(&paths.state, true).unwrap();
        fs::write(&old, b"foreign retained reinstall").unwrap();
        assert!(FenceRecords::create(&paths, &state, marker()).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"foreign retained reinstall");
        assert!(!companion.exists());
        // Test-only fixture cleanup, never the product recovery route.
        fs::remove_file(&old).unwrap();
        let mut records = FenceRecords::create(&paths, &state, marker()).unwrap();
        records.attest().unwrap();
        assert!(retained_install::reject_pending(&paths).is_err());
        assert!(FenceRecords::create(&paths, &state, marker()).is_err());
        // Simulate a process exiting before durable completion. Dropping handles
        // cannot remove either record and no later transaction may adopt them.
        drop(records);
        assert_eq!(fs::read(&old).unwrap(), marker());
        let durable: serde_json::Value =
            serde_json::from_slice(&fs::read(&companion).unwrap()).unwrap();
        assert_eq!(durable["schema"], DOMAIN);
        assert_eq!(
            durable["marker_identity"]["sha256"],
            appwrap_core::integrity::sha256_hex(&marker())
        );
        assert!(retained_install::reject_pending(&paths).is_err());
        assert!(crate::retained_directory::recovery::recorded_time(&old).is_err());
        assert!(FenceRecords::create(&paths, &state, marker()).is_err());
        fs::remove_file(&old).unwrap();
        assert!(reject_companion(&paths).is_err());
        assert!(FenceRecords::create(&paths, &state, marker()).is_err());
        fs::write(&old, b"replacement marker").unwrap();
        assert!(FenceRecords::create(&paths, &state, marker()).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"replacement marker");
        fs::remove_file(&old).unwrap();
        fs::remove_file(&companion).unwrap();
        // Successful exact-held record deletion is only the low-level primitive;
        // the production caller must separately prove current terminal state.
        let mut owned = FenceRecords::create(&paths, &state, marker()).unwrap();
        owned.attest().unwrap();
        owned.remove_exact().unwrap();
        assert!(!old.exists() && !companion.exists());
        drop(state);
        fs::remove_dir(&paths.state).unwrap();
        fs::remove_dir(paths.state.parent().unwrap()).unwrap();
    }

    #[test]
    fn fenced_successor_is_version_and_signature_bound_with_no_mutating_finish_actions() {
        let mut manifest = PackageManifest::parse(
            include_str!("../../../../ui/examples/minimal.toml"),
            ManifestFormat::Toml,
        )
        .unwrap();
        manifest.package.id = "traypad".into();
        manifest.package.name = "TrayPad".into();
        manifest.package.publisher = "Sean Shaffer".into();
        manifest.package.version = Version::parse("1.6.0").unwrap();
        manifest.package.main_executable = Some("TrayPad.exe".into());
        manifest.install.default_scope = InstallScope::PerUser;
        manifest.install.default_dir = "{localappdata}/Programs/TrayPad".into();
        manifest.security.require_payload_signature = true;
        manifest.security.trusted_public_keys = vec![PUBLISHER_PIN.into()];
        manifest.install.finish = vec![FinishAction::Run {
            target: "{app}/TrayPad.exe".into(),
            arguments: vec![],
            description: "Launch".into(),
        }];
        manifest.install.shortcut_renames = vec![appwrap_core::manifest::ShortcutRename {
            location: ShortcutLocation::Desktop,
            previous_name: "TrayPad Desktop".into(),
            name: "TrayPad".into(),
        }];
        manifest.components.retain(|c| c.id == "core");
        manifest.components[0].depends_on.clear();
        manifest.files = [
            ("TrayPad.exe", SUCCESSOR_PAYLOAD, 506368, true),
            ("LICENSE", LICENSE_HASH, 1090, false),
        ]
        .into_iter()
        .map(|(name, hash, size, executable)| {
            serde_json::from_value(serde_json::json!({
                "source":name, "destination":format!("{{app}}/{name}"),"component":"core",
                "sha256":hash,"size":size,"executable":executable
            }))
            .unwrap()
        })
        .collect();
        manifest.install.shortcuts = [
            ("desktop","TrayPad","",true), ("start_menu","TrayPad","",true),
            ("startup","Start TrayPad at login","--tray",false)
        ].into_iter().map(|(loc,name,args,enabled)| serde_json::from_value(serde_json::json!({
            "name":name,"target":"{app}/TrayPad.exe","location":loc,"arguments":args,"default_enabled":enabled
        })).unwrap()).collect();
        assert!(exact_fenced_successor(&manifest));
        let mut wrong = manifest.clone();
        wrong.package.version = Version::parse("1.6.1").unwrap();
        assert!(!exact_fenced_successor(&wrong));
        let mut wrong = manifest.clone();
        wrong.security.trusted_public_keys = vec!["foreign".into()];
        assert!(!exact_fenced_successor(&wrong));
        let mut wrong = manifest.clone();
        wrong.install.finish.push(FinishAction::Rollback {
            description: "Rollback".into(),
        });
        assert!(!exact_fenced_successor(&wrong));
        let mut wrong = manifest.clone();
        wrong.install.finish = vec![FinishAction::Run {
            target: "{app}/Other.exe".into(),
            arguments: vec![],
            description: "Launch".into(),
        }];
        assert!(!exact_fenced_successor(&wrong));
        let mut wrong = manifest.clone();
        wrong.files[0].sha256 = Some("other".into());
        assert!(!exact_fenced_successor(&wrong));
        let mut wrong = manifest.clone();
        wrong.install.shortcut_renames[0].previous_name = "Other".into();
        assert!(!exact_fenced_successor(&wrong));
    }
}

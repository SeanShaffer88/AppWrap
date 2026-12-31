//! Shared authorization and installation-resolution policy for every runtime
//! entry point that can mutate the host or execute package-supplied content:
//! installation, activation, finish actions, updates, and rollback.
//!
//! Trust is deliberately fail-closed. If the manifest requires a signed
//! payload and the signer is not pinned (externally or via the manifest's own
//! `security.trusted_public_keys`), and the caller has not explicitly opted
//! into untrusted execution, the operation is refused.

use std::fs;
use std::path::{Path, PathBuf};

use appwrap_core::journal::InstallReceipt;
use appwrap_core::manifest::{InstallScope, PackageManifest};
use appwrap_core::paths::InstallPaths;
use appwrap_core::{Error, Result, Version};

use crate::model::LoadedInstaller;

/// A validated installation located through its receipt.
#[derive(Debug, Clone)]
pub struct ResolvedInstallation {
    pub receipt: InstallReceipt,
    pub scope: InstallScope,
    pub paths: InstallPaths,
}

impl ResolvedInstallation {
    pub fn root(&self) -> PathBuf {
        self.receipt.install_root.clone()
    }

    /// Staging directory that holds the verified package assets for the
    /// resolved scope. Custom finish actions must reference assets relative
    /// to this directory, never the installation root.
    pub fn staging(&self) -> PathBuf {
        self.paths.staging.clone()
    }
}

/// Reads and validates a receipt file. The receipt must belong to the
/// expected package and, when an expected version is supplied, must match it.
pub fn load_validated_receipt(
    path: &Path,
    app_id: &str,
    expected_version: Option<&Version>,
) -> Result<Option<InstallReceipt>> {
    load_validated_receipt_bytes(path, app_id, expected_version)
        .map(|result| result.map(|(receipt, _)| receipt))
}

/// Keep the exact validated bytes when an upgrade may need to restore them.
pub(crate) fn load_validated_receipt_bytes(
    path: &Path,
    app_id: &str,
    expected_version: Option<&Version>,
) -> Result<Option<(InstallReceipt, Vec<u8>)>> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let receipt: InstallReceipt = serde_json::from_slice(&bytes)?;
    if receipt.app_id != app_id {
        return Err(Error::Validation(format!(
            "the installation receipt at '{}' belongs to a different package ('{}')",
            path.display(),
            receipt.app_id
        )));
    }
    for (key, identity) in &receipt.guarded_shortcut_identities {
        let choice = receipt
            .shortcut_choices
            .as_ref()
            .and_then(|choices| choices.get(key))
            .copied();
        if !(key.starts_with("desktop:") || key.starts_with("start_menu:"))
            || choice != Some(identity.is_some())
            || identity.as_ref().is_some_and(|id| {
                id.index == 0
                    || id.sha256.len() != 64
                    || !id.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            })
        {
            return Err(Error::Validation(
                "The receipt contains an invalid guarded shortcut ownership record".into(),
            ));
        }
    }
    if let Some(expected) = expected_version {
        if receipt.version != *expected {
            return Err(Error::Validation(format!(
                "the installation receipt at '{}' is for version {}, expected {expected}",
                path.display(),
                receipt.version
            )));
        }
    }
    Ok(Some((receipt, bytes)))
}

/// Locates the installed instance of `app_id` by scanning the per-user and
/// per-machine AppWrap state roots. Returns `None` when no receipt exists.
///
/// An installation that exists under both scopes is reported as ambiguous
/// rather than silently choosing one.
pub fn locate_installation(
    app_id: &str,
    current_version: &Version,
) -> Result<Option<ResolvedInstallation>> {
    let per_user = InstallPaths::resolve(InstallScope::PerUser, app_id, None, current_version)?;
    let per_machine =
        InstallPaths::resolve(InstallScope::PerMachine, app_id, None, current_version)?;
    locate_installation_in(app_id, current_version, &per_user, &per_machine)
}

fn locate_installation_in(
    app_id: &str,
    current_version: &Version,
    per_user: &InstallPaths,
    per_machine: &InstallPaths,
) -> Result<Option<ResolvedInstallation>> {
    let mut found: Option<ResolvedInstallation> = None;
    for (scope, paths) in [
        (InstallScope::PerUser, per_user),
        (InstallScope::PerMachine, per_machine),
    ] {
        let receipt_path = paths.receipt();
        let receipt = match load_validated_receipt(&receipt_path, app_id, Some(current_version)) {
            Ok(Some(receipt)) => receipt,
            Ok(None) => continue,
            // Fail closed on unreadable or mismatched receipts: a corrupt
            // receipt must never silently authorize execution.
            Err(error) => return Err(error),
        };
        let mut paths = paths.clone();
        paths.root = receipt.install_root.clone();
        let resolved = ResolvedInstallation {
            receipt,
            scope,
            paths,
        };
        if found.is_some() {
            return Err(Error::Validation(format!(
                "'{app_id}' has receipts in both the per-user and per-machine state directories; \
                 remove the stale receipt or reinstall"
            )));
        }
        found = Some(resolved);
    }
    Ok(found)
}

/// Enforces the payload-signature requirement for any operation that executes
/// or activates package-supplied content outside the install path.
pub fn require_pinned_signer(
    manifest: &PackageManifest,
    trusted: bool,
    allow_untrusted: bool,
    operation: &str,
) -> Result<()> {
    if manifest.security.require_payload_signature && !trusted && !allow_untrusted {
        return Err(Error::Validation(format!(
            "the payload signer is not pinned; refusing to {operation}"
        )));
    }
    Ok(())
}

/// Convenience wrapper for [`require_pinned_signer`] using a loaded installer.
pub fn require_pinned_signer_loaded(
    loaded: &LoadedInstaller,
    allow_untrusted: bool,
    operation: &str,
) -> Result<()> {
    require_pinned_signer(&loaded.manifest, loaded.trusted, allow_untrusted, operation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use appwrap_core::journal::InstallReceipt;
    use appwrap_core::Version;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let unique = format!(
            "appwrap-policy-{label}-{}-{}",
            std::process::id(),
            TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn receipt(app_id: &str, version: &Version, root: &Path) -> InstallReceipt {
        InstallReceipt {
            schema_version: 1,
            app_id: app_id.into(),
            namespaced_arp: false,
            name: app_id.into(),
            version: version.clone(),
            publisher: "AppWrap Tests".into(),
            install_root: root.to_path_buf(),
            scope: "per_user".into(),
            installed_at: 1,
            uninstaller: root.join("uninstaller.exe"),
            estimated_size: 1,
            component_ids: vec!["core".into()],
            previous_version: None,
            rollback_available: false,
            license_accepted: true,
            shortcut_choices: None,
            guarded_shortcut_identities: Default::default(),
        }
    }

    fn paths_at(base: &Path) -> InstallPaths {
        InstallPaths {
            root: base.join("install"),
            staging: base.join("staging"),
            state: base.join("state"),
            rollback: base.join("versions"),
            logs: base.join("logs"),
            per_machine: false,
        }
    }

    fn write_receipt(paths: &InstallPaths, receipt: &InstallReceipt) -> PathBuf {
        fs::create_dir_all(&paths.state).expect("create state dir");
        let receipt_path = paths.receipt();
        fs::write(
            &receipt_path,
            serde_json::to_vec_pretty(receipt).expect("serialize receipt"),
        )
        .expect("write receipt");
        receipt_path
    }

    #[test]
    fn valid_receipt_is_returned() {
        let base = temp_dir("valid");
        let root = base.join("install");
        let paths = paths_at(&base);
        let version = Version::parse("1.2.3").expect("version");
        let receipt_path = write_receipt(&paths, &receipt("test.app", &version, &root));

        let loaded =
            load_validated_receipt(&receipt_path, "test.app", Some(&version)).expect("load");
        assert!(loaded.is_some());
        assert_eq!(loaded.unwrap().install_root, root);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_receipt_is_none_not_error() {
        let base = temp_dir("missing");
        let version = Version::parse("1.2.3").expect("version");
        let loaded = load_validated_receipt(&base.join("absent.json"), "test.app", Some(&version))
            .expect("missing receipt is not an error");
        assert!(loaded.is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn receipt_for_other_package_is_rejected() {
        let base = temp_dir("foreign");
        let root = base.join("install");
        let paths = paths_at(&base);
        let version = Version::parse("1.2.3").expect("version");
        let receipt_path = write_receipt(&paths, &receipt("other.app", &version, &root));

        let result = load_validated_receipt(&receipt_path, "test.app", Some(&version));
        assert!(result.is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn receipt_for_other_version_is_rejected() {
        let base = temp_dir("version");
        let root = base.join("install");
        let paths = paths_at(&base);
        let installed = Version::parse("1.2.3").expect("version");
        let requested = Version::parse("9.9.9").expect("version");
        let receipt_path = write_receipt(&paths, &receipt("test.app", &installed, &root));

        let result = load_validated_receipt(&receipt_path, "test.app", Some(&requested));
        assert!(result.is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn ambiguous_scopes_are_an_error() {
        let base = temp_dir("ambiguous");
        let version = Version::parse("1.2.3").expect("version");
        let per_user = paths_at(&base.join("user"));
        let per_machine = paths_at(&base.join("machine"));
        write_receipt(
            &per_user,
            &receipt("test.app", &version, &base.join("install-user")),
        );
        write_receipt(
            &per_machine,
            &receipt("test.app", &version, &base.join("install-machine")),
        );

        let result = locate_installation_in("test.app", &version, &per_user, &per_machine);
        assert!(result.is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn single_scope_is_located() {
        let base = temp_dir("located");
        let version = Version::parse("1.2.3").expect("version");
        let per_user = paths_at(&base.join("user"));
        let per_machine = paths_at(&base.join("machine"));
        let root = base.join("install-user");
        write_receipt(&per_user, &receipt("test.app", &version, &root));

        let resolved = locate_installation_in("test.app", &version, &per_user, &per_machine)
            .expect("locate")
            .expect("present");
        assert_eq!(resolved.scope, InstallScope::PerUser);
        assert_eq!(resolved.paths.root, root);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn corrupt_receipt_fails_closed() {
        let base = temp_dir("corrupt");
        let version = Version::parse("1.2.3").expect("version");
        let per_user = paths_at(&base.join("user"));
        let per_machine = paths_at(&base.join("machine"));
        fs::create_dir_all(&per_user.state).expect("create state dir");
        fs::write(per_user.receipt(), b"{ not json").expect("write corrupt receipt");

        let result = locate_installation_in("test.app", &version, &per_user, &per_machine);
        assert!(result.is_err());
        let _ = fs::remove_dir_all(&base);
    }
}

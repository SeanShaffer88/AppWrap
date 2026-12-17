//! Read-only startup for the explicit interactive uninstaller.

use super::{
    load_verified_installer, registered_uninstaller_path, validate_removal_root,
    verify_registered_uninstaller, InstallPaths, InstallReceipt, InstallScope, PathBuf, Result,
};
use crate::{install_journal, policy};
use appwrap_core::Error;

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractiveUninstallTarget {
    pub app_id: String,
    pub name: String,
    pub version: String,
    pub install_root: PathBuf,
}

/// A window may open only for the signed copy recorded for a supported
/// per-user installation. This reads state but neither locks it for a prompt
/// nor authorizes removal. The normal uninstall controller rechecks the
/// package, receipt, scope, registered image and file ownership on Remove.
pub fn registered_user_uninstall_target() -> Result<InteractiveUninstallTarget> {
    let running = std::env::current_exe().map_err(|source| Error::Io {
        path: PathBuf::from("current_exe"),
        source,
    })?;
    let (loaded, _reader, overlay) = load_verified_installer(&running, &[])?;
    let package = &loaded.manifest.package;
    let scope = InstallScope::PerUser;
    let paths = InstallPaths::resolve(scope, &package.id, None, &package.version)?;
    let expected = registered_uninstaller_path(&paths.state, &overlay);
    verify_registered_uninstaller(&running, &paths.state, &expected, &overlay)?;
    install_journal::reject_linked_path(&paths.receipt())?;
    let receipt: InstallReceipt =
        policy::load_validated_receipt(&paths.receipt(), &package.id, Some(&package.version))?
            .ok_or_else(|| Error::message("installation receipt not found"))?;
    if receipt.scope != scope.label() || receipt.install_root != paths.root {
        return Err(Error::Validation(
            "The interactive window supports the default per-user installation only. No files were removed.".into(),
        ));
    }
    if receipt.uninstaller != expected {
        return Err(Error::Validation(
            "This is not the uninstaller recorded for this application. Use Installed Apps. No files were removed.".into(),
        ));
    }
    validate_removal_root(&paths.root)?;
    Ok(InteractiveUninstallTarget {
        app_id: package.id.clone(),
        name: package.name.clone(),
        version: package.version.to_string(),
        install_root: paths.root,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_runtime_test_image_is_not_a_registered_uninstaller() {
        // The running test image has no package overlay. The real read-only
        // probe must reject it before looking up any installation state.
        assert!(registered_user_uninstall_target().is_err());
    }
}

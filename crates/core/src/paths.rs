use std::path::{Path, PathBuf};

use crate::manifest::InstallScope;
use crate::{Error, Result, Version};

#[derive(Debug, Clone)]
pub struct InstallPaths {
    pub root: PathBuf,
    pub staging: PathBuf,
    pub state: PathBuf,
    pub rollback: PathBuf,
    pub logs: PathBuf,
    /// Per-machine state lives under `%ProgramData%`, where standard users can
    /// create folders; the runtime must lock it down before trusting it.
    pub per_machine: bool,
}

impl InstallPaths {
    pub fn resolve(
        scope: InstallScope,
        app_id: &str,
        custom: Option<&Path>,
        _version: &Version,
    ) -> Result<Self> {
        let root = match custom {
            Some(path) => expand_install_root(path, app_id, _version)?,
            None => default_install_root(scope, app_id, _version)?,
        };
        if root.as_os_str().is_empty() || root.file_name().is_none() {
            return Err(Error::Validation(
                "installation root must name a folder".into(),
            ));
        }
        let local = local_app_data()?;
        let state_base = match scope {
            InstallScope::PerUser => local.join("AppWrap").join("State"),
            InstallScope::PerMachine => program_data()?.join("AppWrap").join("State"),
        };
        let state = state_base.join(app_id);
        let staging = state.join("Staging");
        let rollback = state.join("Versions");
        let logs = state.join("Logs");
        Ok(Self {
            root,
            staging,
            state,
            rollback,
            logs,
            per_machine: scope == InstallScope::PerMachine,
        })
    }

    /// Directory containing immutable attempts for this exact version.
    ///
    /// Using a fixed-size lowercase identifier, instead of Windows filename
    /// case or a punctuation substitution, keeps case/build variants distinct.
    pub fn version_backup(&self, version: &Version) -> PathBuf {
        self.backup_generations()
            .join(crate::integrity::sha256_hex(version.to_string().as_bytes()))
    }

    pub fn backup_generations(&self) -> PathBuf {
        self.rollback.join("verified-v2")
    }

    pub fn journal(&self) -> PathBuf {
        self.state.join("install-journal.json")
    }

    pub fn receipt(&self) -> PathBuf {
        self.state.join("install-receipt.json")
    }
}

pub fn default_install_root(
    scope: InstallScope,
    app_id: &str,
    _version: &Version,
) -> Result<PathBuf> {
    match scope {
        InstallScope::PerUser => Ok(local_app_data()?.join("Programs").join(app_id)),
        InstallScope::PerMachine => Ok(program_files()?.join(app_id)),
    }
}

pub fn local_app_data() -> Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
        .ok_or_else(|| Error::message("LOCALAPPDATA/HOME is not available"))
}

/// Root for AppWrap's mutable per-user preferences and diagnostics.
///
/// The portable launcher points `LOCALAPPDATA` below the package's `Data`
/// directory, so this follows the same redirect without special cases in callers.
pub fn app_data_dir() -> Result<PathBuf> {
    Ok(local_app_data()?.join("AppWrap"))
}

pub fn program_data() -> Result<PathBuf> {
    std::env::var_os("PROGRAMDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("PROGRAMFILES").map(PathBuf::from))
        .ok_or_else(|| Error::message("PROGRAMDATA is not available"))
}

pub fn program_files() -> Result<PathBuf> {
    std::env::var_os("PROGRAMFILES")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("PROGRAMFILES(X86)").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("SystemDrive").map(|drive| PathBuf::from(drive).join("Program Files"))
        })
        .ok_or_else(|| Error::message("Program Files is not available"))
}

/// Expands the install-root tokens allowed in `install.default_dir` and in
/// user-supplied roots: `{app.id}`, `{version}`, `{localappdata}`,
/// `{programfiles}`, and `{programdata}`. `~` expands to the user's home.
/// Unknown tokens are rejected so a literal `{...}` folder can never be
/// created on disk.
pub fn expand_install_root(
    path: impl AsRef<Path>,
    app_id: &str,
    version: &Version,
) -> Result<PathBuf> {
    let text = path.as_ref().to_string_lossy().into_owned();
    let mut expanded = text
        .replace("{app.id}", app_id)
        .replace("{version}", &version.to_string());
    // Resolve each remaining token lazily so roots that do not reference a
    // well-known folder do not fail just because that folder is unavailable.
    for token in ["{localappdata}", "{programfiles}", "{programdata}"] {
        if !expanded.contains(token) {
            continue;
        }
        let resolved = match token {
            "{localappdata}" => local_app_data()?,
            "{programfiles}" => program_files()?,
            _ => program_data()?,
        }
        .to_string_lossy()
        .into_owned();
        expanded = expanded.replace(token, &resolved);
    }
    if expanded.contains('{') || expanded.contains('}') {
        return Err(Error::Validation(format!(
            "installation root contains an unknown token: {expanded}"
        )));
    }
    expand_user_path(&expanded)
}

pub fn expand_user_path(path: impl AsRef<Path>) -> Result<PathBuf> {
    let path = path.as_ref();
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or_else(|| Error::message("home directory is not available"))?;
        return Ok(PathBuf::from(home).join(rest));
    }
    if text == "~" {
        return std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or_else(|| Error::message("home directory is not available"));
    }
    Ok(path.to_path_buf())
}

pub fn expand_tokens(
    value: &str,
    root: &Path,
    version: &Version,
    arch: crate::Architecture,
) -> String {
    value
        .replace("{app}", &root.to_string_lossy())
        .replace("{version}", &version.to_string())
        .replace("{arch}", arch.label())
        .replace(
            "{localappdata}",
            &local_app_data()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
        .replace(
            "{programdata}",
            &program_data()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
        .replace(
            "{programfiles}",
            &program_files()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
        )
        .replace(['\\', '/'], std::path::MAIN_SEPARATOR_STR)
}

pub fn safe_file_name(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric()
                || character == '-'
                || character == '_'
                || character == '.'
            {
                character
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_backup_paths_distinguish_exact_windows_identities() {
        use std::collections::BTreeSet;
        let paths = InstallPaths::resolve(
            InstallScope::PerUser,
            "fixture",
            None,
            &Version::parse("2.0.0").unwrap(),
        )
        .unwrap();
        let spellings = ["1.2.3-rc.1", "1.2.3+rc.1", "1.2.3+RC.1", "1.2.3.0+rc.1"];
        let buckets = spellings.map(|text| paths.version_backup(&Version::parse(text).unwrap()));
        assert_eq!(
            buckets
                .iter()
                .map(|p| p.to_string_lossy().to_ascii_lowercase())
                .collect::<BTreeSet<_>>()
                .len(),
            spellings.len()
        );
        // Build strings from the permissive historical parser cannot
        // inject extra components or exceed the fixed path component size.
        let unsafe_build = Version::parse(r"1.2.3+../../something").unwrap();
        let bucket = paths.version_backup(&unsafe_build);
        assert_eq!(bucket.parent(), Some(paths.backup_generations().as_ref()));
        assert_eq!(bucket.file_name().unwrap().len(), 64);
    }

    #[test]
    fn install_root_expansion_expands_known_tokens() {
        let version = Version::parse("1.2.3").unwrap();
        let local = local_app_data().expect("local app data");
        let expanded = expand_install_root("{localappdata}/Programs/{app.id}", "demo", &version)
            .expect("expand");
        assert!(
            expanded.starts_with(&local),
            "expanded root must stay below the token root: {expanded:?}"
        );
        assert!(expanded
            .to_string_lossy()
            .replace('\\', "/")
            .ends_with("Programs/demo"));

        let versioned = expand_install_root("{localappdata}/demo/{version}", "demo", &version)
            .expect("expand version");
        assert!(versioned.to_string_lossy().contains("1.2.3"));
    }

    #[test]
    fn install_root_expansion_rejects_unknown_tokens() {
        let version = Version::parse("1.2.3").unwrap();
        assert!(expand_install_root("{bogus}/app", "demo", &version).is_err());
        assert!(expand_install_root("{app.name}/app", "demo", &version).is_err());
        // Plain (token-free) roots pass through unchanged.
        let plain = expand_install_root("relative/demo", "demo", &version).expect("plain");
        assert_eq!(plain, PathBuf::from("relative/demo"));
    }

    #[test]
    fn token_expansion_is_deterministic() {
        let version = Version::parse("1.2.3").unwrap();
        assert_eq!(
            expand_tokens(
                "{app}\\{version}\\{arch}",
                Path::new("C:/Demo"),
                &version,
                crate::Architecture::X64
            ),
            "C:/Demo/1.2.3/x64".replace('/', std::path::MAIN_SEPARATOR_STR)
        );
    }
}

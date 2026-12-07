use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::archive::{read_overlay, ArchiveReader, OverlayInfo};
use crate::manifest::PackageManifest;
use crate::{Error, Result, Version};

#[derive(Debug, Clone)]
pub struct LocalUpdate {
    pub path: PathBuf,
    pub manifest: PackageManifest,
    pub overlay: OverlayInfo,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub available_version: Option<String>,
    pub update_path: Option<PathBuf>,
    pub trusted: bool,
    pub delta_available: bool,
}

pub fn scan_local_feed(
    feed: &Path,
    current: &Version,
    channel: &str,
    trusted_keys: &[[u8; 32]],
) -> Result<Option<LocalUpdate>> {
    let mut candidates = Vec::new();
    for entry in std::fs::read_dir(feed).map_err(|source| Error::Io {
        path: feed.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| Error::Io {
            path: feed.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        if !path
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.eq_ignore_ascii_case("exe") || value.eq_ignore_ascii_case("awpkg"))
            .unwrap_or(false)
        {
            continue;
        }
        let Ok(overlay) = read_overlay(&path) else {
            continue;
        };
        let Ok(trusted) = overlay.verify_signature(trusted_keys) else {
            continue;
        };
        if !trusted_keys.is_empty() && !trusted {
            continue;
        }
        let Ok(reader) = ArchiveReader::open_overlay(&path, &overlay) else {
            continue;
        };
        if reader.manifest().package.id.is_empty() {
            continue;
        }
        let manifest = reader.manifest().clone();
        if (manifest.update.channel.is_empty() || manifest.update.channel == channel)
            && manifest.package.version > *current
        {
            candidates.push(LocalUpdate {
                path,
                manifest,
                overlay,
            });
        }
    }
    candidates.sort_by(|left, right| {
        right
            .manifest
            .package
            .version
            .cmp(&left.manifest.package.version)
    });
    Ok(candidates.into_iter().next())
}

pub fn check_local_feed(
    feed: &Path,
    current: &Version,
    channel: &str,
    trusted_keys: &[[u8; 32]],
) -> Result<UpdateCheckResult> {
    let update = scan_local_feed(feed, current, channel, trusted_keys)?;
    Ok(UpdateCheckResult {
        current_version: current.to_string(),
        available_version: update
            .as_ref()
            .map(|item| item.manifest.package.version.to_string()),
        update_path: update.map(|item| item.path),
        trusted: !trusted_keys.is_empty(),
        delta_available: false,
    })
}

pub fn newest_backup(directory: &Path, current: &Version) -> Result<Option<(Version, PathBuf)>> {
    let mut versions = BTreeMap::new();
    if !directory.exists() {
        return Ok(None);
    }
    for entry in std::fs::read_dir(directory).map_err(|source| Error::Io {
        path: directory.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| Error::Io {
            path: directory.to_path_buf(),
            source,
        })?;
        if entry.path().is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                let normalized = name.replace('_', "-");
                if let Ok(version) = Version::parse(&normalized) {
                    if version < *current {
                        versions.insert(version, entry.path());
                    }
                }
            }
        }
    }
    Ok(versions.into_iter().next_back())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_selection_never_rolls_forward() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("1.0.0")).unwrap();
        std::fs::create_dir(temp.path().join("2.0.0")).unwrap();
        let selected = newest_backup(temp.path(), &Version::parse("1.5.0").unwrap()).unwrap();
        assert_eq!(selected.unwrap().0, Version::parse("1.0.0").unwrap());
    }
}

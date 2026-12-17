//! Ownership checks for the narrow native AppWrap uninstall path.
//! A signed manifest is not proof that every file in the target is ours.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use appwrap_core::archive::{payload_archive_path, ArchiveReader, PAYLOAD_PREFIX};
use appwrap_core::error::IoContext;
use appwrap_core::integrity::sha256_file;
use appwrap_core::planner::InstallPlan;
use appwrap_core::{Error, Result};

const MAX_ENTRIES: usize = 30_000;
const MAX_DEPTH: usize = 48;
const REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SignedFile {
    pub(crate) size: u64,
    pub(crate) sha256: [u8; 32],
}

#[derive(Debug)]
pub(crate) struct OwnershipProof {
    /// Paths relative to the verified install root, never to a link target.
    pub(crate) files: Vec<(String, SignedFile)>,
    /// Child directories before parents, including the root itself.
    pub(crate) directories: Vec<PathBuf>,
    pub(crate) retained: Vec<PathBuf>,
}

pub(crate) fn build_inventory(
    plan: &InstallPlan,
    reader: &ArchiveReader,
) -> Result<BTreeMap<String, SignedFile>> {
    let app_prefix = format!("{PAYLOAD_PREFIX}app/");
    let selected = plan
        .files
        .iter()
        .map(|file| {
            let packaged = payload_archive_path(&file.destination)?;
            let relative = packaged
                .strip_prefix(&app_prefix)
                .ok_or_else(|| unverifiable("a legacy or external payload path"))?
                .to_owned();
            Ok((packaged, relative))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut verified = BTreeMap::new();
    for item in &reader.metadata.entries {
        let Some(relative) = selected.get(&item.path) else {
            continue;
        };
        let entry = SignedFile {
            size: item.full_size,
            sha256: item.file_hash,
        };
        if verified
            .insert(relative.clone(), entry)
            .is_some_and(|old| old != entry)
        {
            return Err(unverifiable(
                "the signed package has conflicting file records",
            ));
        }
    }
    if verified.len() != selected.len() || verified.is_empty() {
        return Err(unverifiable(
            "the signed package does not list the installed files",
        ));
    }
    Ok(verified)
}

pub(crate) fn inspect(
    root: &Path,
    inventory: &BTreeMap<String, SignedFile>,
    retention: &Retention,
) -> Result<OwnershipProof> {
    let meta = fs::symlink_metadata(root).context(root)?;
    if !meta.is_dir() || is_reparse(&meta) {
        return Err(unverifiable(
            "the install folder is not a regular directory",
        ));
    }
    let mut dirs = BTreeSet::new();
    for file in inventory.keys() {
        let mut tail = file.as_str();
        while let Some((parent, _)) = tail.rsplit_once('/') {
            dirs.insert(parent);
            tail = parent;
        }
    }
    let mut proof = OwnershipProof {
        files: Vec::new(),
        directories: Vec::new(),
        retained: Vec::new(),
    };
    for relative in inventory.keys() {
        let head = relative
            .split('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if retention.directories.contains(&head) || retention.legacy_files.contains(&head) {
            return Err(unverifiable("signed payload overlaps retained data"));
        }
    }
    let mut examined = 0;
    let walk = Walk {
        root,
        inventory,
        dirs,
        retention,
    };
    walk.visit("", 0, &mut examined, &mut proof)?;
    if proof.files.is_empty() {
        return Err(unverifiable("no installed file matches the signed package"));
    }
    proof.files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(proof)
}

#[derive(Default)]
pub(crate) struct Retention {
    pub(crate) directories: BTreeSet<String>,
    pub(crate) legacy_files: BTreeSet<String>,
}

struct Walk<'a> {
    root: &'a Path,
    inventory: &'a BTreeMap<String, SignedFile>,
    dirs: BTreeSet<&'a str>,
    retention: &'a Retention,
}
impl Walk<'_> {
    fn visit(
        &self,
        relative: &str,
        depth: usize,
        examined: &mut usize,
        proof: &mut OwnershipProof,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(unverifiable(
                "the install folder exceeds the inspection depth",
            ));
        }
        let directory = if relative.is_empty() {
            self.root.to_path_buf()
        } else {
            appwrap_core::archive::safe_join(self.root, relative)?
        };
        let meta = fs::symlink_metadata(&directory).context(&directory)?;
        if !meta.is_dir() || is_reparse(&meta) {
            return Err(unverifiable("a folder is not a regular directory"));
        }
        for entry in fs::read_dir(&directory).context(&directory)? {
            let entry = entry.context(&directory)?;
            *examined += 1;
            if *examined > MAX_ENTRIES {
                return Err(unverifiable(
                    "the install folder contains too many entries to verify",
                ));
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| unverifiable("an installed file name is not valid Unicode"))?;
            let key = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            let path = appwrap_core::archive::safe_join(self.root, &key)?;
            let metadata = fs::symlink_metadata(&path).context(&path)?;
            if is_reparse(&metadata) {
                return Err(unverifiable(&format!(
                    "'{key}' is a link or Windows placeholder"
                )));
            }
            if relative.is_empty() {
                let lower = key.to_ascii_lowercase();
                let retain_dir = self.retention.directories.contains(&lower);
                let retain_file = self.retention.legacy_files.contains(&lower);
                if retain_dir || retain_file {
                    if (retain_dir && !metadata.is_dir()) || (retain_file && !metadata.is_file()) {
                        return Err(unverifiable(&format!(
                            "retained entry '{key}' has the wrong type"
                        )));
                    }
                    proof.retained.push(path);
                    continue;
                }
            }
            if metadata.is_dir() {
                if !self.dirs.contains(key.as_str()) {
                    return Err(unverifiable(&format!("'{key}' is not a package folder")));
                }
                self.visit(&key, depth + 1, examined, proof)?;
            } else {
                let signed = self.inventory.get(&key).ok_or_else(|| {
                    unverifiable(&format!("'{key}' is not listed in the signed package"))
                })?;
                verify_file(&path, &key, *signed)?;
                proof.files.push((key, *signed));
            }
        }
        if !relative.is_empty() || proof.retained.is_empty() {
            proof.directories.push(directory);
        }
        Ok(())
    }
}

pub(crate) fn verify_file(path: &Path, relative: &str, signed: SignedFile) -> Result<()> {
    let metadata = fs::symlink_metadata(path).context(path)?;
    if !metadata.is_file()
        || is_reparse(&metadata)
        || metadata.len() != signed.size
        || sha256_file(path)? != signed.sha256
    {
        return Err(unverifiable(&format!(
            "'{relative}' does not match the original package file"
        )));
    }
    Ok(())
}

pub(crate) fn is_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink() || meta.file_attributes() & REPARSE_POINT != 0
}

fn unverifiable(reason: &str) -> Error {
    Error::Validation(format!(
        "AppWrap stopped uninstall before removing files: {reason}. Keep these files and review the install folder before you try again."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_named_toplevel_directories_without_visiting_them() {
        let owned = std::env::temp_dir().join(format!(
            "appwrap-retention-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&owned).unwrap();
        let root = owned.as_path();
        let data = root.join("Data");
        fs::create_dir(&data).unwrap();
        let mut child = data.clone();
        // Deeper than walk's inspection depth; this subtree is not ours.
        for _ in 0..52 {
            child.push("a");
        }
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("user.txt"), b"keep").unwrap();
        fs::write(root.join("app.txt"), b"app").unwrap();
        fs::write(root.join("install.json"), b"old settings").unwrap();
        let signed = SignedFile {
            size: 3,
            sha256: appwrap_core::integrity::sha256(b"app"),
        };
        let inventory = BTreeMap::from([("app.txt".into(), signed)]);
        let retention = Retention {
            directories: BTreeSet::from(["data".into()]),
            legacy_files: BTreeSet::from(["install.json".into()]),
        };
        let proof = inspect(root, &inventory, &retention).unwrap();
        assert_eq!(proof.files, [("app.txt".into(), signed)]);
        assert_eq!(proof.retained.len(), 2);
        assert!(proof.directories.is_empty());
        assert_eq!(fs::read(child.join("user.txt")).unwrap(), b"keep");
        let overlap = BTreeMap::from([("DATA/app.txt".into(), signed)]);
        assert!(inspect(root, &overlap, &retention).is_err());
        fs::write(root.join("unrelated"), b"keep").unwrap();
        assert!(inspect(root, &inventory, &retention).is_err());
        assert_eq!(fs::read(root.join("app.txt")).unwrap(), b"app");
        assert_eq!(
            fs::read(root.join("install.json")).unwrap(),
            b"old settings"
        );
        fs::remove_file(child.join("user.txt")).unwrap();
        while child != data {
            fs::remove_dir(&child).unwrap();
            assert!(child.pop());
        }
        fs::remove_dir(data).unwrap();
        for name in ["unrelated", "app.txt", "install.json"] {
            fs::remove_file(root.join(name)).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn refuses_extra_and_modified_files_and_leaves_all_bytes_intact() {
        let root = std::env::temp_dir().join(format!(
            "appwrap-ownership-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let installed = root.join("app.txt");
        let personal = root.join("personal.txt");
        let original = b"verified package file";
        fs::write(&installed, original).unwrap();
        let signed = SignedFile {
            size: original.len() as u64,
            sha256: appwrap_core::integrity::sha256(original),
        };
        let inventory = BTreeMap::from([("app.txt".into(), signed)]);
        let verified = inspect(&root, &inventory, &Retention::default()).unwrap();
        assert_eq!(verified.files, [("app.txt".into(), signed)]);
        assert_eq!(verified.directories.as_slice(), std::slice::from_ref(&root));

        fs::write(&personal, b"user notes").unwrap();
        let error = inspect(&root, &inventory, &Retention::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("personal.txt"));
        assert_eq!(fs::read(&personal).unwrap(), b"user notes");
        assert_eq!(fs::read(&installed).unwrap(), original);
        fs::remove_file(&personal).unwrap();

        let changed = vec![b'X'; original.len()];
        fs::write(&installed, &changed).unwrap();
        let error = inspect(&root, &inventory, &Retention::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("does not match"));
        assert_eq!(fs::read(&installed).unwrap(), changed);
        fs::remove_file(&installed).unwrap();
        fs::remove_dir(&root).unwrap();
    }
}

//! Windows retained-folder admission proof, independent of installation.
//!
//! This prerequisite is exercised in native tests only. Do not use it to
//! enter the general installer: that path can still back up or recursively
//! remove a root. A later retained-only transaction needs a separate checked
//! receipt and handle-bound writes and recovery.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Component, Path, PathBuf};

use appwrap_core::{error::IoContext, Error, Result};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ,
};

const MAX_ENTRIES: usize = 18;
const MAX_DEPTH: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryKind {
    Directory,
    LegacyFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    volume: u32,
    index: u64,
}

struct HeldEntry {
    path: PathBuf,
    file: File,
    kind: EntryKind,
    identity: Identity,
}

impl HeldEntry {
    fn open(path: &Path, kind: EntryKind) -> Result<Self> {
        // Deny write and delete access to this object for the life of the
        // proof. Attribute-only opens do not enforce share denial on Windows.
        // FILE_READ_DATA makes these sharing rules apply. No read is made.
        // Open each ancestor first; the flag only opens the final link itself.
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_READ_DATA)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .context(path)?;
        let identity = Self::inspect(&file, kind, path)?;
        Ok(Self {
            path: path.to_owned(),
            file,
            kind,
            identity,
        })
    }

    fn inspect(file: &File, kind: EntryKind, path: &Path) -> Result<Identity> {
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(std::io::Error::last_os_error()).context(path);
        }
        let directory = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || directory != (kind == EntryKind::Directory)
            || (!directory && info.nNumberOfLinks != 1)
            || index == 0
        {
            return Err(refuse(
                "an entry is linked, changed, or has an unexpected type",
            ));
        }
        Ok(Identity {
            volume: info.dwVolumeSerialNumber,
            index,
        })
    }

    fn recheck(&self) -> Result<()> {
        let identity = Self::inspect(&self.file, self.kind, &self.path)?;
        let named = Self::open(&self.path, self.kind)?;
        if identity != self.identity || named.identity != self.identity {
            return Err(refuse("a verified directory or entry changed identity"));
        }
        Ok(())
    }
}

struct RetainedDirectoryProof {
    root: PathBuf,
    ancestors: Vec<HeldEntry>,
    entries: BTreeMap<String, HeldEntry>,
}

impl RetainedDirectoryProof {
    fn hold(
        root: &Path,
        exact_default_root: &Path,
        approved: &BTreeMap<String, EntryKind>,
    ) -> Result<Self> {
        if !root.is_absolute()
            || root != exact_default_root
            || approved.is_empty()
            || approved.len() > MAX_ENTRIES
            || !approved.values().any(|kind| *kind == EntryKind::Directory)
        {
            return Err(refuse(
                "the folder is not the exact expected retained location",
            ));
        }
        // This narrow pilot accepts a normal, absolute drive path only.
        // In particular, reject normalizable dot paths before opening one.
        let mut parts = root.components();
        if !matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
            || !matches!(parts.next(), Some(Component::RootDir))
            || !parts.all(|part| matches!(part, Component::Normal(_)))
            || root.components().collect::<PathBuf>().as_os_str() != root.as_os_str()
        {
            return Err(refuse(
                "the retained path is not a plain absolute drive path",
            ));
        }
        let paths: Vec<_> = root.ancestors().filter(|path| path.has_root()).collect();
        if paths.len() < 3 || paths.len() > MAX_DEPTH {
            return Err(refuse("the retained path exceeds the supported depth"));
        }
        let mut ancestors = Vec::with_capacity(paths.len());
        for path in paths.into_iter().rev() {
            ancestors.push(HeldEntry::open(path, EntryKind::Directory)?);
        }
        let mut entries = BTreeMap::new();
        for (name, kind) in Self::list(root, approved)? {
            entries.insert(name.clone(), HeldEntry::open(&root.join(name), kind)?);
        }
        let proof = Self {
            root: root.to_owned(),
            ancestors,
            entries,
        };
        proof.recheck(approved)?;
        Ok(proof)
    }

    fn list(
        root: &Path,
        approved: &BTreeMap<String, EntryKind>,
    ) -> Result<BTreeMap<String, EntryKind>> {
        let mut seen = BTreeMap::new();
        for row in fs::read_dir(root).context(root)? {
            if seen.len() >= MAX_ENTRIES {
                return Err(refuse("the retained folder contains too many entries"));
            }
            let name = row
                .context(root)?
                .file_name()
                .into_string()
                .map_err(|_| refuse("a retained name is not valid Unicode"))?;
            // The name originates from a single directory entry and is
            // matched exactly. Do not take a path from an uninstall receipt.
            let kind = approved
                .get(&name)
                .ok_or_else(|| refuse("the retained folder contains an unknown entry"))?;
            if seen.insert(name, *kind).is_some() {
                return Err(refuse("the retained folder contains duplicate entries"));
            }
        }
        if &seen != approved {
            return Err(refuse("a retained entry is missing"));
        }
        Ok(seen)
    }

    fn recheck(&self, approved: &BTreeMap<String, EntryKind>) -> Result<()> {
        if approved.len() != self.entries.len() {
            return Err(refuse("the approved retained set changed"));
        }
        for entry in &self.ancestors {
            entry.recheck()?;
        }
        for (name, kind) in Self::list(&self.root, approved)? {
            let entry = self
                .entries
                .get(&name)
                .filter(|entry| entry.kind == kind)
                .ok_or_else(|| refuse("the approved retained set changed"))?;
            entry.recheck()?;
        }
        Ok(())
    }
}

fn refuse(reason: &str) -> Error {
    Error::Validation(format!(
        "AppWrap cannot verify this retained folder: {reason}. Keep its files and review it before retrying."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let name = format!(
                "appwrap-held-retention-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(path.join("app").join("data").join("custom")).unwrap();
            fs::write(
                path.join("app")
                    .join("data")
                    .join("custom")
                    .join("untouched"),
                b"user",
            )
            .unwrap();
            fs::write(path.join("app").join("install.json"), b"old marker").unwrap();
            Self(path)
        }

        fn root(&self) -> PathBuf {
            self.0.join("app")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            // Remove only this test's known entries, not a tree with links.
            let app = self.root();
            let custom = app.join("data").join("custom");
            let _ = fs::remove_file(custom.join("untouched"));
            let _ = fs::remove_dir(custom);
            let _ = fs::remove_file(app.join("late.txt"));
            let _ = fs::remove_file(app.join("install.json"));
            let _ = fs::remove_file(app.join("data"));
            let _ = fs::remove_dir(app.join("data"));
            let _ = fs::remove_dir(app);
            let _ = fs::remove_dir(&self.0);
        }
    }

    fn approved() -> BTreeMap<String, EntryKind> {
        BTreeMap::from([
            ("data".into(), EntryKind::Directory),
            ("install.json".into(), EntryKind::LegacyFile),
        ])
    }

    #[test]
    fn holds_the_root_and_preserves_uninventoried_user_contents() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let proof = RetainedDirectoryProof::hold(&app, &app, &approved()).unwrap();
        let renamed_root = fixture.0.join("renamed");
        if fs::rename(&app, &renamed_root).is_ok() {
            fs::rename(&renamed_root, &app).unwrap();
            panic!("the root rename was not blocked");
        }
        let renamed_data = app.join("renamed");
        if fs::rename(app.join("data"), &renamed_data).is_ok() {
            fs::rename(&renamed_data, app.join("data")).unwrap();
            panic!("the retained directory rename was not blocked");
        }
        assert!(fs::write(app.join("install.json"), b"replacement").is_err());
        proof.recheck(&approved()).unwrap();
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }

    #[test]
    fn refuses_nondefault_unknown_changed_and_missing_entries() {
        let fixture = Fixture::new();
        let app = fixture.root();
        assert!(RetainedDirectoryProof::hold(&app, &fixture.0.join("other"), &approved()).is_err());
        let proof = RetainedDirectoryProof::hold(&app, &app, &approved()).unwrap();
        fs::write(app.join("late.txt"), b"keep").unwrap();
        assert!(proof.recheck(&approved()).is_err());
        assert_eq!(fs::read(app.join("late.txt")).unwrap(), b"keep");
        drop(proof);
        fs::remove_file(app.join("late.txt")).unwrap();
        fs::remove_file(app.join("install.json")).unwrap();
        assert!(RetainedDirectoryProof::hold(&app, &app, &approved()).is_err());
    }

    #[test]
    fn refuses_wrong_type_and_linked_legacy_entry() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let mut wrong_type = approved();
        wrong_type.insert("install.json".into(), EntryKind::Directory);
        assert!(RetainedDirectoryProof::hold(&app, &app, &wrong_type).is_err());
        let link = fixture.0.join("second-name.json");
        fs::hard_link(app.join("install.json"), &link).unwrap();
        assert!(RetainedDirectoryProof::hold(&app, &app, &approved()).is_err());
        fs::remove_file(&link).unwrap();
    }
}

//! Windows retained-folder admission proof, independent of installation.
//!
//! Uninstall uses this module to observe retained entries. Do not use it to
//! enter the general installer: that path can still back up or recursively
//! remove a root. A later retained-only transaction needs a separate checked
//! receipt and handle-bound writes and recovery.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Component, Path, PathBuf};

use appwrap_core::{error::IoContext, Error, Result};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Storage::FileSystem::{
    FileCaseSensitiveInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
    FILE_SHARE_READ,
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    FILE_WRITE_DATA, SYNCHRONIZE,
};

pub(crate) mod recovery;

const MAX_ENTRIES: usize = 18;
const MAX_DEPTH: usize = 48;
#[cfg(test)]
const MAX_PILOT_PAYLOAD: usize = 1024 * 1024;
const MAX_PILOT_FILES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum EntryKind {
    Directory,
    LegacyFile,
    CreatedFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Identity {
    volume: u32,
    index: u64,
}

struct HeldEntry {
    path: PathBuf,
    file: File,
    kind: EntryKind,
    identity: Identity,
    share: u32,
}

impl HeldEntry {
    fn open(path: &Path, kind: EntryKind) -> Result<Self> {
        Self::open_with_share(path, kind, FILE_SHARE_READ)
    }

    fn open_for_publish(path: &Path, kind: EntryKind) -> Result<Self> {
        let share = if kind == EntryKind::Directory {
            FILE_SHARE_READ | windows_sys::Win32::Storage::FileSystem::FILE_SHARE_WRITE
        } else {
            FILE_SHARE_READ
        };
        Self::open_with_share(path, kind, share)
    }

    fn open_with_share(path: &Path, kind: EntryKind, share: u32) -> Result<Self> {
        // Deny write and delete access to this object for the life of the
        // proof. Attribute-only opens do not enforce share denial on Windows.
        // FILE_READ_DATA makes these sharing rules apply. No read is made.
        // Open each ancestor first; the flag only opens the final link itself.
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_READ_DATA)
            .share_mode(share)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .context(path)?;
        let identity = Self::inspect(&file, kind, path)?;
        Ok(Self {
            path: path.to_owned(),
            file,
            kind,
            identity,
            share,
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
        let named = Self::open_with_share(&self.path, self.kind, self.share)?;
        if identity != self.identity || named.identity != self.identity {
            return Err(refuse("a verified directory or entry changed identity"));
        }
        Ok(())
    }
}

/// A narrowly scoped exception for uninstalling a default per-user folder
/// recorded with different ASCII capitalization in its final component.
/// Never infer identity from case folding: Windows directories can be case
/// sensitive. Hold each ordinary ancestor before opening either spelling.
pub(crate) struct DefaultRootCaseProof {
    ancestors: Vec<HeldEntry>,
    installed: HeldEntry,
    expected: HeldEntry,
}

impl DefaultRootCaseProof {
    pub(crate) fn hold(installed: &Path, expected: &Path) -> Result<Self> {
        // Windows accepts both separators in an ordinary drive path. Older
        // manifests can retain forward slashes in receipt/ARP strings. Only
        // normalize those separator code units; do not canonicalize away
        // duplicate separators, dot components, device prefixes or aliases.
        fn ordinary_drive_spelling(path: &Path) -> Option<PathBuf> {
            use std::ffi::OsString;
            use std::os::windows::ffi::{OsStrExt, OsStringExt};
            let spelling = OsString::from_wide(
                &path
                    .as_os_str()
                    .encode_wide()
                    .map(|unit| {
                        if unit == u16::from(b'/') {
                            u16::from(b'\\')
                        } else {
                            unit
                        }
                    })
                    .collect::<Vec<_>>(),
            );
            let normalized = PathBuf::from(spelling);
            let mut parts = normalized.components();
            if !matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
                || !matches!(parts.next(), Some(Component::RootDir))
                || !parts.all(|part| match part {
                    Component::Normal(name) => {
                        let units: Vec<_> = name.encode_wide().collect();
                        !units.contains(&u16::from(b':'))
                            && !units.contains(&0)
                            && !matches!(units.last().copied(), Some(32 | 46))
                    }
                    _ => false,
                })
                || normalized.components().collect::<PathBuf>().as_os_str()
                    != normalized.as_os_str()
            {
                return None;
            }
            Some(normalized)
        }
        let installed_spelling = ordinary_drive_spelling(installed)
            .ok_or_else(|| refuse("the recorded uninstall folder is not a plain drive path"))?;
        let expected_spelling = ordinary_drive_spelling(expected)
            .ok_or_else(|| refuse("the default uninstall folder is not a plain drive path"))?;
        let names_match = installed_spelling
            .file_name()
            .and_then(|leaf| leaf.to_str())
            .zip(expected_spelling.file_name().and_then(|leaf| leaf.to_str()))
            .is_some_and(|(left, right)| {
                left.is_ascii() && right.is_ascii() && left.eq_ignore_ascii_case(right)
            });
        let parent = expected_spelling
            .parent()
            .filter(|parent| {
                installed_spelling
                    .parent()
                    .is_some_and(|installed| installed.as_os_str() == parent.as_os_str())
            })
            .ok_or_else(|| refuse("the uninstall folders do not have the same parent"))?;
        if !names_match {
            return Err(refuse("the uninstall folder is not the default location"));
        }
        let paths: Vec<_> = parent.ancestors().filter(|path| path.has_root()).collect();
        if paths.len() < 2 || paths.len() >= MAX_DEPTH {
            return Err(refuse("the uninstall folder has an unsupported depth"));
        }
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let drive: Vec<u16> = paths
            .last()
            .expect("nonempty drive path")
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        // GetDriveTypeW returns DRIVE_FIXED (3) for a fixed local disk.
        if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3 {
            return Err(refuse("the uninstall folder is not on a fixed local drive"));
        }
        let mut ancestors = Vec::with_capacity(paths.len());
        for path in paths.into_iter().rev() {
            ancestors.push(HeldEntry::open_for_publish(path, EntryKind::Directory)?);
        }
        Self::check_parent(&ancestors.last().expect("parent directory held").file)?;
        let installed = HeldEntry::open_for_publish(installed, EntryKind::Directory)?;
        let expected = HeldEntry::open_for_publish(expected, EntryKind::Directory)?;
        let proof = Self {
            ancestors,
            installed,
            expected,
        };
        if proof.installed.identity != proof.expected.identity {
            return Err(refuse("the two uninstall paths name different folders"));
        }
        Ok(proof)
    }

    fn check_parent(parent: &File) -> Result<()> {
        // FileCaseSensitiveInfo returns FILE_CASE_SENSITIVE_INFO (one
        // Windows ULONG). Unknown flags or an unsuccessful query fail closed.
        let mut flags = 0u32;
        if unsafe {
            GetFileInformationByHandleEx(
                parent.as_raw_handle(),
                FileCaseSensitiveInfo,
                std::ptr::from_mut(&mut flags).cast(),
                size_of::<u32>() as u32,
            )
        } == 0
            || flags != 0
        {
            return Err(refuse(
                "the uninstall parent is not confirmed case insensitive",
            ));
        }
        Ok(())
    }

    pub(crate) fn recheck(&self) -> Result<()> {
        for ancestor in &self.ancestors {
            ancestor.recheck()?;
        }
        Self::check_parent(&self.ancestors.last().expect("parent directory held").file)?;
        self.installed.recheck()?;
        self.expected.recheck()
    }
}

struct RetainedDirectoryProof {
    root: PathBuf,
    ancestors: Vec<HeldEntry>,
    entries: BTreeMap<String, HeldEntry>,
}

// This is the filesystem part of the binding, not a receipt or authority.
// Always obtain it from live handles and independently approved entry names.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetainedObservation {
    exact_default_root: PathBuf,
    parent: Identity,
    root: Identity,
    entries: BTreeMap<String, (EntryKind, Identity)>,
}

impl RetainedDirectoryProof {
    fn observe(&self, approved: &BTreeMap<String, EntryKind>) -> Result<RetainedObservation> {
        self.observe_with_created(approved, &BTreeSet::new())
    }

    fn observe_with_created(
        &self,
        approved: &BTreeMap<String, EntryKind>,
        created: &BTreeSet<&str>,
    ) -> Result<RetainedObservation> {
        self.recheck_with_created(approved, created)?;
        let [.., parent, root] = &self.ancestors[..] else {
            return Err(refuse("the retained location has no verified parent"));
        };
        let mut identities = BTreeSet::from([parent.identity.index, root.identity.index]);
        if identities.len() != 2 || parent.identity.volume != root.identity.volume {
            return Err(refuse(
                "the retained parent and root identities are inconsistent",
            ));
        }
        let mut entries = BTreeMap::new();
        for (name, entry) in &self.entries {
            if entry.identity.volume != root.identity.volume
                || !identities.insert(entry.identity.index)
            {
                return Err(refuse(
                    "a retained entry does not have a distinct local identity",
                ));
            }
            entries.insert(name.clone(), (entry.kind, entry.identity));
        }
        Ok(RetainedObservation {
            exact_default_root: self.root.clone(),
            parent: parent.identity,
            root: root.identity,
            entries,
        })
    }

    fn hold_matching(
        root: &Path,
        exact_default_root: &Path,
        approved: &BTreeMap<String, EntryKind>,
        expected: &RetainedObservation,
    ) -> Result<Self> {
        let proof = Self::hold(root, exact_default_root, approved)?;
        if proof.observe(approved)? != *expected {
            return Err(refuse(
                "the retained location no longer matches the verified removal",
            ));
        }
        Ok(proof)
    }

    fn hold(
        root: &Path,
        exact_default_root: &Path,
        approved: &BTreeMap<String, EntryKind>,
    ) -> Result<Self> {
        let proof = Self::hold_entries(root, exact_default_root, approved)?;
        proof.recheck(approved)?;
        Ok(proof)
    }

    fn hold_entries(
        root: &Path,
        exact_default_root: &Path,
        approved: &BTreeMap<String, EntryKind>,
    ) -> Result<Self> {
        Self::hold_entries_with(root, exact_default_root, approved, HeldEntry::open)
    }

    fn hold_entries_with(
        root: &Path,
        exact_default_root: &Path,
        approved: &BTreeMap<String, EntryKind>,
        open_dir: impl Fn(&Path, EntryKind) -> Result<HeldEntry>,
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
            ancestors.push(open_dir(path, EntryKind::Directory)?);
        }
        let mut entries = BTreeMap::new();
        for (name, kind) in approved {
            entries.insert(name.clone(), HeldEntry::open(&root.join(name), *kind)?);
        }
        Ok(Self {
            root: root.to_owned(),
            ancestors,
            entries,
        })
    }

    fn list(
        root: &Path,
        approved: &BTreeMap<String, EntryKind>,
        created_names: &BTreeSet<&str>,
    ) -> Result<BTreeMap<String, EntryKind>> {
        let mut seen = BTreeMap::new();
        let mut saw_created = BTreeSet::new();
        for row in fs::read_dir(root).context(root)? {
            let name = row
                .context(root)?
                .file_name()
                .into_string()
                .map_err(|_| refuse("a retained name is not valid Unicode"))?;
            // The name originates from a single directory entry and is
            // matched exactly. Do not take a path from an uninstall receipt.
            if let Some(&expected) = created_names.get(name.as_str()) {
                if !saw_created.insert(expected) {
                    return Err(refuse("the new file name appeared twice"));
                }
                continue;
            }
            if seen.len() >= MAX_ENTRIES {
                return Err(refuse("the retained folder contains too many entries"));
            }
            let kind = approved
                .get(&name)
                .ok_or_else(|| refuse("the retained folder contains an unknown entry"))?;
            if seen.insert(name, *kind).is_some() {
                return Err(refuse("the retained folder contains duplicate entries"));
            }
        }
        if &seen != approved || &saw_created != created_names {
            return Err(refuse("a retained entry is missing"));
        }
        Ok(seen)
    }

    fn recheck(&self, approved: &BTreeMap<String, EntryKind>) -> Result<()> {
        self.recheck_with_created(approved, &BTreeSet::new())
    }

    fn recheck_with_created(
        &self,
        approved: &BTreeMap<String, EntryKind>,
        created_names: &BTreeSet<&str>,
    ) -> Result<()> {
        if approved.len() != self.entries.len() {
            return Err(refuse("the approved retained set changed"));
        }
        for entry in &self.ancestors {
            entry.recheck()?;
        }
        for (name, kind) in Self::list(&self.root, approved, created_names)? {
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

/// Handles span the real removal. Exported evidence is diagnostic only.
pub(crate) struct RemovalObservation {
    proof: RetainedDirectoryProof,
    approved: BTreeMap<String, EntryKind>,
}

impl RemovalObservation {
    pub(crate) fn begin(
        root: &Path,
        default_root: &Path,
        retained: &[PathBuf],
        declared: &crate::uninstall_ownership::Retention,
    ) -> Result<Self> {
        let mut approved = BTreeMap::new();
        for entry in retained {
            let name = entry
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|_| entry.parent() == Some(root))
                .ok_or_else(|| refuse("a retained entry is not an immediate child"))?;
            let lower = name.to_ascii_lowercase();
            let kind = match (
                declared.directories.contains(&lower),
                declared.legacy_files.contains(&lower),
            ) {
                (true, false) => EntryKind::Directory,
                (false, true) => EntryKind::LegacyFile,
                _ => return Err(refuse("a retained entry has no unique declaration")),
            };
            if approved.insert(name.to_owned(), kind).is_some() {
                return Err(refuse("a retained entry is duplicated"));
            }
        }
        let proof = RetainedDirectoryProof::hold_entries(root, default_root, &approved)?;
        Ok(Self { proof, approved })
    }

    pub(crate) fn finish(self) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(self.proof.observe(&self.approved)?)?)
    }
}

/// Lock a normal local path and its ancestors against redirect or replacement.
pub(crate) struct HeldLocation(Vec<HeldEntry>);

impl HeldLocation {
    pub(crate) fn open(path: &Path, directory: bool) -> Result<Self> {
        Self::open_with(path, directory, HeldEntry::open)
    }

    pub(crate) fn open_for_publish(path: &Path, directory: bool) -> Result<Self> {
        Self::open_with(path, directory, HeldEntry::open_for_publish)
    }

    fn open_with(
        path: &Path,
        directory: bool,
        open_entry: impl Fn(&Path, EntryKind) -> Result<HeldEntry>,
    ) -> Result<Self> {
        let mut parts = path.components();
        if !matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
            || !matches!(parts.next(), Some(Component::RootDir))
            || !parts.all(|part| matches!(part, Component::Normal(_)))
            || path.components().collect::<PathBuf>().as_os_str() != path.as_os_str()
        {
            return Err(refuse("a pilot path is not a regular absolute drive path"));
        }
        let paths: Vec<_> = path.ancestors().filter(|part| part.has_root()).collect();
        if paths.len() < 2 || paths.len() > MAX_DEPTH {
            return Err(refuse("a pilot path is outside the supported depth"));
        }
        let entries = paths
            .into_iter()
            .rev()
            .map(|part| {
                open_entry(
                    part,
                    if !directory && part == path {
                        EntryKind::LegacyFile
                    } else {
                        EntryKind::Directory
                    },
                )
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self(entries))
    }

    pub(crate) fn recheck(&self) -> Result<()> {
        self.0.iter().try_for_each(HeldEntry::recheck)
    }

    pub(crate) fn read_small(self, limit: u64) -> Result<Vec<u8>> {
        self.recheck()?;
        let Some(entry) = self.0.last() else {
            return Err(refuse("missing held file"));
        };
        let mut data = Vec::new();
        (&entry.file)
            .take(limit + 1)
            .read_to_end(&mut data)
            .context(&entry.path)?;
        if data.len() as u64 > limit {
            return Err(refuse("the evidence is too large"));
        }
        Ok(data)
    }
}

pub(crate) struct StateFile(HeldPayload);

impl StateFile {
    pub(crate) fn create(path: PathBuf) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .access_mode(
                FILE_WRITE_DATA | FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE | DELETE,
            )
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .context(&path)?;
        let identity = HeldEntry::inspect(&file, EntryKind::CreatedFile, &path)?;
        Ok(Self(HeldPayload {
            path,
            file,
            identity: Some(identity),
        }))
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.0.file.write_all(bytes).context(&self.0.path)?;
        self.0.file.sync_all().context(&self.0.path)
    }

    /// Read this same create-new, exclusively held object back before
    /// releasing a distinct guarded transaction marker.
    pub(crate) fn attest(
        &mut self,
        expected: &[u8],
    ) -> Result<appwrap_core::journal::ShortcutFileIdentity> {
        use std::io::{Seek, SeekFrom};
        let identity = HeldEntry::inspect(&self.0.file, EntryKind::CreatedFile, &self.0.path)?;
        if Some(identity) != self.0.identity
            || self.0.file.metadata().context(&self.0.path)?.len() != expected.len() as u64
        {
            return Err(refuse("the held state record identity or length differs"));
        }
        self.0.file.seek(SeekFrom::Start(0)).context(&self.0.path)?;
        let mut actual = Vec::new();
        (&mut self.0.file)
            .take(expected.len() as u64 + 1)
            .read_to_end(&mut actual)
            .context(&self.0.path)?;
        if actual != expected {
            return Err(refuse("the held state record bytes differ"));
        }
        Ok(appwrap_core::journal::ShortcutFileIdentity {
            volume: identity.volume,
            index: identity.index,
            sha256: appwrap_core::integrity::sha256_hex(&actual),
        })
    }

    pub(crate) fn remove(self) -> Result<()> {
        remove_held_payload(&self.0)
    }
}

fn approved_observation(
    expected: &RetainedObservation,
    allowed: &crate::uninstall_ownership::Retention,
) -> Result<BTreeMap<String, EntryKind>> {
    let mut names = BTreeSet::new();
    let mut approved = BTreeMap::new();
    for (name, (kind, _)) in &expected.entries {
        let lower = name.to_ascii_lowercase();
        validate_leaf(&BTreeMap::new(), name)?;
        let allowed = match kind {
            EntryKind::Directory => allowed.directories.contains(&lower),
            EntryKind::LegacyFile => allowed.legacy_files.contains(&lower),
            EntryKind::CreatedFile => false,
        };
        if !allowed || !names.insert(lower) {
            return Err(refuse(
                "the observation lists an unsupported retained entry",
            ));
        }
        approved.insert(name.clone(), *kind);
    }
    Ok(approved)
}

pub(crate) fn write_installed_payload(
    root: &Path,
    expected: serde_json::Value,
    allowed: &crate::uninstall_ownership::Retention,
    reader: &mut appwrap_core::archive::ArchiveReader,
    inventory: &BTreeMap<String, SignedFile>,
    marker_path: PathBuf,
    finish: impl FnOnce() -> Result<()>,
) -> Result<StateFile> {
    use appwrap_core::archive::PAYLOAD_PREFIX;
    let expected: RetainedObservation = serde_json::from_value(expected)?;
    let approved = approved_observation(&expected, allowed)?;
    let proof = RetainedDirectoryProof::hold_matching(root, root, &approved, &expected)?;
    let files: Vec<_> = inventory
        .iter()
        .map(|(name, signed)| (name.as_str(), *signed))
        .collect();
    validate_batch(&approved, &files)?;
    let mut marker = StateFile::create(marker_path)?;
    marker.write(b"retained-install-incomplete-v1\n")?;
    create_verified_batch(
        &proof,
        &approved,
        &files,
        |index, entry, _| {
            let (name, signed) = files[index];
            reader.copy_file_verified(
                &format!("{PAYLOAD_PREFIX}app/{name}"),
                None,
                signed.size,
                signed.sha256,
                &mut entry.file,
            )
        },
        &mut |_, _| Ok(()),
        finish,
    )?;
    Ok(marker)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CreatePoint {
    BeforeCreate,
    BeforeOpen,
    AfterCreate,
    #[cfg(test)]
    AfterPrefix,
    AfterWrite,
}

type SignedFile = crate::uninstall_ownership::SignedFile;

#[cfg(test)]
struct PilotPayload<'a> {
    name: &'a str,
    contents: &'a [u8],
    signed: SignedFile,
}

struct HeldPayload {
    path: PathBuf,
    file: File,
    identity: Option<Identity>,
}

#[cfg(test)]
fn validate_payload(
    approved: &BTreeMap<String, EntryKind>,
    payload: &PilotPayload<'_>,
) -> Result<()> {
    let PilotPayload {
        name,
        contents,
        signed,
    } = payload;
    validate_leaf(approved, name)?;
    if contents.len() > MAX_PILOT_PAYLOAD
        || contents.len() as u64 != signed.size
        || appwrap_core::integrity::sha256(contents) != signed.sha256
    {
        return Err(refuse("the fixture payload size or digest is unsupported"));
    }
    Ok(())
}

fn validate_leaf(approved: &BTreeMap<String, EntryKind>, name: &str) -> Result<()> {
    let upper = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if name.len() > 128
        || !name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        || matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
        || approved.keys().any(|old| old.eq_ignore_ascii_case(name))
    {
        return Err(refuse("the payload leaf name is unsupported"));
    }
    Ok(())
}

#[cfg(test)]
fn add_one_payload(
    proof: &RetainedDirectoryProof,
    approved: &BTreeMap<String, EntryKind>,
    name: &str,
    contents: &[u8],
    signed: SignedFile,
    mut hook: impl FnMut(CreatePoint) -> Result<()>,
) -> Result<()> {
    add_payload_batch(
        proof,
        approved,
        &[PilotPayload {
            name,
            contents,
            signed,
        }],
        |_, point| hook(point),
    )
}

/// Test-only, process-local transaction. The original root is never a
/// rollback target. Handles stay exclusive until the whole batch passes.
#[cfg(test)]
fn add_payload_batch(
    proof: &RetainedDirectoryProof,
    approved: &BTreeMap<String, EntryKind>,
    payloads: &[PilotPayload<'_>],
    mut hook: impl FnMut(usize, CreatePoint) -> Result<()>,
) -> Result<()> {
    let files = payloads
        .iter()
        .map(|payload| {
            validate_payload(approved, payload)?;
            Ok((payload.name, payload.signed))
        })
        .collect::<Result<Vec<_>>>()?;
    create_verified_batch(
        proof,
        approved,
        &files,
        |index, entry, hook| {
            let contents = payloads[index].contents;
            let (prefix, suffix) = contents.split_at(contents.len() / 2);
            entry.file.write_all(prefix).context(&entry.path)?;
            // A reproducible partial file for the existing subprocess test.
            entry.file.sync_all().context(&entry.path)?;
            hook(index, CreatePoint::AfterPrefix)?;
            entry.file.write_all(suffix).context(&entry.path)
        },
        &mut hook,
        || Ok(()),
    )
}

fn validate_batch(
    approved: &BTreeMap<String, EntryKind>,
    files: &[(&str, SignedFile)],
) -> Result<()> {
    if files.is_empty() || files.len() > MAX_PILOT_FILES {
        return Err(refuse("the retained payload count is unsupported"));
    }
    let mut seen = BTreeSet::new();
    for (name, signed) in files {
        validate_leaf(approved, name)?;
        if !seen.insert(name.to_ascii_lowercase()) || signed.size > 512 * 1024 * 1024 {
            return Err(refuse("a retained payload name or size is unsupported"));
        }
    }

    Ok(())
}

fn create_verified_batch(
    proof: &RetainedDirectoryProof,
    approved: &BTreeMap<String, EntryKind>,
    files: &[(&str, SignedFile)],
    mut write_file: impl FnMut(
        usize,
        &mut HeldPayload,
        &mut dyn FnMut(usize, CreatePoint) -> Result<()>,
    ) -> Result<()>,
    hook: &mut dyn FnMut(usize, CreatePoint) -> Result<()>,
    finish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    validate_batch(approved, files)?;
    let mut active_names = BTreeSet::new();
    let mut journal = Vec::<HeldPayload>::with_capacity(files.len());
    let result = (|| {
        for (index, &(name, signed)) in files.iter().enumerate() {
            proof.recheck_with_created(approved, &active_names)?;
            hook(index, CreatePoint::BeforeCreate)?;
            proof.recheck_with_created(approved, &active_names)?;
            hook(index, CreatePoint::BeforeOpen)?;
            let path = proof.root.join(name);
            let file = OpenOptions::new()
                .write(true)
                .access_mode(
                    FILE_WRITE_DATA | FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE | DELETE,
                )
                .create_new(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)
                .context(&path)?;
            // Keep the exact new handle even if its first inspection fails.
            // Without a recorded identity, cleanup refuses to delete it.
            journal.push(HeldPayload {
                path,
                file,
                identity: None,
            });
            active_names.insert(name);
            let entry = journal.last_mut().expect("a file was just created");
            let identity = HeldEntry::inspect(&entry.file, EntryKind::CreatedFile, &entry.path)?;
            entry.identity = Some(identity);
            hook(index, CreatePoint::AfterCreate)?;
            write_file(index, entry, hook)?;
            entry.file.sync_all().context(&entry.path)?;
            hook(index, CreatePoint::AfterWrite)?;
            proof.recheck_with_created(approved, &active_names)?;
            if HeldEntry::inspect(&entry.file, EntryKind::CreatedFile, &entry.path)? != identity {
                return Err(refuse("a new payload entry changed identity"));
            }
            let mut hasher = Sha256::new();
            let mut buffer = [0u8; 64 * 1024];
            entry.file.seek(SeekFrom::Start(0)).context(&entry.path)?;
            let mut readback = (&mut entry.file).take(signed.size + 1);
            let mut len = 0u64;
            loop {
                let n = readback.read(&mut buffer).context(&entry.path)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
                len += n as u64;
            }
            if len != signed.size || <[u8; 32]>::from(hasher.finalize()) != signed.sha256 {
                return Err(refuse("the new payload bytes do not match"));
            }
        }
        proof.recheck_with_created(approved, &active_names)?;
        for entry in &journal {
            if Some(HeldEntry::inspect(
                &entry.file,
                EntryKind::CreatedFile,
                &entry.path,
            )?) != entry.identity
            {
                return Err(refuse("a new payload entry changed identity"));
            }
        }
        finish()
    })();

    if let Err(original) = result {
        let mut issues = Vec::new();
        while let Some(entry) = journal.pop() {
            if let Err(error) = remove_held_payload(&entry) {
                issues.push(error.to_string());
            }
        }
        return Err(if issues.is_empty() {
            original
        } else {
            Error::message(format!(
                "{original}; new-file cleanup incomplete: {}",
                issues.join("; ")
            ))
        });
    }
    Ok(())
}

/// Narrow test integration. Only an externally pinned package can supply
/// the inventory. This does not issue removal records or commit registration.
#[cfg(test)]
fn add_signed_archive(
    proof: &RetainedDirectoryProof,
    approved: &BTreeMap<String, EntryKind>,
    archive: &Path,
    pinned_key: [u8; 32],
    pinned_archive_hash: [u8; 32],
    mut hook: impl FnMut(usize, CreatePoint) -> Result<()>,
) -> Result<()> {
    use appwrap_core::archive::{read_overlay, ArchiveReader, PAYLOAD_PREFIX};
    use appwrap_core::planner::create_plan;

    // Keep the package itself open without permitting write/delete while
    // the overlay and reader opens are checked against its identity.
    if !archive.is_absolute()
        || !matches!(archive.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        || archive.components().collect::<PathBuf>().as_os_str() != archive.as_os_str()
    {
        return Err(refuse("the package path is not a plain local path"));
    }
    let ancestors: Vec<_> = archive
        .ancestors()
        .skip(1)
        .filter(|parent| parent.has_root())
        .collect();
    if ancestors.is_empty() || ancestors.len() > MAX_DEPTH {
        return Err(refuse("the package path depth is unsupported"));
    }
    let _held_ancestors = ancestors
        .into_iter()
        .rev()
        .map(|parent| HeldEntry::open(parent, EntryKind::Directory))
        .collect::<Result<Vec<_>>>()?;
    let package = HeldEntry::open(archive, EntryKind::LegacyFile)?;
    let overlay = read_overlay(archive)?;
    if !overlay.verify_signature(&[pinned_key])? || overlay.archive_hash != pinned_archive_hash {
        return Err(refuse(
            "the candidate package does not match the pinned signing key and hash",
        ));
    }
    package.recheck()?;
    let mut reader = ArchiveReader::open_overlay(archive, &overlay)?;
    package.recheck()?;
    let plan = create_plan(reader.manifest(), &Default::default(), None)?;
    let inventory = crate::uninstall_ownership::build_inventory(&plan, &reader)?;
    let files: Vec<_> = inventory
        .iter()
        .map(|(name, signed)| (name.as_str(), *signed))
        .collect();
    create_verified_batch(
        proof,
        approved,
        &files,
        |index, entry, _| {
            package.recheck()?;
            let (name, signed) = files[index];
            reader.copy_file_verified(
                &format!("{PAYLOAD_PREFIX}app/{name}"),
                None,
                signed.size,
                signed.sha256,
                &mut entry.file,
            )?;
            package.recheck()
        },
        &mut hook,
        || Ok(()),
    )
}

fn remove_held_payload(entry: &HeldPayload) -> Result<()> {
    // Never reopen a path. If the process loses the handle, this routine
    // cannot act on that entry.
    if Some(HeldEntry::inspect(
        &entry.file,
        EntryKind::CreatedFile,
        &entry.path,
    )?) != entry.identity
    {
        return Err(refuse("the rollback file identity is unverified"));
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    let status = unsafe {
        SetFileInformationByHandle(
            entry.file.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    };
    if status == 0 {
        return Err(std::io::Error::last_os_error()).context(&entry.path);
    }
    Ok(())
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
            let _ = fs::remove_file(app.join("payload.exe"));
            let _ = fs::remove_file(app.join("extra.dat"));
            let _ = fs::remove_file(app.join("install.json"));
            let _ = fs::remove_file(app.join("data"));
            let _ = fs::remove_dir(app.join("data"));
            let _ = fs::remove_dir(app);
            let state = self.0.join("state");
            for leaf in [
                "retained-install-incomplete",
                "retained-reinstall-v2.payload",
                "retained-reinstall-v2.receipt",
                "receipt.json",
                "registered-mock",
                "original-payload",
            ] {
                let _ = fs::remove_file(state.join(leaf));
            }
            let _ = fs::remove_dir(&state);
            let _ = fs::remove_file(self.0.join("original-observation.json"));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn default_root_case_proof_checks_ordinary_directory_identity() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let alias = fixture.0.join("App");
        let proof = DefaultRootCaseProof::hold(&alias, &app).unwrap();
        proof.recheck().unwrap();
        assert!(DefaultRootCaseProof::hold(&fixture.0.join("data/app"), &app).is_err());
        assert!(DefaultRootCaseProof::hold(&fixture.0.join("other"), &app).is_err());
        assert!(DefaultRootCaseProof::hold(&fixture.0.join("./App"), &app).is_err());
        assert!(DefaultRootCaseProof::hold(&fixture.0.join("App."), &app).is_err());
        drop(proof);
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
    }

    #[test]
    fn default_root_case_proof_accepts_only_literal_separator_variation() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let parent = fixture.0.to_str().unwrap();
        // Mirrors the literal {localappdata}/Programs/TrayPad receipt: an
        // ordinary drive prefix, mixed separators, and final ASCII case.
        let installed = PathBuf::from(format!("{parent}/App"));
        assert_ne!(installed.as_os_str(), fixture.0.join("App").as_os_str());
        let proof = DefaultRootCaseProof::hold(&installed, &app).unwrap();
        proof.recheck().unwrap();
        for suffix in [
            "//App",
            "/./App",
            "/data/../App",
            "/App/",
            "/App.",
            "/App ",
            "/App:stream",
            "/other",
        ] {
            let alias = PathBuf::from(format!("{parent}{suffix}"));
            assert!(
                DefaultRootCaseProof::hold(&alias, &app).is_err(),
                "accepted {alias:?}"
            );
        }
        assert!(DefaultRootCaseProof::hold(Path::new(r"\\?\C:\App"), &app).is_err());
        assert!(DefaultRootCaseProof::hold(Path::new(r"\\server\share\App"), &app).is_err());
        assert!(DefaultRootCaseProof::hold(Path::new(r"C:App"), &app).is_err());
        drop(proof);
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
    }
    #[test]
    fn default_root_case_proof_refuses_mixed_separator_reparse_entries() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let link = fixture.0.join("junction");
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&app)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "mklink /J failed: {}",
            String::from_utf8_lossy(&status.stderr)
        );
        let parent = fixture.0.to_str().unwrap();
        let installed = PathBuf::from(format!("{parent}/Junction"));
        let leaf_rejected = DefaultRootCaseProof::hold(&installed, &link).is_err();
        let installed = PathBuf::from(format!("{parent}/junction/Data"));
        let parent_rejected = DefaultRootCaseProof::hold(&installed, &link.join("data")).is_err();
        // Remove only the junction object; do not recursively traverse it.
        fs::remove_dir(&link).unwrap();
        assert!(leaf_rejected && parent_rejected);
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }
    /// Run on a disposable Windows test volume where the account can enable
    /// directory case sensitivity; an unavailable prerequisite is not a pass.
    #[test]
    #[ignore = "requires Windows permission to enable per-directory case sensitivity"]
    fn default_root_case_proof_refuses_distinct_case_sensitive_siblings() {
        let fixture = Fixture::new();
        let parent = fixture.0.join("case-sensitive");
        fs::create_dir(&parent).unwrap();
        let result = std::process::Command::new("fsutil.exe")
            .args(["file", "SetCaseSensitiveInfo"])
            .arg(&parent)
            .arg("enable")
            .output()
            .unwrap();
        if !result.status.success() {
            fs::remove_dir(&parent).unwrap();
            panic!(
                "could not enable directory case sensitivity: {}",
                String::from_utf8_lossy(&result.stdout)
            );
        }
        let lower = parent.join("caseapp");
        let upper = parent.join("CaseApp");
        fs::create_dir(&lower).unwrap();
        let upper_created = fs::create_dir(&upper);
        if let Err(error) = upper_created {
            fs::remove_dir(&lower).unwrap();
            fs::remove_dir(&parent).unwrap();
            panic!(
                "could not create a distinct case-sensitive sibling: {error}; fsutil: {}",
                String::from_utf8_lossy(&result.stdout)
            );
        }
        let rejected = DefaultRootCaseProof::hold(&upper, &lower).is_err();
        let mixed = PathBuf::from(format!("{}/CaseApp", parent.display()));
        let mixed_rejected = DefaultRootCaseProof::hold(&mixed, &lower).is_err();
        fs::remove_dir(&upper).unwrap();
        fs::remove_dir(&lower).unwrap();
        fs::remove_dir(&parent).unwrap();
        assert!(rejected && mixed_rejected);
    }

    fn approved() -> BTreeMap<String, EntryKind> {
        BTreeMap::from([
            ("data".into(), EntryKind::Directory),
            ("install.json".into(), EntryKind::LegacyFile),
        ])
    }

    #[test]
    fn removal_observes_the_same_retained_entries_only_after_payload_is_gone() {
        use crate::uninstall_ownership::Retention;
        let fixture = Fixture::new();
        let app = fixture.root();
        let kept = [app.join("data"), app.join("install.json")];
        let declared = Retention {
            directories: BTreeSet::from(["data".into()]),
            legacy_files: BTreeSet::from(["install.json".into()]),
        };
        let payload = app.join("payload.exe");
        fs::write(&payload, b"owned payload").unwrap();
        let early = RemovalObservation::begin(&app, &app, &kept, &declared).unwrap();
        assert!(early.finish().is_err());
        let completed = RemovalObservation::begin(&app, &app, &kept, &declared).unwrap();
        fs::remove_file(&payload).unwrap();
        let result = completed.finish().unwrap();
        assert_eq!(result["entries"].as_object().unwrap().len(), 2);
        assert_eq!(result["entries"]["data"][0], "directory");
        assert_eq!(result["entries"]["install.json"][0], "legacyFile");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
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

    #[test]
    fn retained_reinstall_holds_the_original_location_across_separate_opens() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let approved = approved();
        let observed = RetainedDirectoryProof::hold(&app, &app, &approved)
            .unwrap()
            .observe(&approved)
            .unwrap();
        let held = RetainedDirectoryProof::hold_matching(&app, &app, &approved, &observed)
            .expect("the original retained folder should be recognized");
        assert_eq!(held.observe(&approved).unwrap(), observed);
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }

    #[test]
    fn retained_reinstall_refuses_a_same_name_same_bytes_replacement() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let approved = approved();
        let observed = RetainedDirectoryProof::hold(&app, &app, &approved)
            .unwrap()
            .observe(&approved)
            .unwrap();

        // Keep the original file alive at another name, so its ID cannot
        // be recycled for the replacement. Size, contents, and name match.
        let original = fixture.0.join("marker-original");
        let marker = app.join("install.json");
        fs::rename(&marker, &original).unwrap();
        fs::write(&marker, b"old marker").unwrap();
        let refused = RetainedDirectoryProof::hold_matching(&app, &app, &approved, &observed)
            .err()
            .expect("same bytes must not substitute for original identity");
        assert!(refused.to_string().contains("no longer matches"));
        assert_eq!(fs::read(&marker).unwrap(), b"old marker");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );

        fs::remove_file(&marker).unwrap();
        fs::rename(&original, &marker).unwrap();
        assert!(RetainedDirectoryProof::hold_matching(&app, &app, &approved, &observed).is_ok());
    }

    #[test]
    fn retained_reinstall_refuses_a_new_root_with_the_original_children() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let approved = approved();
        let observed = RetainedDirectoryProof::hold(&app, &app, &approved)
            .unwrap()
            .observe(&approved)
            .unwrap();
        let original = fixture.0.join("root-original");
        fs::rename(&app, &original).unwrap();
        fs::create_dir(&app).unwrap();
        for name in approved.keys() {
            fs::rename(original.join(name), app.join(name)).unwrap();
        }
        let refused = RetainedDirectoryProof::hold_matching(&app, &app, &approved, &observed)
            .err()
            .expect("the recorded root itself must match");
        assert!(refused.to_string().contains("no longer matches"));
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
        fs::remove_dir(&original).unwrap();
    }

    fn signed(bytes: &[u8]) -> crate::uninstall_ownership::SignedFile {
        crate::uninstall_ownership::SignedFile {
            size: bytes.len() as u64,
            sha256: appwrap_core::integrity::sha256(bytes),
        }
    }

    #[test]
    fn one_new_payload_is_verified_without_replacing_retained_bytes() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        assert!(add_one_payload(
            &proof,
            &keep,
            "install.JSON",
            b"test",
            signed(b"test"),
            |_| Ok(())
        )
        .is_err());
        assert!(add_one_payload(
            &proof,
            &keep,
            "name:stream",
            b"test",
            signed(b"test"),
            |_| Ok(())
        )
        .is_err());
        assert!(add_one_payload(
            &proof,
            &keep,
            "payload.exe",
            b"test",
            signed(b"wrong"),
            |_| Ok(())
        )
        .is_err());
        assert!(!app.join("payload.exe").exists());
        add_one_payload(
            &proof,
            &keep,
            "payload.exe",
            b"test",
            signed(b"test"),
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(app.join("payload.exe")).unwrap(), b"test");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
    }

    #[test]
    fn a_collision_and_failures_before_and_after_creation_preserve_user_files() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        for stop in [
            CreatePoint::BeforeCreate,
            CreatePoint::AfterCreate,
            CreatePoint::AfterWrite,
        ] {
            let mut reached = false;
            let result = add_one_payload(
                &proof,
                &keep,
                "payload.exe",
                b"test",
                signed(b"test"),
                |point| {
                    if point == stop {
                        reached = true;
                        return Err(refuse("injected failure"));
                    }
                    Ok(())
                },
            );
            assert!(reached && result.is_err());
            assert!(!app.join("payload.exe").exists());
            proof.recheck(&keep).unwrap();
        }
        let result = add_one_payload(
            &proof,
            &keep,
            "payload.exe",
            b"test",
            signed(b"test"),
            |point| {
                if point == CreatePoint::BeforeOpen {
                    fs::write(app.join("payload.exe"), b"foreign").unwrap();
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(app.join("payload.exe")).unwrap(), b"foreign");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
    }

    #[test]
    fn fresh_admission_keeps_an_unreceipted_incomplete_or_complete_payload() {
        // Construct both persistent states directly. We do not kill a real
        // installer, and no handles from the previous attempt remain open.
        for bytes in [b"".as_slice(), b"te".as_slice(), b"test".as_slice()] {
            let fixture = Fixture::new();
            let app = fixture.root();
            let keep = approved();
            let residue = app.join("payload.exe");
            let root_identity = {
                let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
                let identity = proof.ancestors.last().unwrap().identity;
                let mut file = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&residue)
                    .unwrap();
                file.write_all(bytes).unwrap();
                file.sync_all().unwrap();
                identity
            };
            let before = HeldEntry::open(&residue, EntryKind::CreatedFile)
                .unwrap()
                .identity;

            // A familiar name, even with expected bytes, cannot establish
            // prior ownership. The next attempt must leave it in place.
            let err = RetainedDirectoryProof::hold(&app, &app, &keep)
                .err()
                .expect("unreceipted residue must stop admission");
            assert!(err.to_string().contains("unknown entry"));
            assert_eq!(
                HeldEntry::open(&residue, EntryKind::CreatedFile)
                    .unwrap()
                    .identity,
                before
            );
            assert_eq!(
                HeldEntry::open(&app, EntryKind::Directory)
                    .unwrap()
                    .identity,
                root_identity
            );
            assert_eq!(fs::read(&residue).unwrap(), bytes);
            assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
            assert_eq!(
                fs::read(app.join("data/custom/untouched")).unwrap(),
                b"user"
            );
        }
    }

    #[test]
    fn a_late_unknown_entry_stays_when_the_held_new_file_is_rolled_back() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        let result = add_one_payload(
            &proof,
            &keep,
            "payload.exe",
            b"test",
            signed(b"test"),
            |point| {
                if point == CreatePoint::AfterWrite {
                    fs::write(app.join("late.txt"), b"foreign").unwrap();
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!app.join("payload.exe").exists());
        assert_eq!(fs::read(app.join("late.txt")).unwrap(), b"foreign");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
    }
    #[test]
    fn signed_removal_binds_live_identity_before_a_single_payload_batch() {
        use appwrap_core::retained_removal_record::{
            self as record, Binding, ClaimError, FileIdentity, RetainedEntry,
        };

        fn binding(observed: &RetainedObservation) -> Binding {
            let id = |value: Identity| FileIdentity {
                volume: value.volume,
                index: value.index,
            };
            Binding {
                app_id: "app".into(),
                package_sha256: appwrap_core::integrity::sha256(b"disposable package"),
                scope: "per-user".into(),
                exact_default_root: observed.exact_default_root.to_str().unwrap().into(),
                parent: id(observed.parent),
                root: id(observed.root),
                retained: observed
                    .entries
                    .iter()
                    .map(|(name, &(kind, identity))| RetainedEntry {
                        name: name.clone(),
                        kind: match kind {
                            EntryKind::Directory => record::EntryKind::Directory,
                            EntryKind::LegacyFile => record::EntryKind::LegacyFile,
                            EntryKind::CreatedFile => panic!("payload is not retained data"),
                        },
                        id: id(identity),
                    })
                    .collect(),
                nonce: [44; 32],
            }
        }

        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let original = RetainedDirectoryProof::hold(&app, &app, &keep)
            .unwrap()
            .observe(&keep)
            .unwrap();
        let (body, valid, issuer) = record::issue_test_record(binding(&original), 90);
        let proof = RetainedDirectoryProof::hold_matching(&app, &app, &keep, &original).unwrap();
        let binding = binding(&proof.observe(&keep).unwrap());
        let ledger = fixture.0.join("test-claims");
        fs::create_dir(&ledger).unwrap();

        let mut altered = valid;
        altered[0] ^= 1;
        assert!(matches!(
            record::verify_and_claim(&ledger, &body, &altered, &issuer, &binding, 100),
            Err(ClaimError::Unverified(record::Rejected::Signature))
        ));
        assert_eq!(fs::read_dir(&ledger).unwrap().count(), 0);
        assert!(!app.join("payload.exe").exists());

        record::verify_and_claim(&ledger, &body, &valid, &issuer, &binding, 100).unwrap();
        add_payload_batch(&proof, &keep, &batch(), |_, _| Ok(())).unwrap();
        assert_eq!(fs::read(app.join("payload.exe")).unwrap(), b"app");
        assert_eq!(fs::read(app.join("extra.dat")).unwrap(), b"more");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
        assert_eq!(
            record::verify_and_claim(&ledger, &body, &valid, &issuer, &binding, 100),
            Err(ClaimError::AlreadyClaimed)
        );
        fs::remove_file(ledger.join(format!("{}.used", hex::encode(binding.nonce)))).unwrap();
        fs::remove_dir(ledger).unwrap();
    }

    #[test]
    fn signed_archive_streams_real_payload_and_rolls_back_only_new_files() {
        use appwrap_core::archive::{append_overlay, ArchiveWriter};
        use appwrap_core::manifest::{CompressionAlgorithm, ManifestFormat, PackageManifest};

        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        let manifest = PackageManifest::parse(
            r#"
schema_version = 1
[package]
id = "app"
name = "Retained Proof"
version = "1.0.0"
publisher = "Fixture"
[[components]]
id = "core"
name = "Core"
required = true
default = true
[[files]]
source = "payload.exe"
destination = "{app}/payload.exe"
component = "core"
"#,
            ManifestFormat::Toml,
        )
        .unwrap();

        let source = fixture.0.join("large-source");
        let spool = fixture.0.join("archive-spool");
        let archive = fixture.0.join("package.awpkg");
        let runtime = fixture.0.join("inert-runtime");
        let installer = fixture.0.join("signed-installer");
        let key_file = fixture.0.join("disposable-seed");
        let content = b"verified payload chunk".repeat(130_000);
        assert!(content.len() > MAX_PILOT_PAYLOAD);
        fs::write(&source, &content).unwrap();
        fs::write(&runtime, b"inert runtime fixture, not executable").unwrap();
        fs::write(&key_file, appwrap_core::crypto::generate_signing_key()).unwrap();
        let key = appwrap_core::crypto::parse_signing_key(&key_file).unwrap();
        fs::remove_file(&key_file).unwrap();
        let mut writer =
            ArchiveWriter::new(&spool, CompressionAlgorithm::Zstd, 64 * 1024, 3, None).unwrap();
        writer.add_file(&source, "payload/app/payload.exe").unwrap();
        writer.finish(&manifest, &archive).unwrap();
        let (overlay, _) = append_overlay(&runtime, &archive, &installer, &key, "fixture").unwrap();
        let pin = overlay.public_key.to_bytes();
        let digest = overlay.archive_hash;
        let target = app.join("payload.exe");

        assert!(
            add_signed_archive(&proof, &keep, &installer, pin, [0; 32], |_, _| Ok(())).is_err()
        );
        assert!(!target.exists());
        assert!(
            add_signed_archive(&proof, &keep, &installer, pin, digest, |_, point| {
                if point == CreatePoint::AfterWrite {
                    Err(refuse("injected late failure"))
                } else {
                    Ok(())
                }
            })
            .is_err()
        );
        assert!(!target.exists());
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );

        add_signed_archive(&proof, &keep, &installer, pin, digest, |_, _| Ok(())).unwrap();
        assert_eq!(fs::read(&target).unwrap(), content);
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
        for path in [source, spool, archive, runtime, installer] {
            if path.exists() {
                fs::remove_file(path).unwrap();
            }
        }
    }

    fn batch() -> [PilotPayload<'static>; 2] {
        [
            PilotPayload {
                name: "payload.exe",
                contents: b"app",
                signed: signed(b"app"),
            },
            PilotPayload {
                name: "extra.dat",
                contents: b"more",
                signed: signed(b"more"),
            },
        ]
    }

    #[test]
    fn finalization_error_rolls_back_payload_through_the_held_handles() {
        let fixture = Fixture::new();
        let root = fixture.root();
        let proof = RetainedDirectoryProof::hold(&root, &root, &approved()).unwrap();
        let payload = b"verified payload";
        let destination = root.join("payload.exe");
        let result = create_verified_batch(
            &proof,
            &approved(),
            &[("payload.exe", signed(payload))],
            |_, entry, _| entry.file.write_all(payload).context(&entry.path),
            &mut |_, _| Ok(()),
            || {
                assert!(destination.is_file());
                assert!(fs::write(&destination, b"collision").is_err());
                fs::write(root.join("late.txt"), b"outside change").unwrap();
                Err(Error::message("registration rejected"))
            },
        );
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("registration rejected"));
        assert!(!destination.exists());
        assert_eq!(fs::read(root.join("late.txt")).unwrap(), b"outside change");
        assert_eq!(
            fs::read(root.join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }

    #[test]
    fn batch_keeps_both_verified_files_on_success() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let observed = RetainedDirectoryProof::hold(&app, &app, &keep)
            .unwrap()
            .observe(&keep)
            .unwrap();
        let proof = RetainedDirectoryProof::hold_matching(&app, &app, &keep, &observed)
            .expect("reopen the exact folder before creating a payload");
        add_payload_batch(&proof, &keep, &batch(), |_, _| Ok(())).unwrap();
        assert_eq!(fs::read(app.join("payload.exe")).unwrap(), b"app");
        assert_eq!(fs::read(app.join("extra.dat")).unwrap(), b"more");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }

    #[test]
    fn batch_validates_every_file_before_creating_any() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        for duplicate in [true, false] {
            let mut inputs = batch();
            if duplicate {
                inputs[1].name = "PAYLOAD.exe";
            } else {
                inputs[1].signed = signed(b"bad bytes");
            }
            assert!(add_payload_batch(&proof, &keep, &inputs, |_, _| {
                panic!("invalid batch reached the creation loop")
            })
            .is_err());
            proof.recheck(&keep).unwrap();
        }
    }

    #[test]
    fn batch_rolls_back_both_held_files_on_second_write_failure() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        let result = add_payload_batch(&proof, &keep, &batch(), |i, point| {
            if i == 1 && point == CreatePoint::AfterWrite {
                return Err(refuse("injected second write failure"));
            }
            Ok(())
        });
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("injected second write failure"));
        proof.recheck(&keep).unwrap();
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }

    #[test]
    fn batch_keeps_a_late_collision_and_removes_only_the_first_held_file() {
        let fixture = Fixture::new();
        let app = fixture.root();
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        let result = add_payload_batch(&proof, &keep, &batch(), |i, point| {
            if i == 1 && point == CreatePoint::BeforeOpen {
                fs::write(app.join("extra.dat"), b"foreign").unwrap();
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(!app.join("payload.exe").exists());
        assert_eq!(fs::read(app.join("extra.dat")).unwrap(), b"foreign");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }
    const WORKER_CASE: &str = "APPWRAP_TEST_RETAINED_EXIT_CASE";
    const WORKER_FIXTURE: &str = "APPWRAP_TEST_RETAINED_EXIT_FIXTURE";
    const WORKER_EXIT: i32 = 73;

    #[test]
    fn retained_batch_interruption_worker() {
        let Ok(case) = std::env::var(WORKER_CASE) else {
            return;
        };
        let stop = match case.as_str() {
            "empty" => CreatePoint::AfterCreate,
            "partial" => CreatePoint::AfterPrefix,
            "complete" => CreatePoint::AfterWrite,
            _ => panic!("unknown test checkpoint"),
        };
        // Accept only the disposable fixture format under the OS temp folder.
        // A path supplied by the caller is not accepted.
        let name = std::env::var(WORKER_FIXTURE).unwrap();
        let suffix = name.strip_prefix("appwrap-held-retention-").unwrap();
        let (pid, timestamp) = suffix.split_once('-').unwrap();
        assert!(pid.parse::<u32>().is_ok() && timestamp.parse::<u128>().is_ok());
        let app = std::env::temp_dir().join(name).join("app");
        let keep = approved();
        let proof = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
        assert_eq!(
            fs::read(app.join("data/custom/untouched")).unwrap(),
            b"user"
        );
        add_payload_batch(&proof, &keep, &batch(), |index, point| {
            if index == 1 && point == stop {
                // Stop the child process without unwinding the stack. Windows
                // closes its file handles, but the batch rollback never runs.
                std::process::exit(WORKER_EXIT);
            }
            Ok(())
        })
        .unwrap();
        panic!("the child did not reach the interruption checkpoint");
    }

    #[test]
    fn fresh_attempt_keeps_files_after_real_worker_exit() {
        let test_exe = std::env::current_exe().unwrap();
        for (case, expected) in [
            ("empty", b"".as_slice()),
            ("partial", b"mo".as_slice()),
            ("complete", b"more".as_slice()),
        ] {
            let fixture = Fixture::new();
            let app = fixture.root();
            let before = HeldEntry::open(&app, EntryKind::Directory)
                .unwrap()
                .identity;
            let result = std::process::Command::new(&test_exe)
                .args([
                    "--exact",
                    "retained_directory::tests::retained_batch_interruption_worker",
                ])
                .env(WORKER_CASE, case)
                .env(WORKER_FIXTURE, fixture.0.file_name().unwrap())
                .output()
                .unwrap();
            assert_eq!(
                result.status.code(),
                Some(WORKER_EXIT),
                "{case}: {} {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr),
            );
            let payloads = [("payload.exe", b"app".as_slice()), ("extra.dat", expected)];
            let ids = payloads.map(|(name, _)| {
                HeldEntry::open(&app.join(name), EntryKind::CreatedFile)
                    .unwrap()
                    .identity
            });
            let err = RetainedDirectoryProof::hold(&app, &app, &approved())
                .err()
                .expect("unproven files must stop the next attempt");
            assert!(err.to_string().contains("unknown entry"));
            assert_eq!(
                HeldEntry::open(&app, EntryKind::Directory)
                    .unwrap()
                    .identity,
                before
            );
            for ((name, contents), id) in payloads.into_iter().zip(ids) {
                let path = app.join(name);
                assert_eq!(fs::read(&path).unwrap(), contents);
                assert_eq!(
                    HeldEntry::open(&path, EntryKind::CreatedFile)
                        .unwrap()
                        .identity,
                    id
                );
            }
            assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
            assert_eq!(
                fs::read(app.join("data/custom/untouched")).unwrap(),
                b"user"
            );
        }
    }

    // Proof only: a future runtime must bind this record to authenticated
    // package inventory and independently checked state and root locations.
    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    struct StagedFileRecord {
        root: Identity,
        payload: Identity,
    }

    const STAGED_PAYLOAD: &[u8] = b"appwrap synthetic staged bytes";
    const STAGED_CASE: &str = "APPWRAP_TEST_RETAINED_STAGE_CASE";

    #[test]
    fn retained_stage_interruption_worker() {
        let Ok(case) = std::env::var(STAGED_CASE) else {
            return;
        };
        let name = std::env::var(WORKER_FIXTURE).unwrap();
        let suffix = name.strip_prefix("appwrap-held-retention-").unwrap();
        let (pid, timestamp) = suffix.split_once('-').unwrap();
        assert!(pid.parse::<u32>().is_ok() && timestamp.parse::<u128>().is_ok());
        let base = std::env::temp_dir().join(name);
        let app = base.join("app");
        let stage = base.join("staged.bin");
        let _held_parents = HeldLocation::open(&base, true).unwrap();
        let mut file = StateFile::create(stage.clone()).unwrap();
        file.write(STAGED_PAYLOAD).unwrap();
        let destination_root = HeldEntry::open_for_publish(&app, EntryKind::Directory).unwrap();
        assert!(fs::rename(&app, base.join("renamed-root")).is_err());
        let record = StagedFileRecord {
            root: destination_root.identity,
            payload: file.0.identity.unwrap(),
        };
        let mut marker = StateFile::create(base.join("staged.json")).unwrap();
        marker.write(&serde_json::to_vec(&record).unwrap()).unwrap();

        let target = app.join("payload.exe");
        match case.as_str() {
            "staged" => assert!(!target.exists()),
            "published" => recovery::publish_staged_without_replacement(
                &file.0.file,
                &destination_root,
                "payload.exe",
            )
            .unwrap(),
            "collision" => {
                let err = recovery::publish_staged_without_replacement(
                    &file.0.file,
                    &destination_root,
                    "payload.exe",
                )
                .unwrap_err();
                assert!(matches!(err.raw_os_error(), Some(80 | 183)), "{err}");
            }
            _ => panic!("unknown stage checkpoint"),
        }
        std::process::exit(WORKER_EXIT);
    }

    fn classify_staged_fixture(base: &Path, record: &StagedFileRecord) -> Option<&'static str> {
        let root = base.join("app");
        let held_root = HeldEntry::open(&root, EntryKind::Directory).ok()?;
        if held_root.identity != record.root {
            return None;
        }
        let stage = base.join("staged.bin");
        let target = root.join("payload.exe");
        let (path, label) = match (fs::symlink_metadata(&stage), fs::symlink_metadata(&target)) {
            (Ok(_), Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                (&stage, "staged")
            }
            (Err(error), Ok(_)) if error.kind() == std::io::ErrorKind::NotFound => {
                (&target, "published")
            }
            _ => return None,
        };
        let held = HeldEntry::open(path, EntryKind::CreatedFile).ok()?;
        if held.identity != record.payload {
            return None;
        }
        let mut bytes = Vec::new();
        (&held.file)
            .take(STAGED_PAYLOAD.len() as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes == STAGED_PAYLOAD).then_some(label)
    }

    #[test]
    fn retained_stage_identity_survives_publication_and_process_exit() {
        let test_exe = std::env::current_exe().unwrap();
        for (case, expected) in [
            ("staged", Some("staged")),
            ("published", Some("published")),
            ("collision", None),
        ] {
            let fixture = Fixture::new();
            let app = fixture.root();
            let target = app.join("payload.exe");
            let stage = fixture.0.join("staged.bin");
            let record_path = fixture.0.join("staged.json");
            if case == "collision" {
                fs::write(&target, STAGED_PAYLOAD).unwrap();
            }
            let result = std::process::Command::new(&test_exe)
                .args([
                    "--exact",
                    "retained_directory::tests::retained_stage_interruption_worker",
                ])
                .env(STAGED_CASE, case)
                .env(WORKER_FIXTURE, fixture.0.file_name().unwrap())
                .output()
                .unwrap();
            assert_eq!(
                result.status.code(),
                Some(WORKER_EXIT),
                "{case}: {} {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            let record: StagedFileRecord =
                serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
            assert_eq!(classify_staged_fixture(&fixture.0, &record), expected);
            if case == "staged" {
                fs::write(&stage, b"partial or changed").unwrap();
                assert_eq!(classify_staged_fixture(&fixture.0, &record), None);
            } else if case == "published" {
                let saved = fixture.0.join("saved.bin");
                fs::rename(&target, &saved).unwrap();
                fs::write(&target, STAGED_PAYLOAD).unwrap();
                assert_eq!(classify_staged_fixture(&fixture.0, &record), None);
                fs::remove_file(&saved).unwrap();
            } else {
                assert_eq!(fs::read(&target).unwrap(), STAGED_PAYLOAD);
                assert_eq!(fs::read(&stage).unwrap(), STAGED_PAYLOAD);
            }
            assert_eq!(fs::read(app.join("install.json")).unwrap(), b"old marker");
            assert_eq!(
                fs::read(app.join("data/custom/untouched")).unwrap(),
                b"user"
            );
            fs::remove_file(record_path).unwrap();
            if stage.exists() {
                fs::remove_file(stage).unwrap();
            }
        }
    }

    const RECOVERY_POINT: &str = "APPWRAP_TEST_V2_RECOVERY_POINT";
    const RECOVERY_BYTES: &[u8] = b"installed payload";
    const RECOVERY_RECEIPT: &[u8] = b"verified test receipt";

    fn recovery_fixture_plan<'a>(
        base: &Path,
        resume: bool,
        root: &'a Path,
        state: &'a Path,
        receipt: &'a Path,
        retention: &'a crate::uninstall_ownership::Retention,
    ) -> recovery::Plan<'a> {
        recovery::Plan {
            root,
            state,
            marker: state.join("retained-install-incomplete"),
            actual_receipt: receipt,
            original_observation: serde_json::from_slice(
                &fs::read(base.join("original-observation.json")).unwrap(),
            )
            .unwrap(),
            retention,
            name: "payload.exe",
            signed: signed(RECOVERY_BYTES),
            archive_sha256: [19; 32],
            carrier_sha256: [87; 32],
            receipt_bytes: RECOVERY_RECEIPT,
            created_at: 126,
            resume,
        }
    }

    fn recovery_fixture_apply(
        base: &Path,
        resume: bool,
        on_step: impl FnMut(recovery::Point) -> Result<()>,
    ) -> Result<()> {
        let root = base.join("app");
        let state = base.join("state");
        let receipt = state.join("receipt.json");
        let retention = crate::uninstall_ownership::Retention {
            directories: BTreeSet::from(["data".into()]),
            legacy_files: BTreeSet::from(["install.json".into()]),
        };
        recovery::apply_with(
            recovery_fixture_plan(base, resume, &root, &state, &receipt, &retention),
            |(out, _)| {
                assert!(!resume, "recovery must not stream a replacement file");
                out.write_all(RECOVERY_BYTES).context(&root)
            },
            on_step,
            |operation| {
                let commit = state.join("registered-mock");
                if resume && commit.exists() {
                    if fs::read_to_string(&commit).context(&commit)? != operation {
                        return Err(refuse("the mock registration differs"));
                    }
                    return Ok(());
                }
                let mut new = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&commit)
                    .context(&commit)?;
                new.write_all(operation.as_bytes()).context(&commit)?;
                new.sync_all().context(&commit)
            },
        )
    }

    #[test]
    fn retained_recovery_v2_interrupt_worker() {
        let Ok(case) = std::env::var(RECOVERY_POINT) else {
            return;
        };
        let point = match case.as_str() {
            "prepared" => recovery::Point::Prepared,
            "payload" => recovery::Point::Payload,
            "receipt" => recovery::Point::Receipt,
            "registered" => recovery::Point::Registered,
            _ => panic!("unknown recovery checkpoint"),
        };
        let name = std::env::var(WORKER_FIXTURE).unwrap();
        let suffix = name.strip_prefix("appwrap-held-retention-").unwrap();
        let (pid, timestamp) = suffix.split_once('-').unwrap();
        assert!(pid.parse::<u32>().is_ok() && timestamp.parse::<u128>().is_ok());
        let base = std::env::temp_dir().join(name);
        recovery_fixture_apply(&base, false, |reached| {
            if reached == point {
                std::process::exit(WORKER_EXIT);
            }
            Ok(())
        })
        .unwrap();
        panic!("the child did not reach the recovery checkpoint");
    }

    fn start_interrupted_recovery(fixture: &Fixture, case: &str) {
        let app = fixture.root();
        let keep = approved();
        let held = RetainedDirectoryProof::hold(&app, &app, &keep).unwrap();
        fs::write(
            fixture.0.join("original-observation.json"),
            serde_json::to_vec(&held.observe(&keep).unwrap()).unwrap(),
        )
        .unwrap();
        drop(held);
        fs::create_dir(fixture.0.join("state")).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "retained_directory::tests::retained_recovery_v2_interrupt_worker",
            ])
            .env(RECOVERY_POINT, case)
            .env(WORKER_FIXTURE, fixture.0.file_name().unwrap())
            .output()
            .unwrap();
        assert_eq!(
            child.status.code(),
            Some(WORKER_EXIT),
            "{case}: {} {}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
    }

    #[test]
    fn retained_recovery_v2_finishes_four_actual_process_stops() {
        for case in ["prepared", "payload", "receipt", "registered"] {
            let fixture = Fixture::new();
            start_interrupted_recovery(&fixture, case);
            let state = fixture.0.join("state");
            let marker = state.join("retained-install-incomplete");
            let payload = fixture.root().join("payload.exe");
            let receipt = state.join("receipt.json");
            let registration = state.join("registered-mock");
            assert_eq!(recovery::recorded_time(&marker).unwrap(), 126);
            assert_eq!(payload.exists(), case != "prepared");
            assert_eq!(receipt.exists(), matches!(case, "receipt" | "registered"));
            assert_eq!(registration.exists(), case == "registered");
            let payload_identity = payload.exists().then(|| {
                HeldEntry::open(&payload, EntryKind::CreatedFile)
                    .unwrap()
                    .identity
            });
            let registered_before = fs::read(&registration).ok();
            recovery_fixture_apply(&fixture.0, true, |_| Ok(()))
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert!(!marker.exists());
            assert_eq!(fs::read(&payload).unwrap(), RECOVERY_BYTES);
            assert_eq!(fs::read(&receipt).unwrap(), RECOVERY_RECEIPT);
            assert!(registration.exists());
            if let Some(prior) = registered_before {
                assert_eq!(fs::read(&registration).unwrap(), prior);
            }
            if let Some(prior) = payload_identity {
                assert_eq!(
                    HeldEntry::open(&payload, EntryKind::CreatedFile)
                        .unwrap()
                        .identity,
                    prior
                );
            }
            assert_eq!(
                fs::read(fixture.root().join("data/custom/untouched")).unwrap(),
                b"user"
            );
            assert_eq!(
                fs::read(fixture.root().join("install.json")).unwrap(),
                b"old marker"
            );
            assert!(recovery_fixture_apply(&fixture.0, true, |_| Ok(())).is_err());
        }
    }

    #[test]
    fn retained_recovery_v2_refuses_same_bytes_and_legacy_marker_without_cleanup() {
        let fixture = Fixture::new();
        start_interrupted_recovery(&fixture, "payload");
        let state = fixture.0.join("state");
        let marker = state.join("retained-install-incomplete");
        let before = fs::read(&marker).unwrap();
        let payload = fixture.root().join("payload.exe");
        let original = state.join("original-payload");
        fs::rename(&payload, &original).unwrap();
        fs::write(&payload, RECOVERY_BYTES).unwrap();
        assert!(recovery_fixture_apply(&fixture.0, true, |_| Ok(()))
            .unwrap_err()
            .to_string()
            .contains("not the recorded file"));
        assert_eq!(fs::read(&marker).unwrap(), before);
        assert_eq!(fs::read(&payload).unwrap(), RECOVERY_BYTES);
        assert!(!state.join("receipt.json").exists());
        assert!(!state.join("registered-mock").exists());
        fs::write(&marker, b"retained-install-incomplete-v1\n").unwrap();
        assert!(recovery::recorded_time(&marker).is_err());
        assert!(recovery_fixture_apply(&fixture.0, true, |_| Ok(())).is_err());
        assert_eq!(
            fs::read(&marker).unwrap(),
            b"retained-install-incomplete-v1\n"
        );
        assert_eq!(fs::read(&original).unwrap(), RECOVERY_BYTES);
        assert_eq!(
            fs::read(fixture.root().join("data/custom/untouched")).unwrap(),
            b"user"
        );
    }
}

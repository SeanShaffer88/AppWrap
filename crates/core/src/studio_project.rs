//! Studio project persistence and work recovery.
//!
//! This module protects the author's *work*, separately from installer
//! rollback. It provides:
//!
//! * a project document ([`StudioProject`]) holding the package definition and
//!   the Studio build settings that are not part of the manifest;
//! * dependable saves ([`ProjectStore::save`]): the new bytes are written to a
//!   temporary file beside the target, flushed, read back, and checked before
//!   they atomically replace the previous file, which therefore survives any
//!   failure up to that point; a save never silently overwrites a file that
//!   changed on disk since it was opened;
//! * a small rotation of known-good copies of every verified save;
//! * recovery drafts ([`ProjectStore::write_draft`]) kept apart from the saved
//!   project, with secret-shaped fields removed;
//! * a build journal so an interrupted build can be reported, its temporary
//!   files removed, and a half-swapped output restored on the next launch.
//!
//! Everything lives under one recovery root (by default
//! `%LOCALAPPDATA%\AppWrap\Recovery`, which follows the portable launcher's
//! redirect), so nothing is written beside the user's project except the
//! project file itself and its short-lived temporary.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::integrity::sha256;

/// Current project document schema.
pub const PROJECT_SCHEMA: u32 = 1;
/// Largest project or manifest file Studio will read or write.
pub const MAX_PROJECT_BYTES: u64 = 8 * 1024 * 1024;
/// Known-good copies kept per project.
pub const KNOWN_GOOD_COPIES: usize = 5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioProject {
    /// Schema marker; also how a project file is told apart from a manifest.
    pub appwrap_project: u32,
    pub manifest: ProjectManifest,
    #[serde(default)]
    pub build: BuildSettings,
    /// Studio-only state (per-file edits, view choices). Free-form so newer
    /// Studio builds can add fields without a schema bump.
    #[serde(default)]
    pub studio: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectManifest {
    /// `toml` or `json`.
    pub format: String,
    pub text: String,
}

/// Build-machine settings. All are paths or public labels; private key
/// material is referenced by path and never stored here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BuildSettings {
    pub source_root: String,
    pub output_path: String,
    pub runtime_template: String,
    pub signing_key: String,
    pub key_id: String,
    pub hardware_id: String,
}

/// What kind of file a path holds and therefore how Save writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectFileKind {
    /// A `.awproj` JSON document with manifest and build settings.
    Project,
    /// A bare TOML/JSON package manifest; Save writes only the manifest text.
    Manifest,
}

/// Identity of a file's contents at a point in time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fingerprint {
    pub sha256: String,
    pub bytes: u64,
    /// Last write time in Unix milliseconds; informational only. Conflicts
    /// are decided on content, never on timestamps.
    pub modified_ms: u64,
}

impl Fingerprint {
    fn of_bytes(bytes: &[u8], modified_ms: u64) -> Self {
        Self {
            sha256: hex::encode(sha256(bytes)),
            bytes: bytes.len() as u64,
            modified_ms,
        }
    }

    fn same_content(&self, other: &Fingerprint) -> bool {
        self.sha256 == other.sha256 && self.bytes == other.bytes
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedProject {
    pub path: String,
    pub kind: ProjectFileKind,
    pub project: StudioProject,
    pub fingerprint: Fingerprint,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveReceipt {
    pub path: String,
    pub kind: ProjectFileKind,
    pub fingerprint: Fingerprint,
    pub saved_at_ms: u64,
    /// Known-good copies now held for this project, newest first.
    pub known_good: Vec<KnownGoodCopy>,
    /// Non-fatal problems, such as a known-good copy that could not be kept.
    pub warnings: Vec<String>,
}

/// Why a save did not happen. Serialized for Studio so it can say exactly
/// whether the latest edits were saved and what is still intact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveFailure {
    pub kind: SaveFailureKind,
    pub message: String,
    pub path: String,
    /// The file that was on disk before this save is unchanged.
    pub previous_intact: bool,
    /// Present for conflicts: what is on disk now.
    pub current: Option<Fingerprint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveFailureKind {
    /// The file changed on disk since it was opened or last saved.
    Conflict,
    DiskFull,
    ReadOnly,
    /// The drive or folder is missing, disconnected, or not ready.
    Unavailable,
    /// The written bytes did not read back identically.
    VerifyFailed,
    TooLarge,
    Invalid,
    Io,
}

impl std::fmt::Display for SaveFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for SaveFailure {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownGoodCopy {
    pub path: String,
    pub saved_at_ms: u64,
    pub sha256: String,
}

/// A recovery draft: the author's latest edits, kept apart from the saved
/// project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub schema: u32,
    pub draft_id: String,
    /// The saved project these edits belong to; `None` for an unnamed one.
    pub project_path: Option<String>,
    pub kind: Option<ProjectFileKind>,
    /// What was on disk when the edits began. Recovery compares it with the
    /// file now so it never offers to overwrite newer saved work silently.
    pub base: Option<Fingerprint>,
    pub updated_at_ms: u64,
    pub project: StudioProject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryState {
    /// Never saved under a name.
    Unnamed,
    /// The saved file is as it was when the edits began; reopening is safe.
    NewerThanSaved,
    /// The saved file changed after the edits began. Do not overwrite it
    /// without asking.
    SavedChangedSince,
    /// The saved file is gone or its drive is disconnected.
    SavedMissing,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCandidate {
    pub draft: Draft,
    pub state: RecoveryState,
    /// What is on disk now, when readable.
    pub saved: Option<Fingerprint>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryStatus {
    pub drafts: Vec<RecoveryCandidate>,
    /// Draft files that could not be read; offered for discard only.
    pub unreadable_drafts: Vec<String>,
    pub interrupted_builds: Vec<InterruptedBuild>,
}

/// Journal of a build in progress. Present on disk only while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildJournal {
    pub schema: u32,
    pub output: String,
    pub pid: u32,
    /// OS creation identity; absent in legacy journals. Never infer ownership from PID alone.
    #[serde(default)]
    pub process_created_at: Option<u64>,
    pub started_at_ms: u64,
    pub phase: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptedBuild {
    pub journal: BuildJournal,
    /// Temporary build files removed during recovery.
    pub removed: Vec<String>,
    /// The previous installer was restored from a half-finished publish.
    pub restored_previous_output: bool,
    /// Files left alone, with the reason.
    pub needs_attention: Vec<String>,
    /// Whether the output path now holds an installer.
    pub output_present: bool,
}

/// Owner of the recovery root. Cheap to construct; holds no handles.
#[derive(Debug, Clone)]
pub struct ProjectStore {
    root: PathBuf,
}

impl ProjectStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The default store under AppWrap's local data folder.
    pub fn default_location() -> crate::Result<Self> {
        Ok(Self::new(crate::paths::app_data_dir()?.join("Recovery")))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    // -- open ---------------------------------------------------------------

    /// Opens a project file or a bare manifest.
    pub fn open(&self, path: &Path) -> Result<OpenedProject, SaveFailure> {
        let (bytes, modified_ms) = read_capped(path)?;
        let fingerprint = Fingerprint::of_bytes(&bytes, modified_ms);
        let text = String::from_utf8(bytes).map_err(|_| {
            failure(
                SaveFailureKind::Invalid,
                path,
                true,
                "the file is not UTF-8 text",
            )
        })?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let (kind, project) = match parse_project(text) {
            Some(project) => (ProjectFileKind::Project, project?),
            None => (
                ProjectFileKind::Manifest,
                StudioProject {
                    appwrap_project: PROJECT_SCHEMA,
                    manifest: ProjectManifest {
                        format: manifest_format_for(path).into(),
                        text: text.to_owned(),
                    },
                    build: BuildSettings::default(),
                    studio: Value::Null,
                },
            ),
        };
        Ok(OpenedProject {
            path: path.to_string_lossy().into_owned(),
            kind,
            project,
            fingerprint,
        })
    }

    /// Current fingerprint of `path`, or `None` when it cannot be read.
    pub fn fingerprint(&self, path: &Path) -> Option<Fingerprint> {
        read_capped(path)
            .ok()
            .map(|(bytes, modified)| Fingerprint::of_bytes(&bytes, modified))
    }

    // -- save ---------------------------------------------------------------

    /// Saves `project` to `path`.
    ///
    /// `expected` is the fingerprint the caller last opened or saved. When
    /// the file on disk no longer matches it (or a file appeared where none
    /// was expected) the save is refused with [`SaveFailureKind::Conflict`]
    /// unless `overwrite_changed` is set after the author confirmed.
    pub fn save(
        &self,
        path: &Path,
        kind: ProjectFileKind,
        project: &StudioProject,
        expected: Option<&Fingerprint>,
        overwrite_changed: bool,
    ) -> Result<SaveReceipt, SaveFailure> {
        validate_project(project)
            .map_err(|message| failure(SaveFailureKind::Invalid, path, true, &message))?;
        let bytes = serialize_for(kind, project)
            .map_err(|message| failure(SaveFailureKind::Invalid, path, true, &message))?;
        if bytes.len() as u64 > MAX_PROJECT_BYTES {
            return Err(failure(
                SaveFailureKind::TooLarge,
                path,
                true,
                "the project is larger than 8 MiB",
            ));
        }
        if !overwrite_changed {
            let current = match read_capped(path) {
                Ok((bytes, modified)) => Some(Fingerprint::of_bytes(&bytes, modified)),
                Err(error) if error.kind == SaveFailureKind::Unavailable && !path.exists() => None,
                Err(error) => return Err(error),
            };
            let conflict = match (expected, &current) {
                (Some(expected), Some(current)) => !expected.same_content(current),
                (None, Some(_)) => true,
                (Some(_), None) => false,
                (None, None) => false,
            };
            if conflict {
                return Err(SaveFailure {
                    kind: SaveFailureKind::Conflict,
                    message: format!(
                        "{} changed on disk since it was opened; your edits were not saved",
                        path.display()
                    ),
                    path: path.to_string_lossy().into_owned(),
                    previous_intact: true,
                    current,
                });
            }
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| {
                failure(
                    SaveFailureKind::Invalid,
                    path,
                    true,
                    "choose a file inside a folder",
                )
            })?;
        if !parent.is_dir() {
            return Err(failure(
                SaveFailureKind::Unavailable,
                path,
                true,
                "the project folder is missing or its drive is disconnected",
            ));
        }
        write_verified_replace(path, &bytes, expected, overwrite_changed)?;
        let saved_at_ms = now_ms();
        let fingerprint = Fingerprint::of_bytes(&bytes, modified_ms(path).unwrap_or(saved_at_ms));
        let mut warnings = Vec::new();
        if let Err(error) = self.keep_known_good(path, &bytes, saved_at_ms) {
            warnings.push(format!(
                "The project was saved, but a known-good copy could not be kept: {error}"
            ));
        }
        // A successful save supersedes the draft for this project.
        let _ = fs::remove_file(self.draft_path(&project_key(path)));
        Ok(SaveReceipt {
            path: path.to_string_lossy().into_owned(),
            kind,
            fingerprint,
            saved_at_ms,
            known_good: self.known_good(path),
            warnings,
        })
    }

    // -- known-good copies --------------------------------------------------

    fn known_good_dir(&self, path: &Path) -> PathBuf {
        self.root.join("known-good").join(project_key(path))
    }

    fn keep_known_good(&self, path: &Path, bytes: &[u8], saved_at_ms: u64) -> std::io::Result<()> {
        let directory = self.known_good_dir(path);
        fs::create_dir_all(&directory)?;
        let name = format!(
            "{saved_at_ms:016}-{}.copy",
            &hex::encode(sha256(bytes))[..12]
        );
        atomic_write(&directory.join(name), bytes)?;
        fs::write(
            directory.join("source.txt"),
            path.to_string_lossy().as_bytes(),
        )?;
        let mut copies = list_copies(&directory);
        copies.sort();
        while copies.len() > KNOWN_GOOD_COPIES {
            let oldest = copies.remove(0);
            let _ = fs::remove_file(oldest);
        }
        Ok(())
    }

    /// Known-good copies of `path`, newest first.
    pub fn known_good(&self, path: &Path) -> Vec<KnownGoodCopy> {
        let mut copies: Vec<KnownGoodCopy> = list_copies(&self.known_good_dir(path))
            .into_iter()
            .filter_map(|copy| {
                let name = copy.file_stem()?.to_str()?.to_owned();
                let (stamp, hash) = name.split_once('-')?;
                Some(KnownGoodCopy {
                    path: copy.to_string_lossy().into_owned(),
                    saved_at_ms: stamp.parse().ok()?,
                    sha256: hash.to_owned(),
                })
            })
            .collect();
        copies.sort_by_key(|item| std::cmp::Reverse(item.saved_at_ms));
        copies
    }

    // -- drafts -------------------------------------------------------------

    fn drafts_dir(&self) -> PathBuf {
        self.root.join("drafts")
    }

    fn draft_path(&self, draft_id: &str) -> PathBuf {
        self.drafts_dir().join(format!("{draft_id}.json"))
    }

    /// Stores the author's current edits as a recovery draft. Secret-shaped
    /// fields in Studio state are removed first; the saved project is never
    /// touched.
    pub fn write_draft(&self, mut draft: Draft) -> crate::Result<Draft> {
        validate_draft_id(&draft.draft_id)?;
        if let Some(path) = &draft.project_path {
            // Named projects always use their path key so a later save of the
            // same file clears the right draft.
            draft.draft_id = project_key(Path::new(path));
        }
        validate_project(&draft.project).map_err(crate::Error::Validation)?;
        draft.schema = PROJECT_SCHEMA;
        draft.updated_at_ms = now_ms();
        scrub_secrets(&mut draft.project.studio);
        let bytes = serde_json::to_vec_pretty(&draft)?;
        if bytes.len() as u64 > MAX_PROJECT_BYTES {
            return Err(crate::Error::Validation(
                "the recovery draft is larger than 8 MiB".into(),
            ));
        }
        let directory = self.drafts_dir();
        fs::create_dir_all(&directory).map_err(|source| crate::Error::Io {
            path: directory.clone(),
            source,
        })?;
        let target = self.draft_path(&draft.draft_id);
        atomic_write(&target, &bytes).map_err(|source| crate::Error::Io {
            path: target,
            source,
        })?;
        Ok(draft)
    }

    pub fn discard_draft(&self, draft_id: &str) -> crate::Result<()> {
        validate_draft_id(draft_id)?;
        match fs::remove_file(self.draft_path(draft_id)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(source) => Err(crate::Error::Io {
                path: self.draft_path(draft_id),
                source,
            }),
        }
    }

    /// Drafts worth offering, newest first. A draft identical to its saved
    /// file is stale and is deleted instead of being offered.
    pub fn recoverable_drafts(&self) -> (Vec<RecoveryCandidate>, Vec<String>) {
        let mut candidates = Vec::new();
        let mut unreadable = Vec::new();
        let Ok(entries) = fs::read_dir(self.drafts_dir()) else {
            return (candidates, unreadable);
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }
            let draft = read_capped(&path)
                .ok()
                .and_then(|(bytes, _)| serde_json::from_slice::<Draft>(&bytes).ok())
                .filter(|draft| {
                    draft.schema == PROJECT_SCHEMA
                        && validate_project(&draft.project).is_ok()
                        && validate_draft_id(&draft.draft_id).is_ok()
                        && path.file_stem().and_then(|value| value.to_str())
                            == Some(draft.draft_id.as_str())
                });
            let Some(draft) = draft else {
                if let Some(id) = path.file_stem().and_then(|value| value.to_str()) {
                    unreadable.push(id.to_owned());
                }
                continue;
            };
            let (state, saved) = match &draft.project_path {
                None => (RecoveryState::Unnamed, None),
                Some(project_path) => {
                    let project_path = Path::new(project_path);
                    match self.fingerprint(project_path) {
                        None => (RecoveryState::SavedMissing, None),
                        Some(saved) => {
                            let kind = draft.kind.unwrap_or(ProjectFileKind::Project);
                            let draft_bytes = serialize_for(kind, &draft.project).ok();
                            if draft_bytes
                                .as_deref()
                                .map(|bytes| hex::encode(sha256(bytes)) == saved.sha256)
                                .unwrap_or(false)
                            {
                                let _ = fs::remove_file(&path);
                                continue;
                            }
                            let unchanged = draft
                                .base
                                .as_ref()
                                .map(|base| base.same_content(&saved))
                                .unwrap_or(false);
                            let state = if unchanged {
                                RecoveryState::NewerThanSaved
                            } else {
                                RecoveryState::SavedChangedSince
                            };
                            (state, Some(saved))
                        }
                    }
                }
            };
            candidates.push(RecoveryCandidate {
                draft,
                state,
                saved,
            });
        }
        candidates.sort_by_key(|item| std::cmp::Reverse(item.draft.updated_at_ms));
        (candidates, unreadable)
    }

    // -- build journal ------------------------------------------------------

    fn builds_dir(&self) -> PathBuf {
        self.root.join("builds")
    }

    fn journal_path(&self, output: &Path) -> PathBuf {
        self.builds_dir()
            .join(format!("{}.json", project_key(output)))
    }

    /// Records that a build of `output` started in this process.
    pub fn begin_build(&self, output: &Path) -> crate::Result<BuildJournal> {
        let journal = BuildJournal {
            schema: PROJECT_SCHEMA,
            output: output.to_string_lossy().into_owned(),
            pid: std::process::id(),
            process_created_at: process_identity(std::process::id())
                .ok()
                .flatten()
                .map(|v| v.0),
            started_at_ms: now_ms(),
            phase: "starting".into(),
        };
        self.write_journal(&journal)?;
        Ok(journal)
    }

    pub fn update_build_phase(&self, journal: &mut BuildJournal, phase: &str) -> crate::Result<()> {
        journal.phase = phase.chars().take(64).collect();
        self.write_journal(journal)
    }

    /// Clears the journal once the build finished, successfully or with a
    /// reported error. Only a crash or power loss leaves a journal behind.
    pub fn end_build(&self, journal: &BuildJournal) {
        let _ = fs::remove_file(self.journal_path(Path::new(&journal.output)));
    }

    fn write_journal(&self, journal: &BuildJournal) -> crate::Result<()> {
        let directory = self.builds_dir();
        fs::create_dir_all(&directory).map_err(|source| crate::Error::Io {
            path: directory,
            source,
        })?;
        let target = self.journal_path(Path::new(&journal.output));
        atomic_write(&target, &serde_json::to_vec_pretty(journal)?).map_err(|source| {
            crate::Error::Io {
                path: target,
                source,
            }
        })
    }

    /// Recovers builds whose process died mid-build. Call once at launch,
    /// before this process starts a build. Removes that process's temporary
    /// files and, if it died between moving the previous installer aside and
    /// publishing the new one, puts the previous installer back. Never
    /// reruns anything.
    pub fn recover_interrupted_builds(&self) -> Vec<InterruptedBuild> {
        let mut recovered = Vec::new();
        let Ok(entries) = fs::read_dir(self.builds_dir()) else {
            return recovered;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(journal) = read_capped(&path)
                .ok()
                .and_then(|(bytes, _)| serde_json::from_slice::<BuildJournal>(&bytes).ok())
            else {
                continue;
            };
            if journal.schema != PROJECT_SCHEMA
                || journal.pid == 0
                || journal_owner_may_be_active(&journal)
            {
                continue;
            }
            let mut result = recover_build(&journal);
            if result.needs_attention.is_empty() {
                let _ = fs::remove_file(&path);
            } else {
                // Keep unresolved recovery evidence after the launch report.
                // A failed restore must not disappear with the live journal.
                let evidence = path.with_extension("recovered.json");
                if atomic_write(
                    &evidence,
                    &serde_json::to_vec_pretty(&result).unwrap_or_default(),
                )
                .is_ok()
                {
                    if let Some(first) = result.needs_attention.first_mut() {
                        first.push_str(&format!(
                            " Recovery evidence was retained at {}.",
                            evidence.display()
                        ));
                    }
                }
                let _ = fs::remove_file(&path);
            }
            recovered.push(result);
        }
        recovered.sort_by_key(|item| std::cmp::Reverse(item.journal.started_at_ms));
        recovered
    }

    /// Everything Studio offers on launch.
    pub fn recovery_status(&self) -> RecoveryStatus {
        let interrupted_builds = self.recover_interrupted_builds();
        let (drafts, unreadable_drafts) = self.recoverable_drafts();
        RecoveryStatus {
            drafts,
            unreadable_drafts,
            interrupted_builds,
        }
    }
}

fn journal_owner_may_be_active(journal: &BuildJournal) -> bool {
    match process_identity(journal.pid) {
        Ok(None) => false,
        Ok(Some((created, running))) => {
            // A reused live PID could own new compiler work with the same prefix.
            // Preserve it too; a stale journal is never authority to disturb that process.
            running
                || journal
                    .process_created_at
                    .is_some_and(|expected| expected != created)
        }
        Err(()) => true, // denied/unknown process state is not evidence of a dead owner
    }
}

#[cfg(windows)]
fn process_identity(pid: u32) -> Result<Option<(u64, bool)>, ()> {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            created: *mut FileTime,
            exited: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    unsafe {
        let handle = OpenProcess(0x0010_1000, 0, pid);
        if handle.is_null() {
            return if GetLastError() == 87 {
                Ok(None)
            } else {
                Err(())
            };
        }
        let (mut created, mut exited, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
        let valid = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        let state = WaitForSingleObject(handle, 0);
        CloseHandle(handle);
        if !valid || !matches!(state, 0 | 258) {
            return Err(());
        }
        Ok(Some((
            ((created.high as u64) << 32) | created.low as u64,
            state == 258,
        )))
    }
}

#[cfg(not(windows))]
fn process_identity(pid: u32) -> Result<Option<(u64, bool)>, ()> {
    if !Path::new("/proc").is_dir() {
        return Err(());
    }
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => {
            let fields = stat.rsplit_once(')').ok_or(())?.1;
            let created = fields
                .split_whitespace()
                .nth(19)
                .ok_or(())?
                .parse()
                .map_err(|_| ())?;
            Ok(Some((created, true)))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

fn recover_build(journal: &BuildJournal) -> InterruptedBuild {
    let output = PathBuf::from(&journal.output);
    let mut removed = Vec::new();
    let mut needs_attention = Vec::new();
    let mut restored_previous_output = false;
    if let (Some(parent), Some(name)) = (
        output.parent(),
        output.file_name().and_then(|value| value.to_str()),
    ) {
        // The compiler names its work files `.appwrap-<pid>-<nanos>.*`.
        let work_prefix = format!(".appwrap-{}-", journal.pid);
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let Some(file_name) = file_name.to_str() else {
                    continue;
                };
                let is_work = file_name.starts_with(&work_prefix)
                    && [".awpkg", ".payload", ".exe", ".tmp"]
                        .iter()
                        .any(|extension| file_name.ends_with(extension));
                if is_work
                    && entry
                        .file_type()
                        .map(|kind| kind.is_file())
                        .unwrap_or(false)
                    && fs::remove_file(entry.path()).is_ok()
                {
                    removed.push(entry.path().to_string_lossy().into_owned());
                }
            }
        }
        let backup = parent.join(format!(".{name}.appwrap-backup-{}", journal.pid));
        if backup.is_file() {
            if output.exists() {
                needs_attention.push(format!(
                    "{} is the installer that was replaced; the new installer was published. Delete the backup once the new one is verified.",
                    backup.display()
                ));
            } else if fs::rename(&backup, &output).is_ok() {
                restored_previous_output = true;
            } else {
                needs_attention.push(format!(
                    "The previous installer is at {}; it could not be moved back automatically.",
                    backup.display()
                ));
            }
        }
        let receipt = output.with_extension("build.json");
        if let Some(receipt_name) = receipt.file_name().and_then(|name| name.to_str()) {
            let backup = parent.join(format!(".{receipt_name}.appwrap-backup-{}", journal.pid));
            if backup.is_file() {
                needs_attention.push(format!("The previous build receipt is retained at {}. Review it together with the installer backup; no receipt was restored or deleted automatically.", backup.display()));
            }
        }
    }
    InterruptedBuild {
        journal: journal.clone(),
        removed,
        restored_previous_output,
        needs_attention,
        output_present: output.is_file(),
    }
}

// -- helpers ------------------------------------------------------------------

fn failure(kind: SaveFailureKind, path: &Path, previous_intact: bool, detail: &str) -> SaveFailure {
    SaveFailure {
        kind,
        message: format!("{}: {detail}", path.display()),
        path: path.to_string_lossy().into_owned(),
        previous_intact,
        current: None,
    }
}

/// Maps an I/O error to what the author needs to know.
pub fn classify_io(error: &std::io::Error) -> SaveFailureKind {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge => {
            return SaveFailureKind::DiskFull
        }
        ErrorKind::ReadOnlyFilesystem | ErrorKind::PermissionDenied => {
            return SaveFailureKind::ReadOnly
        }
        ErrorKind::NotFound | ErrorKind::NotConnected => return SaveFailureKind::Unavailable,
        _ => {}
    }
    // Windows codes the standard library does not map to a kind.
    match error.raw_os_error() {
        Some(39 | 112) => SaveFailureKind::DiskFull, // HANDLE_DISK_FULL, DISK_FULL
        Some(19) => SaveFailureKind::ReadOnly,       // WRITE_PROTECT
        Some(15 | 21 | 53 | 55 | 64 | 67 | 1167) => SaveFailureKind::Unavailable,
        _ => SaveFailureKind::Io,
    }
}

fn io_failure(path: &Path, error: &std::io::Error, previous_intact: bool) -> SaveFailure {
    let kind = classify_io(error);
    let detail = match kind {
        SaveFailureKind::DiskFull => "the disk is full".to_owned(),
        SaveFailureKind::ReadOnly => {
            "the file or folder is read-only or access was denied".to_owned()
        }
        SaveFailureKind::Unavailable => {
            "the file, folder, or drive is unavailable or disconnected".to_owned()
        }
        _ => error.to_string(),
    };
    failure(kind, path, previous_intact, &detail)
}

fn read_capped(path: &Path) -> Result<(Vec<u8>, u64), SaveFailure> {
    let file = File::open(path).map_err(|error| io_failure(path, &error, true))?;
    let metadata = file
        .metadata()
        .map_err(|error| io_failure(path, &error, true))?;
    if metadata.len() > MAX_PROJECT_BYTES {
        return Err(failure(
            SaveFailureKind::TooLarge,
            path,
            true,
            "the file is larger than 8 MiB",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_PROJECT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_failure(path, &error, true))?;
    // Metadata is a snapshot. A file may grow after the initial size check.
    if bytes.len() as u64 > MAX_PROJECT_BYTES {
        return Err(failure(
            SaveFailureKind::TooLarge,
            path,
            true,
            "the file grew beyond 8 MiB while it was being read",
        ));
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    Ok((bytes, modified))
}

fn modified_ms(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis() as u64)
}

/// Writes `bytes` beside `path`, flushes, reads back and compares, then
/// atomically replaces `path`. Any failure leaves `path` untouched.
fn write_verified_replace(
    path: &Path,
    bytes: &[u8],
    expected: Option<&Fingerprint>,
    overwrite_changed: bool,
) -> Result<(), SaveFailure> {
    let temporary = temporary_sibling(path);
    let cleanup = |error: SaveFailure| {
        let _ = fs::remove_file(&temporary);
        error
    };
    write_synced(&temporary, bytes).map_err(|error| cleanup(io_failure(path, &error, true)))?;
    let readback = fs::read(&temporary).map_err(|error| cleanup(io_failure(path, &error, true)))?;
    if readback != bytes {
        return Err(cleanup(failure(
            SaveFailureKind::VerifyFailed,
            path,
            true,
            "the saved bytes did not read back correctly; the previous file was kept",
        )));
    }
    // Recheck immediately before the atomic rename. Slow disks or external
    // editors can change the destination after the initial conflict check.
    if !overwrite_changed {
        let current = match read_capped(path) {
            Ok((existing, modified)) => Some(Fingerprint::of_bytes(&existing, modified)),
            Err(error) if error.kind == SaveFailureKind::Unavailable && !path.exists() => None,
            Err(error) => return Err(cleanup(error)),
        };
        let conflict = match (expected, &current) {
            (Some(expected), Some(current)) => !expected.same_content(current),
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (None, None) => false,
        };
        if conflict {
            return Err(cleanup(SaveFailure {
                kind: SaveFailureKind::Conflict,
                message: format!(
                    "{} changed on disk while the save was being prepared; your edits were not saved",
                    path.display()
                ),
                path: path.to_string_lossy().into_owned(),
                previous_intact: true,
                current,
            }));
        }
    }
    fs::rename(&temporary, path).map_err(|error| cleanup(io_failure(path, &error, true)))?;
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = temporary_sibling(path);
    let result = write_synced(&temporary, bytes).and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn temporary_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("project");
    let unique = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    path.with_file_name(format!(".{name}.appwrap-save-{unique}.tmp"))
}

fn list_copies(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("copy"))
                .collect()
        })
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Stable per-file key used for drafts, known-good copies and journals.
/// Windows paths compare case-insensitively.
pub fn project_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let normalized = if cfg!(windows) {
        text.replace('/', "\\").to_lowercase()
    } else {
        text.into_owned()
    };
    hex::encode(&sha256(normalized.as_bytes())[..12])
}

fn validate_draft_id(id: &str) -> crate::Result<()> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(crate::Error::Validation("invalid recovery draft id".into()));
    }
    Ok(())
}

fn validate_project(project: &StudioProject) -> Result<(), String> {
    if project.appwrap_project != PROJECT_SCHEMA {
        return Err(format!(
            "unsupported project schema {}; this AppWrap reads schema {PROJECT_SCHEMA}",
            project.appwrap_project
        ));
    }
    if !matches!(project.manifest.format.as_str(), "toml" | "json") {
        return Err("the package definition format must be toml or json".into());
    }
    if project.manifest.text.len() > 4 * 1024 * 1024 {
        return Err("the package definition exceeds 4 MiB".into());
    }
    Ok(())
}

fn serialize_for(kind: ProjectFileKind, project: &StudioProject) -> Result<Vec<u8>, String> {
    match kind {
        ProjectFileKind::Manifest => Ok(project.manifest.text.as_bytes().to_vec()),
        ProjectFileKind::Project => {
            let mut bytes =
                serde_json::to_vec_pretty(project).map_err(|error| error.to_string())?;
            bytes.push(b'\n');
            Ok(bytes)
        }
    }
}

/// `Some` when `text` is a project document (valid or not), `None` when it
/// should be treated as a bare manifest.
fn parse_project(text: &str) -> Option<Result<StudioProject, SaveFailure>> {
    let value: Value = serde_json::from_str(text).ok()?;
    value.get("appwrapProject")?;
    Some(
        serde_json::from_value::<StudioProject>(value)
            .map_err(|error| SaveFailure {
                kind: SaveFailureKind::Invalid,
                message: format!("the project file is damaged: {error}"),
                path: String::new(),
                previous_intact: true,
                current: None,
            })
            .and_then(|project| {
                validate_project(&project)
                    .map(|()| project)
                    .map_err(|message| SaveFailure {
                        kind: SaveFailureKind::Invalid,
                        message,
                        path: String::new(),
                        previous_intact: true,
                        current: None,
                    })
            }),
    )
}

fn manifest_format_for(path: &Path) -> &'static str {
    match path.extension().and_then(|value| value.to_str()) {
        Some(extension) if extension.eq_ignore_ascii_case("json") => "json",
        _ => "toml",
    }
}

/// Removes secret-shaped keys from free-form Studio state so drafts never
/// persist passwords, tokens, or key material typed into a form.
pub fn scrub_secrets(value: &mut Value) {
    const MARKERS: [&str; 8] = [
        "password",
        "passphrase",
        "secret",
        "token",
        "privatekey",
        "private_key",
        "apikey",
        "api_key",
    ];
    match value {
        Value::Object(map) => {
            map.retain(|key, _| {
                let lower = key.to_ascii_lowercase();
                !MARKERS.iter().any(|marker| lower.contains(marker))
            });
            for nested in map.values_mut() {
                scrub_secrets(nested);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(scrub_secrets),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn recovery_preserves_live_owner_and_reused_pid_journals() {
        let root = tempfile::tempdir().unwrap();
        let store = super::ProjectStore::new(root.path().join("recovery"));
        let output = root.path().join("Setup.exe");
        let mut journal = store.begin_build(&output).unwrap();
        let work = root
            .path()
            .join(format!(".appwrap-{}-123.payload", journal.pid));
        std::fs::write(&work, b"active work").unwrap();
        assert!(super::journal_owner_may_be_active(&journal));
        assert!(store.recover_interrupted_builds().is_empty());
        assert!(work.exists());
        journal.process_created_at = Some(journal.process_created_at.unwrap_or(0) ^ 1);
        store.write_journal(&journal).unwrap();
        assert!(super::journal_owner_may_be_active(&journal));
        assert!(store.recover_interrupted_builds().is_empty());
        assert!(work.exists());
    }

    #[test]
    fn malformed_recovery_journal_is_preserved_as_unknown() {
        let root = tempfile::tempdir().unwrap();
        let store = super::ProjectStore::new(root.path());
        std::fs::create_dir_all(store.builds_dir()).unwrap();
        let path = store.builds_dir().join("unknown.json");
        std::fs::write(&path, b"incomplete journal").unwrap();
        assert!(store.recover_interrupted_builds().is_empty());
        assert_eq!(std::fs::read(path).unwrap(), b"incomplete journal");
    }
    use super::*;

    fn project(text: &str) -> StudioProject {
        StudioProject {
            appwrap_project: PROJECT_SCHEMA,
            manifest: ProjectManifest {
                format: "toml".into(),
                text: text.into(),
            },
            build: BuildSettings {
                source_root: "C:\\src".into(),
                output_path: "C:\\out\\Setup.exe".into(),
                signing_key: "C:\\keys\\release.key".into(),
                key_id: "release".into(),
                ..BuildSettings::default()
            },
            studio: serde_json::json!({ "fileEdits": {} }),
        }
    }

    fn setup() -> (tempfile::TempDir, ProjectStore, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let store = ProjectStore::new(temp.path().join("Recovery"));
        let folder = temp.path().join("work");
        fs::create_dir_all(&folder).unwrap();
        (temp, store, folder)
    }

    #[test]
    fn save_round_trips_and_keeps_known_good_copies() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let first = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 1"),
                None,
                false,
            )
            .unwrap();
        let opened = store.open(&path).unwrap();
        assert_eq!(opened.kind, ProjectFileKind::Project);
        assert_eq!(opened.project, project("a = 1"));
        assert_eq!(opened.fingerprint.sha256, first.fingerprint.sha256);
        let mut expected = first.fingerprint;
        for index in 0..7 {
            let receipt = store
                .save(
                    &path,
                    ProjectFileKind::Project,
                    &project(&format!("a = {}", index + 2)),
                    Some(&expected),
                    false,
                )
                .unwrap();
            expected = receipt.fingerprint;
        }
        let copies = store.known_good(&path);
        assert_eq!(copies.len(), KNOWN_GOOD_COPIES);
        // Newest copy matches the file on disk.
        assert_eq!(fs::read(&copies[0].path).unwrap(), fs::read(&path).unwrap());
        // No temporary files are left beside the project.
        let leftovers: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn save_refuses_to_overwrite_a_file_changed_on_disk() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let receipt = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 1"),
                None,
                false,
            )
            .unwrap();
        fs::write(&path, b"{\"appwrapProject\":1,\"manifest\":{\"format\":\"toml\",\"text\":\"changed elsewhere\"}}").unwrap();
        let before = fs::read(&path).unwrap();
        let error = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                Some(&receipt.fingerprint),
                false,
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert!(error.previous_intact);
        assert!(error.current.is_some());
        assert_eq!(fs::read(&path).unwrap(), before);
        // After the author confirms, the overwrite goes through.
        store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                Some(&receipt.fingerprint),
                true,
            )
            .unwrap();
        assert_eq!(store.open(&path).unwrap().project, project("a = 2"));
    }

    #[test]
    fn save_as_refuses_an_existing_file_unless_confirmed() {
        let (_temp, store, folder) = setup();
        let path = folder.join("taken.awproj");
        fs::write(&path, b"existing").unwrap();
        let error = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 1"),
                None,
                false,
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert_eq!(fs::read(&path).unwrap(), b"existing");
    }

    #[test]
    fn save_reports_a_missing_folder_and_keeps_nothing_half_written() {
        let (_temp, store, folder) = setup();
        let path = folder.join("gone").join("demo.awproj");
        let error = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 1"),
                None,
                false,
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Unavailable);
        assert!(error.previous_intact);
    }

    #[test]
    fn manifest_files_save_as_plain_text() {
        let (_temp, store, folder) = setup();
        let path = folder.join("package.toml");
        fs::write(&path, "schema_version = 1\n").unwrap();
        let opened = store.open(&path).unwrap();
        assert_eq!(opened.kind, ProjectFileKind::Manifest);
        assert_eq!(opened.project.manifest.format, "toml");
        let mut edited = opened.project.clone();
        edited.manifest.text = "schema_version = 1\n# edited\n".into();
        store
            .save(
                &path,
                ProjectFileKind::Manifest,
                &edited,
                Some(&opened.fingerprint),
                false,
            )
            .unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "schema_version = 1\n# edited\n"
        );
    }

    #[test]
    fn damaged_project_is_reported_not_treated_as_a_manifest() {
        let (_temp, store, folder) = setup();
        let path = folder.join("broken.awproj");
        fs::write(
            &path,
            b"{\"appwrapProject\": 99, \"manifest\": {\"format\": \"toml\", \"text\": \"\"}}",
        )
        .unwrap();
        let error = store.open(&path).unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Invalid);
    }

    #[test]
    fn drafts_are_scrubbed_and_cleared_by_a_save() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let saved = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 1"),
                None,
                false,
            )
            .unwrap();
        let mut edited = project("a = 2");
        edited.studio = serde_json::json!({
            "fileEdits": { "App.exe": { "role": "main" } },
            "signingPassword": "hunter2",
            "nested": [{ "apiToken": "abc", "keep": 1 }],
        });
        let draft = store
            .write_draft(Draft {
                schema: 0,
                draft_id: "ignored".into(),
                project_path: Some(path.to_string_lossy().into_owned()),
                kind: Some(ProjectFileKind::Project),
                base: Some(saved.fingerprint.clone()),
                updated_at_ms: 0,
                project: edited,
            })
            .unwrap();
        let stored = fs::read_to_string(store.draft_path(&draft.draft_id)).unwrap();
        assert!(!stored.contains("hunter2"));
        assert!(!stored.contains("abc"));
        assert!(stored.contains("\"keep\""));
        let (candidates, _) = store.recoverable_drafts();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].state, RecoveryState::NewerThanSaved);
        // Saving the project supersedes its draft.
        store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                Some(&saved.fingerprint),
                false,
            )
            .unwrap();
        assert!(store.recoverable_drafts().0.is_empty());
    }

    #[test]
    fn recovery_flags_a_saved_file_that_changed_after_the_draft() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let saved = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 1"),
                None,
                false,
            )
            .unwrap();
        store
            .write_draft(Draft {
                schema: 0,
                draft_id: "x".into(),
                project_path: Some(path.to_string_lossy().into_owned()),
                kind: Some(ProjectFileKind::Project),
                base: Some(saved.fingerprint.clone()),
                updated_at_ms: 0,
                project: project("draft edits"),
            })
            .unwrap();
        // Someone saves the file elsewhere afterwards.
        store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("newer saved work"),
                Some(&saved.fingerprint),
                false,
            )
            .unwrap();
        // The save above cleared the draft (same project); recreate it.
        store
            .write_draft(Draft {
                schema: 0,
                draft_id: "x".into(),
                project_path: Some(path.to_string_lossy().into_owned()),
                kind: Some(ProjectFileKind::Project),
                base: Some(saved.fingerprint),
                updated_at_ms: 0,
                project: project("draft edits"),
            })
            .unwrap();
        let (candidates, _) = store.recoverable_drafts();
        assert_eq!(candidates[0].state, RecoveryState::SavedChangedSince);
    }

    #[test]
    fn unnamed_and_missing_projects_are_offered_and_stale_drafts_dropped() {
        let (_temp, store, folder) = setup();
        let draft = |id: &str, path: Option<String>, text: &str| Draft {
            schema: 0,
            draft_id: id.into(),
            project_path: path,
            kind: Some(ProjectFileKind::Project),
            base: None,
            updated_at_ms: 0,
            project: project(text),
        };
        store
            .write_draft(draft("untitled-1", None, "a = 1"))
            .unwrap();
        let missing = folder.join("missing.awproj").to_string_lossy().into_owned();
        store
            .write_draft(draft("m", Some(missing), "a = 1"))
            .unwrap();
        let same = folder.join("same.awproj");
        store
            .save(
                &same,
                ProjectFileKind::Project,
                &project("a = 1"),
                None,
                false,
            )
            .unwrap();
        store
            .write_draft(draft(
                "s",
                Some(same.to_string_lossy().into_owned()),
                "a = 1",
            ))
            .unwrap();
        fs::write(store.drafts_dir().join("corrupt.json"), b"{not json").unwrap();
        let (candidates, unreadable) = store.recoverable_drafts();
        let states: Vec<_> = candidates.iter().map(|candidate| candidate.state).collect();
        assert!(states.contains(&RecoveryState::Unnamed));
        assert!(states.contains(&RecoveryState::SavedMissing));
        assert_eq!(candidates.len(), 2, "identical draft must be dropped");
        assert_eq!(unreadable, vec!["corrupt".to_string()]);
        store.discard_draft("corrupt").unwrap();
        assert!(store.recoverable_drafts().1.is_empty());
        assert!(store.discard_draft("../escape").is_err());
    }

    #[test]
    fn interrupted_build_cleans_work_files_and_restores_previous_output() {
        let (_temp, store, folder) = setup();
        let output = folder.join("Setup.exe");
        let journal = BuildJournal {
            schema: PROJECT_SCHEMA,
            output: output.to_string_lossy().into_owned(),
            pid: u32::MAX - 7,
            process_created_at: None,
            started_at_ms: 1,
            phase: "signing".into(),
        };
        store.write_journal(&journal).unwrap();
        let work = folder.join(format!(".appwrap-{}-123.payload", journal.pid));
        let other = folder.join(".appwrap-1-123.payload");
        fs::write(&work, b"partial").unwrap();
        fs::write(&other, b"someone else's").unwrap();
        // Died after moving the previous installer aside.
        let backup = folder.join(format!(".Setup.exe.appwrap-backup-{}", journal.pid));
        fs::write(&backup, b"previous installer").unwrap();
        let status = store.recovery_status();
        assert_eq!(status.interrupted_builds.len(), 1);
        let build = &status.interrupted_builds[0];
        assert_eq!(build.journal.phase, "signing");
        assert!(build.restored_previous_output);
        assert!(build.output_present);
        assert_eq!(fs::read(&output).unwrap(), b"previous installer");
        assert!(!work.exists());
        assert!(other.exists(), "another process's files are left alone");
        // Reported once.
        assert!(store.recovery_status().interrupted_builds.is_empty());
    }

    #[test]
    fn interrupted_build_after_publish_keeps_both_and_explains() {
        let (_temp, store, folder) = setup();
        let output = folder.join("Setup.exe");
        fs::write(&output, b"new installer").unwrap();
        let journal = BuildJournal {
            schema: PROJECT_SCHEMA,
            output: output.to_string_lossy().into_owned(),
            pid: u32::MAX - 9,
            process_created_at: None,
            started_at_ms: 1,
            phase: "writing-receipt".into(),
        };
        store.write_journal(&journal).unwrap();
        let backup = folder.join(format!(".Setup.exe.appwrap-backup-{}", journal.pid));
        fs::write(&backup, b"previous installer").unwrap();
        let build = store.recover_interrupted_builds().remove(0);
        assert!(!build.restored_previous_output);
        assert_eq!(build.needs_attention.len(), 1);
        assert_eq!(fs::read(&output).unwrap(), b"new installer");
        assert!(backup.exists());
    }

    #[test]
    fn current_process_build_is_not_treated_as_interrupted() {
        let (_temp, store, folder) = setup();
        let mut journal = store.begin_build(&folder.join("Setup.exe")).unwrap();
        store.update_build_phase(&mut journal, "signing").unwrap();
        assert!(store.recover_interrupted_builds().is_empty());
        store.end_build(&journal);
        assert!(!store.journal_path(&folder.join("Setup.exe")).exists());
    }

    #[test]
    fn io_errors_are_classified_for_the_author() {
        use std::io::Error as IoError;
        assert_eq!(
            classify_io(&IoError::from_raw_os_error(112)),
            if cfg!(windows) {
                SaveFailureKind::DiskFull
            } else {
                classify_io(&IoError::from_raw_os_error(112))
            }
        );
        assert_eq!(
            classify_io(&IoError::from(ErrorKind::StorageFull)),
            SaveFailureKind::DiskFull
        );
        assert_eq!(
            classify_io(&IoError::from(ErrorKind::PermissionDenied)),
            SaveFailureKind::ReadOnly
        );
        assert_eq!(
            classify_io(&IoError::from(ErrorKind::NotFound)),
            SaveFailureKind::Unavailable
        );
    }

    #[test]
    fn oversized_recovery_json_is_bounded_and_preserved() {
        let (_temp, store, folder) = setup();
        fs::create_dir_all(store.drafts_dir()).unwrap();
        let draft_path = store.draft_path("oversized-draft");
        File::create(&draft_path)
            .unwrap()
            .set_len(MAX_PROJECT_BYTES + 1)
            .unwrap();
        let (drafts, unreadable) = store.recoverable_drafts();
        assert!(drafts.is_empty());
        assert_eq!(unreadable, vec!["oversized-draft"]);
        assert_eq!(
            fs::metadata(&draft_path).unwrap().len(),
            MAX_PROJECT_BYTES + 1
        );
        fs::create_dir_all(store.builds_dir()).unwrap();
        let output = folder.join("Setup.exe");
        fs::write(&output, b"verified prior output").unwrap();
        let journal_path = store.journal_path(&output);
        File::create(&journal_path)
            .unwrap()
            .set_len(MAX_PROJECT_BYTES + 1)
            .unwrap();
        assert!(store.recover_interrupted_builds().is_empty());
        assert!(journal_path.exists());
        assert_eq!(fs::read(&output).unwrap(), b"verified prior output");
    }

    #[test]
    fn mismatched_recovery_draft_identity_is_preserved_as_unreadable() {
        let (_temp, store, _folder) = setup();
        fs::create_dir_all(store.drafts_dir()).unwrap();
        let draft = Draft {
            schema: PROJECT_SCHEMA,
            draft_id: "different-draft".into(),
            project_path: None,
            kind: None,
            base: None,
            updated_at_ms: 1,
            project: project("schema_version = 1"),
        };
        let path = store.draft_path("actual-draft");
        let bytes = serde_json::to_vec(&draft).unwrap();
        fs::write(&path, &bytes).unwrap();
        let (candidates, unreadable) = store.recoverable_drafts();
        assert!(candidates.is_empty());
        assert_eq!(unreadable, vec!["actual-draft"]);
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn project_keys_ignore_case_on_windows() {
        let left = project_key(Path::new("C:\\Work\\Demo.awproj"));
        let right = project_key(Path::new("c:/work/demo.awproj"));
        assert_eq!(left == right, cfg!(windows));
    }
}

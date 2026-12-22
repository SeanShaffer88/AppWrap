//! Studio project persistence and work recovery.
//!
//! This module protects the author's *work*, separately from installer
//! rollback. It provides:
//!
//! * a project document ([`StudioProject`]) holding the package definition and
//!   the Studio build settings that are not part of the manifest;
//! * dependable saves ([`ProjectStore::save`]): the new bytes are written to a
//!   temporary file beside the target, flushed, read back, and checked before
//!   publication. The destination is checked again after staging;
//!   a new path is published without replacing a file that appeared there.
//!   Windows updates verify the file actually displaced and retain it on a
//!   conflict rather than replacing whatever occupies the project path again;
//! * a small rotation of known-good copies of every verified save;
//! * recovery drafts ([`ProjectStore::write_draft`]) kept apart from the saved
//!   project, with secret-shaped fields removed;
//! * a build journal for reporting unfinished work without changing build files.
//!
//! Everything lives under one recovery root (by default
//! `%LOCALAPPDATA%\AppWrap\Recovery`, which follows the portable launcher's
//! redirect), so nothing is written beside the user's project except the
//! project file itself, its short-lived temporary, and a same-volume
//! Windows replacement backup when the result cannot be confirmed.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::integrity::sha256;

#[cfg(windows)]
mod windows_publish;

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

/// Build-machine settings. Private keys are referenced by path, not stored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BuildSettings {
    pub source_root: String,
    pub output_path: String,
    pub runtime_template: String,
    pub signing_key: String,
    pub key_id: String,
    pub hardware_id: String,
    /// Preserve legacy projects without applying newly inferred artwork.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub detect_wizard_icon: bool,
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

/// Why a save did not complete or could not be confirmed.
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
    /// Windows started replacing the file, but the outcome could not be
    /// confirmed. Do not offer the ordinary retry over the live path.
    PublicationConflict,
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

/// Last recorded state of one build. An abandoned build leaves its record for review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildJournal {
    pub schema: u32,
    pub output: String,
    pub pid: u32,
    pub started_at_ms: u64,
    pub phase: String,
    /// Legacy output-keyed journals have no attempt ID and are report-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
}

/// In-process ownership of a single build record. Dropping it gives up active
/// ownership but leaves the record for review. Only a verified finish removes it.
#[derive(Debug)]
pub struct BuildAttempt {
    id: String,
    path: PathBuf,
    journal: BuildJournal,
}

static ACTIVE_BUILD_ATTEMPTS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static KNOWN_GOOD_WRITE: Mutex<()> = Mutex::new(());

fn active_build_attempts() -> MutexGuard<'static, BTreeSet<String>> {
    ACTIVE_BUILD_ATTEMPTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Drop for BuildAttempt {
    fn drop(&mut self) {
        active_build_attempts().remove(&self.id);
    }
}

fn valid_attempt_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn journal_io(path: &Path, source: std::io::Error) -> crate::Error {
    crate::Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptedBuild {
    pub journal: BuildJournal,
    /// Reserved for a verified rebuild recovery; the read-only report removes nothing.
    pub removed: Vec<String>,
    /// True only when a previous installer was verified and restored.
    pub restored_previous_output: bool,
    /// Files left alone, with the reason.
    pub needs_attention: Vec<String>,
    /// True only when recovery inspected and verified an installer at the output path.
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
    /// `expected` is the fingerprint the caller opened, saved, or explicitly
    /// chose to replace. `None` always means create only. If the destination
    /// changed, return its current fingerprint so any retry needs a new choice.
    pub fn save(
        &self,
        path: &Path,
        kind: ProjectFileKind,
        project: &StudioProject,
        expected: Option<&Fingerprint>,
    ) -> Result<SaveReceipt, SaveFailure> {
        self.save_before_publish(path, kind, project, expected, || {})
    }

    fn save_before_publish(
        &self,
        path: &Path,
        kind: ProjectFileKind,
        project: &StudioProject,
        expected: Option<&Fingerprint>,
        before_publish: impl FnOnce(),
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
        check_save_target(path, expected)?;
        let staged = stage_verified_project(parent, path, &bytes)?;
        before_publish();
        let fingerprint = Fingerprint::of_bytes(&bytes, 0);
        let mut warnings = publish_staged_project(staged, path, expected, &fingerprint)?
            .into_iter()
            .collect::<Vec<_>>();
        let saved_at_ms = now_ms();
        let fingerprint = Fingerprint {
            modified_ms: modified_ms(path).unwrap_or(saved_at_ms),
            ..fingerprint
        };
        if let Err(error) = self.keep_known_good(path, &bytes, saved_at_ms) {
            warnings.push(format!(
                "The project was saved, but a known-good copy could not be kept: {error}"
            ));
        }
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
        // Millisecond clocks can tie and can move backwards. Allocate a
        // monotonically increasing filename stamp from the existing copies
        // instead of letting hash text decide which copy survives pruning.
        // This lock serializes copy bookkeeping within this Studio process.
        let _guard = KNOWN_GOOD_WRITE
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let directory = self.known_good_dir(path);
        fs::create_dir_all(&directory)?;
        let stamp = match list_copies(&directory)
            .iter()
            .filter_map(|copy| known_good_parts(copy).map(|(stamp, _)| stamp))
            .max()
        {
            Some(latest) => saved_at_ms.max(latest.checked_add(1).ok_or_else(|| {
                std::io::Error::other("known-good copy timestamp is out of range")
            })?),
            None => saved_at_ms,
        };
        let name = format!("{stamp:016}-{}.copy", &hex::encode(sha256(bytes))[..12]);
        atomic_write(&directory.join(name), bytes)?;
        fs::write(
            directory.join("source.txt"),
            path.to_string_lossy().as_bytes(),
        )?;
        let mut copies: Vec<_> = list_copies(&directory)
            .into_iter()
            .filter_map(|copy| {
                let stamp = known_good_parts(&copy)?.0;
                Some((stamp, copy))
            })
            .collect();
        copies.sort();
        while copies.len() > KNOWN_GOOD_COPIES {
            let (_, oldest) = copies.remove(0);
            let _ = fs::remove_file(oldest);
        }
        Ok(())
    }

    /// Known-good copies of `path`, newest first.
    pub fn known_good(&self, path: &Path) -> Vec<KnownGoodCopy> {
        let mut copies: Vec<KnownGoodCopy> = list_copies(&self.known_good_dir(path))
            .into_iter()
            .filter_map(|copy| {
                let (stamp, hash) = known_good_parts(&copy)?;
                Some(KnownGoodCopy {
                    path: copy.to_string_lossy().into_owned(),
                    saved_at_ms: stamp,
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
        // Each editor owns a unique draft ID. A second editor may be
        // changing the same project independently.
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

    /// Drafts worth offering, newest first. Identical drafts are hidden,
    /// not removed: another editor could be writing one at the same time.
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
                        && path.file_stem().and_then(|stem| stem.to_str())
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

    fn legacy_journal_path(&self, output: &Path) -> PathBuf {
        self.builds_dir()
            .join(format!("{}.json", project_key(output)))
    }

    fn attempt_journal_path(&self, id: &str) -> PathBuf {
        self.builds_dir().join(format!("attempt-{id}.json"))
    }

    /// Create and flush a record before the caller starts compiling. A second
    /// build of the same destination gets a separate record, not a shared slot.
    pub fn begin_build(&self, output: &Path) -> crate::Result<BuildAttempt> {
        let directory = self.builds_dir();
        fs::create_dir_all(&directory).map_err(|source| journal_io(&directory, source))?;
        let mut token = [0; 16];
        rand::rngs::OsRng
            .try_fill_bytes(&mut token)
            .map_err(|error| {
                crate::Error::message(format!("Cannot make a build attempt ID: {error}"))
            })?;
        let id = hex::encode(token);
        if !active_build_attempts().insert(id.clone()) {
            return Err(crate::Error::message("Build attempt ID is already active"));
        }
        let attempt = BuildAttempt {
            path: self.attempt_journal_path(&id),
            journal: BuildJournal {
                schema: PROJECT_SCHEMA,
                output: output.to_string_lossy().into_owned(),
                pid: std::process::id(),
                started_at_ms: now_ms(),
                phase: "starting".into(),
                attempt_id: Some(id.clone()),
            },
            id,
        };
        // write_synced uses create_new; an existing journal can never be replaced
        // here. On write failure compilation does not start.
        let bytes = serde_json::to_vec_pretty(&attempt.journal)?;
        write_synced(&attempt.path, &bytes).map_err(|source| journal_io(&attempt.path, source))?;
        Ok(attempt)
    }

    fn verify_attempt(&self, attempt: &BuildAttempt) -> crate::Result<()> {
        if attempt.path != self.attempt_journal_path(&attempt.id) {
            return Err(crate::Error::message(
                "Build attempt belongs to a different recovery store",
            ));
        }
        let (bytes, _) =
            read_capped(&attempt.path).map_err(|error| crate::Error::message(error.to_string()))?;
        let recorded: BuildJournal = serde_json::from_slice(&bytes)?;
        if recorded != attempt.journal {
            return Err(crate::Error::message(
                "Build record changed; it was left for review",
            ));
        }
        Ok(())
    }

    pub fn update_build_phase(&self, attempt: &mut BuildAttempt, phase: &str) -> crate::Result<()> {
        self.verify_attempt(attempt)?;
        let mut next = attempt.journal.clone();
        next.phase = phase.chars().take(64).collect();
        atomic_write(&attempt.path, &serde_json::to_vec_pretty(&next)?)
            .map_err(|source| journal_io(&attempt.path, source))?;
        attempt.journal = next;
        Ok(())
    }

    /// Clear only this owner's verified record. A missing or changed record
    /// cannot authorize deleting any other attempt's work.
    pub fn end_build(&self, attempt: BuildAttempt) -> crate::Result<()> {
        self.verify_attempt(&attempt)?;
        fs::remove_file(&attempt.path).map_err(|source| journal_io(&attempt.path, source))
    }

    /// Reports records not owned by an active attempt in this process. A process
    /// ID does not prove that a record is live, even when Windows reuses our ID.
    /// Discovery remains read-only; it does not claim any files were recovered.
    pub fn recover_interrupted_builds(&self) -> Vec<InterruptedBuild> {
        let mut recovered = Vec::new();
        let Ok(entries) = fs::read_dir(self.builds_dir()) else {
            return recovered;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("json")
                || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            let Some(journal) = read_capped(&path)
                .ok()
                .and_then(|(bytes, _)| serde_json::from_slice::<BuildJournal>(&bytes).ok())
            else {
                continue;
            };
            if journal.schema != PROJECT_SCHEMA {
                continue;
            }
            let has_expected_path = match journal.attempt_id.as_deref() {
                Some(id) => {
                    valid_attempt_id(id)
                        && path == self.attempt_journal_path(id)
                        && !active_build_attempts().contains(id)
                }
                None => path == self.legacy_journal_path(Path::new(&journal.output)),
            };
            if has_expected_path {
                recovered.push(report_build(journal));
            }
        }
        recovered.sort_by(|left, right| {
            right
                .journal
                .started_at_ms
                .cmp(&left.journal.started_at_ms)
                .then_with(|| left.journal.attempt_id.cmp(&right.journal.attempt_id))
                .then_with(|| left.journal.output.cmp(&right.journal.output))
        });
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

fn report_build(journal: BuildJournal) -> InterruptedBuild {
    // Do not inspect or modify neighboring output files based on a journal.
    // Another Studio window or compiler can still be using them.
    InterruptedBuild {
        journal,
        removed: Vec::new(),
        restored_previous_output: false,
        needs_attention: vec![
            "AppWrap did not change the output or its files. Check whether the other build is still running before you retry.".into(),
        ],
        output_present: false,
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

fn save_target(path: &Path) -> Result<Option<Fingerprint>, SaveFailure> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => {
            let (bytes, modified) = read_capped(path)?;
            Ok(Some(Fingerprint::of_bytes(&bytes, modified)))
        }
        Ok(_) => Err(failure(
            SaveFailureKind::Invalid,
            path,
            true,
            "choose a regular project file, not a folder or link",
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_failure(path, &error, true)),
    }
}

fn save_conflict(path: &Path, current: Option<Fingerprint>) -> SaveFailure {
    SaveFailure {
        kind: SaveFailureKind::Conflict,
        message: format!(
            "{} changed, appeared, or moved before it could be saved",
            path.display()
        ),
        path: path.to_string_lossy().into_owned(),
        previous_intact: current.is_some(),
        current,
    }
}

fn check_save_target(path: &Path, expected: Option<&Fingerprint>) -> Result<(), SaveFailure> {
    let current = save_target(path)?;
    match (expected, current.as_ref()) {
        (Some(expected), Some(current)) if expected.same_content(current) => Ok(()),
        (None, None) => Ok(()),
        _ => Err(save_conflict(path, current)),
    }
}

fn stage_verified_project(
    parent: &Path,
    path: &Path,
    bytes: &[u8],
) -> Result<tempfile::TempPath, SaveFailure> {
    let mut temporary = tempfile::Builder::new()
        .prefix(".appwrap-save-")
        .tempfile_in(parent)
        .map_err(|error| io_failure(path, &error, true))?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|error| io_failure(path, &error, true))?;
    let staged = temporary.into_temp_path();
    let readback = fs::read(&staged).map_err(|error| io_failure(path, &error, true))?;
    if readback != bytes {
        return Err(failure(
            SaveFailureKind::VerifyFailed,
            path,
            true,
            "the saved bytes did not read back correctly; the previous file was kept",
        ));
    }
    Ok(staged)
}

fn publish_staged_project(
    staged: tempfile::TempPath,
    path: &Path,
    expected: Option<&Fingerprint>,
    _intended: &Fingerprint,
) -> Result<Option<String>, SaveFailure> {
    if let Some(_expected) = expected {
        #[cfg(windows)]
        return windows_publish::replace(staged, path, _expected, _intended, || {}, || {});
        #[cfg(not(windows))]
        {
            // Cover changes made during staging. This is not a CAS.
            check_save_target(path, expected)?;
            return staged
                .persist(path)
                .map(|()| None)
                .map_err(|error| io_failure(path, &error.error, true));
        }
    }
    check_save_target(path, None)?;
    publish_new_project(staged, path).map(|()| None)
}

fn publish_new_project(staged: tempfile::TempPath, path: &Path) -> Result<(), SaveFailure> {
    // Do not fall back to a replacing move if the filesystem cannot provide
    // no-replace publication. A late arrival stays untouched.
    staged.persist_noclobber(path).map_err(|error| {
        if error.error.kind() == ErrorKind::AlreadyExists {
            save_conflict(path, save_target(path).ok().flatten())
        } else {
            io_failure(path, &error.error, true)
        }
    })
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

fn known_good_parts(path: &Path) -> Option<(u64, &str)> {
    let (stamp, hash) = path.file_stem()?.to_str()?.split_once('-')?;
    if stamp.len() < 16
        || hash.len() != 12
        || !hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    Some((stamp.parse().ok()?, hash))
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
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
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
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn known_good_order_survives_clock_ties_and_backwards_steps() {
        let (_temp, store, folder) = setup();
        let path = folder.join("rapid.awproj");
        let backup_dir = store.known_good_dir(&path);
        fs::create_dir_all(&backup_dir).unwrap();
        let unrelated = backup_dir.join("other.copy");
        fs::write(&unrelated, b"do not prune this").unwrap();

        for ordinal in 0..8u8 {
            let stamp = if ordinal < 4 { 20_000 } else { 19_000 };
            store.keep_known_good(&path, &[ordinal], stamp).unwrap();
        }
        let copies = store.known_good(&path);
        let contents: Vec<_> = copies
            .iter()
            .map(|copy| fs::read(&copy.path).unwrap()[0])
            .collect();
        assert_eq!(contents, vec![7, 6, 5, 4, 3]);
        assert_eq!(copies.len(), KNOWN_GOOD_COPIES);
        assert_eq!(fs::read(unrelated).unwrap(), b"do not prune this");
    }

    #[test]
    fn save_refuses_to_overwrite_a_file_changed_on_disk() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let receipt = store
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
            .unwrap();
        fs::write(&path, b"{\"appwrapProject\":1,\"manifest\":{\"format\":\"toml\",\"text\":\"changed elsewhere\"}}").unwrap();
        let before = fs::read(&path).unwrap();
        let error = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                Some(&receipt.fingerprint),
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert!(error.previous_intact);
        assert!(error.current.is_some());
        assert_eq!(fs::read(&path).unwrap(), before);
        // Approval applies to the newly reported fingerprint, not any file
        // that might occupy this path later.
        store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                error.current.as_ref(),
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
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert_eq!(fs::read(&path).unwrap(), b"existing");
    }

    #[test]
    fn save_preserves_an_external_edit_after_staging() {
        let (_temp, store, folder) = setup();
        let path = folder.join("same.awproj");
        let receipt = store
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
            .unwrap();
        let external = serialize_for(ProjectFileKind::Project, &project("a = 3")).unwrap();
        let error = store
            .save_before_publish(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                Some(&receipt.fingerprint),
                || fs::write(&path, &external).unwrap(),
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert_eq!(store.open(&path).unwrap().project, project("a = 3"));
        assert_eq!(store.known_good(&path).len(), 1);
        assert!(!fs::read_dir(&folder).unwrap().flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".appwrap-save-")
        }));
    }

    #[test]
    fn previously_confirmed_overwrite_does_not_cover_a_newer_edit() {
        let (_temp, store, folder) = setup();
        let path = folder.join("same.awproj");
        let disk = serialize_for(ProjectFileKind::Project, &project("a = 1")).unwrap();
        fs::write(&path, disk).unwrap();
        let first_conflict = store
            .save(&path, ProjectFileKind::Project, &project("a = 2"), None)
            .unwrap_err();
        assert_eq!(first_conflict.kind, SaveFailureKind::Conflict);
        let approved = first_conflict.current.unwrap();
        let changed = serialize_for(ProjectFileKind::Project, &project("a = 3")).unwrap();
        let error = store
            .save_before_publish(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                Some(&approved),
                || fs::write(&path, &changed).unwrap(),
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert_ne!(error.current.unwrap().sha256, approved.sha256);
        assert_eq!(fs::read(&path).unwrap(), changed);
    }

    #[test]
    fn save_as_reports_a_file_created_while_staging() {
        let (_temp, store, folder) = setup();
        let path = folder.join("new.awproj");
        let existing = serialize_for(ProjectFileKind::Project, &project("a = 1")).unwrap();
        let error = store
            .save_before_publish(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                None,
                || {
                    fs::write(&path, &existing).unwrap();
                },
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert_eq!(fs::read(&path).unwrap(), existing);
        assert!(store.known_good(&path).is_empty());
    }

    #[test]
    fn save_as_publication_cannot_clobber_a_file_created_after_the_final_check() {
        let (_temp, store, folder) = setup();
        let path = folder.join("new.awproj");
        let staged = stage_verified_project(&folder, &path, b"staged draft").unwrap();
        check_save_target(&path, None).unwrap();
        // Another writer takes the name after the last destination read. The
        // production publication primitive, not that read, protects this file.
        let external = serialize_for(ProjectFileKind::Project, &project("a = 3")).unwrap();
        fs::write(&path, &external).unwrap();
        let error = publish_new_project(staged, &path).unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert_eq!(store.open(&path).unwrap().project, project("a = 3"));
        assert_eq!(fs::read(&path).unwrap(), external);
    }

    #[cfg(windows)]
    fn one_windows_backup(folder: &Path, path: &Path) -> PathBuf {
        let entries: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".appwrap-recovery-")
            })
            .collect();
        assert_eq!(entries.len(), 1);
        entries[0].path().join(path.file_name().unwrap())
    }

    #[cfg(windows)]
    #[test]
    fn windows_publication_keeps_the_late_version_and_does_not_replace_a_later_arrival() {
        let (_temp, store, folder) = setup();
        let path = folder.join("café & release.awproj");
        let original = store
            .save(&path, ProjectFileKind::Project, &project("first"), None)
            .unwrap();
        let intended = serialize_for(ProjectFileKind::Project, &project("Studio edit")).unwrap();
        let late = serialize_for(ProjectFileKind::Project, &project("external edit")).unwrap();
        let later =
            serialize_for(ProjectFileKind::Project, &project("later external file")).unwrap();
        let staged = stage_verified_project(&folder, &path, &intended).unwrap();
        check_save_target(&path, Some(&original.fingerprint)).unwrap();

        let error = windows_publish::replace(
            staged,
            &path,
            &original.fingerprint,
            &Fingerprint::of_bytes(&intended, 0),
            || fs::write(&path, &late).unwrap(),
            || {
                assert_eq!(fs::read(&path).unwrap(), intended);
                // Use a replacing move, not an edit to Studio's inode.
                let incoming = folder.join("incoming.awproj");
                fs::write(&incoming, &later).unwrap();
                fs::rename(incoming, &path).unwrap();
            },
        )
        .unwrap_err();

        assert_eq!(error.kind, SaveFailureKind::PublicationConflict);
        assert!(!error.previous_intact);
        let backup = one_windows_backup(&folder, &path);
        assert!(error.message.contains(&*backup.to_string_lossy()));
        assert_eq!(fs::read(backup).unwrap(), late);
        assert_eq!(fs::read(&path).unwrap(), later);
        assert_eq!(store.known_good(&path).len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_publication_does_not_confirm_save_if_the_target_changes_after_replacement() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let original = store
            .save(&path, ProjectFileKind::Project, &project("first"), None)
            .unwrap();
        let original_bytes = fs::read(&path).unwrap();
        let intended = serialize_for(ProjectFileKind::Project, &project("Studio edit")).unwrap();
        let later =
            serialize_for(ProjectFileKind::Project, &project("later external file")).unwrap();
        let staged = stage_verified_project(&folder, &path, &intended).unwrap();

        let error = windows_publish::replace(
            staged,
            &path,
            &original.fingerprint,
            &Fingerprint::of_bytes(&intended, 0),
            || {},
            || fs::write(&path, &later).unwrap(),
        )
        .unwrap_err();

        assert_eq!(error.kind, SaveFailureKind::PublicationConflict);
        assert!(error.message.contains("did not match"));
        assert_eq!(
            fs::read(one_windows_backup(&folder, &path)).unwrap(),
            original_bytes
        );
        assert_eq!(fs::read(&path).unwrap(), later);
    }

    #[cfg(windows)]
    #[test]
    fn windows_publication_leaves_a_locked_original_untouched() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let original = store
            .save(&path, ProjectFileKind::Project, &project("first"), None)
            .unwrap();
        let original_bytes = fs::read(&path).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)
            .unwrap();
        let error = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("Studio edit"),
                Some(&original.fingerprint),
            )
            .unwrap_err();
        assert!(error.previous_intact);
        drop(lock);
        assert_eq!(fs::read(&path).unwrap(), original_bytes);
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_publication_keeps_displaced_file_if_process_exits_before_verification() {
        const CHILD_FOLDER: &str = "APPWRAP_SAVE_EXIT_TEST_FOLDER";
        const EXIT_AFTER_REPLACEMENT: i32 = 37;
        const FIXTURE_PREFIX: &str = "appwrap-save-exit-fixture-";
        if let Some(folder) = std::env::var_os(CHILD_FOLDER) {
            let folder = fs::canonicalize(folder).unwrap();
            assert_eq!(
                folder.parent().unwrap(),
                fs::canonicalize(std::env::temp_dir()).unwrap(),
            );
            assert!(folder
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(FIXTURE_PREFIX));
            let path = folder.join("demo.awproj");
            let expected = save_target(&path).unwrap().unwrap();
            let original = serialize_for(ProjectFileKind::Project, &project("first")).unwrap();
            assert!(expected.same_content(&Fingerprint::of_bytes(&original, 0)));
            let intended =
                serialize_for(ProjectFileKind::Project, &project("Studio edit")).unwrap();
            let staged = stage_verified_project(&folder, &path, &intended).unwrap();
            windows_publish::replace(
                staged,
                &path,
                &expected,
                &Fingerprint::of_bytes(&intended, 0),
                || {},
                || std::process::exit(EXIT_AFTER_REPLACEMENT),
            )
            .unwrap();
            panic!("process did not exit after Windows replaced the file");
        }
        let temp = tempfile::Builder::new()
            .prefix(FIXTURE_PREFIX)
            .tempdir()
            .unwrap();
        let folder = temp.path().to_owned();
        let store = ProjectStore::new(folder.join("Recovery"));
        let path = folder.join("demo.awproj");
        store
            .save(&path, ProjectFileKind::Project, &project("first"), None)
            .unwrap();
        let original = fs::read(&path).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "studio_project::tests::windows_publication_keeps_displaced_file_if_process_exits_before_verification",
            ])
            .env(CHILD_FOLDER, &folder)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(EXIT_AFTER_REPLACEMENT),
            "{result:?}"
        );
        assert_eq!(
            fs::read(one_windows_backup(&folder, &path)).unwrap(),
            original
        );
        assert_eq!(store.open(&path).unwrap().project, project("Studio edit"));
        assert_eq!(
            store.known_good(&path).len(),
            1,
            "there was no verified save receipt"
        );
    }

    #[test]
    fn save_reports_a_missing_folder_and_keeps_nothing_half_written() {
        let (_temp, store, folder) = setup();
        let path = folder.join("gone").join("demo.awproj");
        let error = store
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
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
    fn drafts_are_scrubbed_and_can_be_discarded_by_their_editor() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let saved = store
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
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
                draft_id: "editor-one".into(),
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
        // Only the editor that saved explicitly discards its own draft.
        assert_eq!(draft.draft_id, "editor-one");
        store.discard_draft(&draft.draft_id).unwrap();
        assert!(store.recoverable_drafts().0.is_empty());
    }

    #[test]
    fn recovery_flags_a_saved_file_that_changed_after_the_draft() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let saved = store
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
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
            )
            .unwrap();
        let (candidates, _) = store.recoverable_drafts();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].draft.draft_id, "x");
        assert_eq!(candidates[0].state, RecoveryState::SavedChangedSince);
    }

    #[test]
    fn separate_editors_keep_independent_drafts_for_the_same_project() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let initial = store
            .save(&path, ProjectFileKind::Project, &project("a = 1"), None)
            .unwrap();
        for (id, text) in [("editor-a", "a = 2"), ("editor-b", "a = 3")] {
            store
                .write_draft(Draft {
                    schema: 0,
                    draft_id: id.into(),
                    project_path: Some(path.to_string_lossy().into_owned()),
                    kind: Some(ProjectFileKind::Project),
                    base: Some(initial.fingerprint.clone()),
                    updated_at_ms: 0,
                    project: project(text),
                })
                .unwrap();
        }
        let (both, _) = store.recoverable_drafts();
        assert_eq!(both.len(), 2);
        store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("a = 2"),
                Some(&initial.fingerprint),
            )
            .unwrap();
        store.discard_draft("editor-a").unwrap();
        let (after, _) = store.recoverable_drafts();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].draft.draft_id, "editor-b");
        assert_eq!(after[0].state, RecoveryState::SavedChangedSince);
        assert_eq!(after[0].draft.project.manifest.text, "a = 3");
    }

    #[test]
    fn save_does_not_recreate_a_moved_project_without_confirmation() {
        let (_temp, store, folder) = setup();
        let path = folder.join("demo.awproj");
        let moved = folder.join("moved.awproj");
        let initial = store
            .save(&path, ProjectFileKind::Project, &project("first"), None)
            .unwrap();
        fs::rename(&path, &moved).unwrap();
        let error = store
            .save(
                &path,
                ProjectFileKind::Project,
                &project("edit"),
                Some(&initial.fingerprint),
            )
            .unwrap_err();
        assert_eq!(error.kind, SaveFailureKind::Conflict);
        assert!(error.current.is_none());
        assert!(!path.exists());
        assert_eq!(store.open(&moved).unwrap().project.manifest.text, "first");
    }

    #[test]
    fn unnamed_and_missing_projects_are_offered_and_identical_drafts_hidden() {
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
            .save(&same, ProjectFileKind::Project, &project("a = 1"), None)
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
        assert_eq!(candidates.len(), 2, "identical draft must be hidden");
        assert!(store.draft_path("s").is_file());
        assert_eq!(unreadable, vec!["corrupt".to_string()]);
        store.discard_draft("corrupt").unwrap();
        assert!(store.recoverable_drafts().1.is_empty());
        assert!(store.discard_draft("../escape").is_err());
    }

    #[test]
    fn build_report_leaves_work_and_previous_installer_untouched() {
        let (_temp, store, folder) = setup();
        let output = folder.join("Setup.exe");
        let journal = BuildJournal {
            schema: PROJECT_SCHEMA,
            output: output.to_string_lossy().into_owned(),
            pid: u32::MAX - 7,
            started_at_ms: 1,
            attempt_id: None,
            phase: "signing".into(),
        };
        write_legacy_journal(&store, &journal);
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
        assert!(!build.restored_previous_output);
        assert!(!build.output_present);
        assert!(build.removed.is_empty());
        assert!(!output.exists());
        assert_eq!(fs::read(backup).unwrap(), b"previous installer");
        assert_eq!(fs::read(work).unwrap(), b"partial");
        assert_eq!(fs::read(other).unwrap(), b"someone else's");
        assert!(store.legacy_journal_path(&output).is_file());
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
            started_at_ms: 1,
            attempt_id: None,
            phase: "writing-receipt".into(),
        };
        write_legacy_journal(&store, &journal);
        let backup = folder.join(format!(".Setup.exe.appwrap-backup-{}", journal.pid));
        fs::write(&backup, b"previous installer").unwrap();
        let build = store.recover_interrupted_builds().remove(0);
        assert!(!build.restored_previous_output);
        assert_eq!(build.needs_attention.len(), 1);
        assert_eq!(fs::read(&output).unwrap(), b"new installer");
        assert!(backup.exists());
    }

    fn write_legacy_journal(store: &ProjectStore, journal: &BuildJournal) {
        fs::create_dir_all(store.builds_dir()).unwrap();
        atomic_write(
            &store.legacy_journal_path(Path::new(&journal.output)),
            &serde_json::to_vec_pretty(journal).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn concurrent_same_output_builds_keep_separate_on_disk_journals() {
        let (_temp, store, folder) = setup();
        let output = folder.join("Setup.exe");
        let mut first = store.begin_build(&output).unwrap();
        let _second = store.begin_build(&output).unwrap();
        store.update_build_phase(&mut first, "signing").unwrap();

        let phases: Vec<_> = fs::read_dir(store.builds_dir())
            .unwrap()
            .map(|entry| {
                serde_json::from_slice::<BuildJournal>(&fs::read(entry.unwrap().path()).unwrap())
                    .unwrap()
                    .phase
            })
            .collect();
        assert_eq!(phases.len(), 2);
        assert!(phases.iter().any(|phase| phase == "signing"));
        assert!(phases.iter().any(|phase| phase == "starting"));
    }

    #[test]
    fn current_process_build_is_not_treated_as_interrupted() {
        let (_temp, store, folder) = setup();
        let mut journal = store.begin_build(&folder.join("Setup.exe")).unwrap();
        store.update_build_phase(&mut journal, "signing").unwrap();
        assert!(store.recover_interrupted_builds().is_empty());
        let path = journal.path.clone();
        store.end_build(journal).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn finishing_one_build_cannot_hide_an_abandoned_same_output_attempt() {
        let (_temp, store, folder) = setup();
        let output = folder.join("Setup.exe");
        fs::write(&output, b"existing installer").unwrap();
        let first = store.begin_build(&output).unwrap();
        let mut second = store.begin_build(&output).unwrap();
        let second_path = second.path.clone();
        let second_id = second.id.clone();
        store
            .update_build_phase(&mut second, "writing-receipt")
            .unwrap();

        store.end_build(first).unwrap();
        assert!(second_path.is_file());
        assert!(store.recover_interrupted_builds().is_empty());

        // A task can stop even while its process (and PID) is still current.
        drop(second);
        let recovery = store.recover_interrupted_builds();
        assert_eq!(recovery.len(), 1);
        assert_eq!(
            recovery[0].journal.attempt_id.as_deref(),
            Some(second_id.as_str())
        );
        assert_eq!(recovery[0].journal.phase, "writing-receipt");
        assert!(!recovery[0].restored_previous_output);
        assert!(recovery[0].removed.is_empty());
        assert_eq!(fs::read(output).unwrap(), b"existing installer");
        assert!(second_path.is_file());
    }

    #[test]
    fn legacy_journal_with_same_pid_is_still_reported_without_changes() {
        let (_temp, store, folder) = setup();
        let output = folder.join("Setup.exe");
        let journal = BuildJournal {
            schema: PROJECT_SCHEMA,
            output: output.to_string_lossy().into_owned(),
            pid: std::process::id(),
            started_at_ms: 1,
            phase: "signing".into(),
            attempt_id: None,
        };
        write_legacy_journal(&store, &journal);
        let path = store.legacy_journal_path(&output);
        let before = fs::read(&path).unwrap();
        let active = store.begin_build(&output).unwrap();
        let recovery = store.recover_interrupted_builds();
        assert_eq!(recovery.len(), 1);
        assert_eq!(recovery[0].journal, journal);
        store.end_build(active).unwrap();
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn changed_journal_cannot_be_overwritten_or_removed_by_old_owner() {
        let (_temp, store, folder) = setup();
        let mut attempt = store.begin_build(&folder.join("Setup.exe")).unwrap();
        let path = attempt.path.clone();
        let mut modified = attempt.journal.clone();
        modified.phase = "different bytes".into();
        let changed = serde_json::to_vec_pretty(&modified).unwrap();
        fs::write(&path, &changed).unwrap();

        assert!(store.update_build_phase(&mut attempt, "signing").is_err());
        assert!(store.end_build(attempt).is_err());
        assert_eq!(fs::read(path).unwrap(), changed);
    }

    #[test]
    fn initial_record_failure_preserves_existing_output() {
        let (_temp, store, folder) = setup();
        let output = folder.join("Setup.exe");
        fs::create_dir_all(&store.root).unwrap();
        fs::write(store.builds_dir(), b"can't create a record here").unwrap();
        fs::write(&output, b"existing installer").unwrap();

        assert!(store.begin_build(&output).is_err());
        assert_eq!(fs::read(output).unwrap(), b"existing installer");
        assert_eq!(
            fs::read(store.builds_dir()).unwrap(),
            b"can't create a record here"
        );
    }

    #[test]
    fn a_journal_copied_to_the_wrong_attempt_name_is_not_reported() {
        let (_temp, store, folder) = setup();
        let attempt = store.begin_build(&folder.join("Setup.exe")).unwrap();
        let actual_path = attempt.path.clone();
        let first_digit = if attempt.id.starts_with('0') {
            '1'
        } else {
            '0'
        };
        let wrong_id = format!("{first_digit}{}", &attempt.id[1..]);
        let wrong_path = store.attempt_journal_path(&wrong_id);
        fs::copy(&actual_path, &wrong_path).unwrap();
        store.end_build(attempt).unwrap();
        assert!(store.recover_interrupted_builds().is_empty());
        assert!(wrong_path.is_file());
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
        let journal_path = store.legacy_journal_path(&output);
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

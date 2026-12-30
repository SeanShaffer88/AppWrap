//! Bounded, read-only Windows executable metadata for the selected source folder.

mod pe;
mod portable;
mod runtime_hints;

pub use portable::PortableAppsMetadata;
pub use runtime_hints::{DotNetHint, RuntimeHints};

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};

use serde::Serialize;

use crate::source_inspection::{ScanCancelReason, ScanControl, ScanError};
pub use crate::source_scan::ScanReport;
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFileInformationByHandle, QueryDosDeviceW, BY_HANDLE_FILE_INFORMATION,
    FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

const MAX_ENTRIES: usize = 1024;
const MAX_EXE_PROBES: usize = 48;
const MAX_CANDIDATES: usize = 24;
const MAX_DEPTH: usize = 4;
const MAX_SOURCE_DEPTH: usize = 32;
const MAX_PATH_UNITS: usize = 4096;
const DRIVE_FIXED: u32 = 3;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceMetadataReport {
    pub candidates: Vec<ExecutableCandidate>,
    pub portable_apps: Option<PortableAppsMetadata>,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutableCandidate {
    pub relative_path: String,
    pub architecture: &'static str,
    pub name: Option<String>,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub application_icon: Option<ApplicationIcon>,
    #[serde(skip_serializing_if = "RuntimeHints::is_empty")]
    pub runtime_hints: RuntimeHints,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationIcon {
    pub width: u16,
    pub height: u16,
    pub bit_depth: u16,
}

/// Source identity and a standalone ICO containing the validated, unchanged PE
/// image bytes. This is content evidence, not approval to use a project path.
#[derive(Debug)]
pub struct ExtractedApplicationIcon {
    pub relative_exe: String,
    pub source_bytes: u64,
    pub source_sha256: String,
    pub description: ApplicationIcon,
    pub ico_bytes: Vec<u8>,
}

/// Read one selected ordinary EXE, with no shell/image loader and no writes.
/// Missing, unsupported, malformed or over-budget images yield `Ok(None)`.
/// The caller must compare this receipt to its final payload/captured source.
pub fn extract_application_icon(
    source_root: &str,
    relative_exe: &str,
) -> Result<Option<ExtractedApplicationIcon>, String> {
    const MAX_IDENTITY_BYTES: u64 = 128 * 1024 * 1024;
    let bad_path = || "Select one ordinary relative EXE inside the source folder.".to_string();
    if relative_exe.encode_utf16().take(MAX_PATH_UNITS + 1).count() > MAX_PATH_UNITS {
        return Err(bad_path());
    }
    let parts: Vec<_> = relative_exe
        .split(['/', '\\'])
        .take(MAX_DEPTH + 2)
        .collect();
    if parts.is_empty()
        || parts.len() > MAX_DEPTH + 1
        || parts
            .iter()
            .any(|part| matches!(*part, "." | "..") || !ordinary_name(OsStr::new(part)))
    {
        return Err(bad_path());
    }
    let (name, folders) = parts.split_last().ok_or_else(bad_path)?;
    if !Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(bad_path());
    }
    let mut path = PathBuf::from(source_root);
    let mut held = retain_root(&path, source_root)?;
    for folder in folders {
        path.push(folder);
        held.push(open_ordinary(&path, true).map_err(|_| bad_path())?);
    }
    path.push(name);
    let mut file = open_ordinary(&path, false).map_err(|_| bad_path())?;
    let identity_error =
        || "AppWrap could not verify the selected executable identity.".to_string();
    let source_bytes = file.metadata().map_err(|_| identity_error())?.len();
    if source_bytes > MAX_IDENTITY_BYTES {
        return Ok(None);
    }
    let Some((description, ico_bytes)) = pe::extract_icon(&mut file) else {
        return Ok(None);
    };
    let source_sha256 = hex::encode(
        appwrap_core::integrity::sha256_range(&mut file, 0, source_bytes)
            .map_err(|_| identity_error())?,
    );
    if file.metadata().map_err(|_| identity_error())?.len() != source_bytes {
        return Err(identity_error());
    }
    Ok(Some(ExtractedApplicationIcon {
        relative_exe: parts.join("/"),
        source_bytes,
        source_sha256,
        description,
        ico_bytes,
    }))
}

pub fn discover(source_dir: &str) -> Result<SourceMetadataReport, String> {
    let root = Path::new(source_dir);
    // Hold each directory open without write or delete sharing. Subsequent
    // traversal never reopens an unchecked directory or follows a link.
    let _root_and_ancestors = retain_root(root, source_dir)?;
    discover_guarded(root, None).map_err(|error| match error {
        ScanError::Failed(message) => message,
        ScanError::Canceled(_) => "Source inspection was canceled.".into(),
    })
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StudioSourceInspection {
    Complete {
        metadata: Box<SourceMetadataReport>,
        inventory: Box<ScanReport>,
    },
    Canceled {
        reason: ScanCancelReason,
    },
}

pub fn inspect_studio_source(
    source_dir: &str,
    control: &ScanControl,
) -> Result<StudioSourceInspection, String> {
    let result = (|| -> Result<_, ScanError> {
        control.check()?;
        let root = Path::new(source_dir);
        let _retained = retain_root(root, source_dir)?;
        let metadata = discover_guarded(root, Some(control))?;
        let inventory = crate::source_scan::scan_guarded(root, control)?;
        Ok((metadata, inventory))
    })();
    if let Some(reason) = control.reason() {
        return Ok(StudioSourceInspection::Canceled { reason });
    }
    match result {
        Ok((metadata, inventory)) => Ok(StudioSourceInspection::Complete {
            metadata: Box::new(metadata),
            inventory: Box::new(inventory),
        }),
        Err(ScanError::Canceled(reason)) => Ok(StudioSourceInspection::Canceled { reason }),
        Err(ScanError::Failed(message)) => Err(message),
    }
}

fn check(control: Option<&ScanControl>) -> Result<(), ScanError> {
    control.map_or(Ok(()), ScanControl::check)
}

fn discover_guarded(
    root: &Path,
    control: Option<&ScanControl>,
) -> Result<SourceMetadataReport, ScanError> {
    check(control)?;
    let mut scan = Scan::default();
    scan.visit(root, root, 0, control)?;
    scan.candidates.sort_by(|a, b| {
        a.relative_path
            .matches('/')
            .count()
            .cmp(&b.relative_path.matches('/').count())
            .then_with(|| a.relative_path.cmp(&b.relative_path))
    });
    let mut warnings = Vec::new();
    if scan.truncated {
        warnings.push(
            "The search reached a limit. Some executable candidates were not inspected.".into(),
        );
    }
    if scan.skipped > 0 {
        warnings.push(format!(
            "{} entries could not be inspected (unreadable, linked, offline, or unsupported).",
            scan.skipped
        ));
    }
    if scan.candidates.is_empty() {
        warnings
            .push("No Windows executable was found in the inspected part of this folder.".into());
    } else if scan.candidates.iter().any(|item| {
        item.name.is_none()
            || item.version.is_none()
            || item.publisher.is_none()
            || item.description.is_none()
    }) {
        warnings.push("Some executable metadata was missing or could not be read.".into());
    }
    check(control)?;
    let portable_apps = portable::discover(root, &mut warnings);
    check(control)?;
    Ok(SourceMetadataReport {
        candidates: scan.candidates,
        portable_apps,
        truncated: scan.truncated,
        warnings,
    })
}

#[derive(Default)]
struct Scan {
    candidates: Vec<ExecutableCandidate>,
    visited: usize,
    probes: usize,
    skipped: usize,
    truncated: bool,
}

impl Scan {
    fn visit(
        &mut self,
        root: &Path,
        folder: &Path,
        depth: usize,
        control: Option<&ScanControl>,
    ) -> Result<(), ScanError> {
        check(control)?;
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(_) if depth > 0 => {
                self.skipped += 1;
                return Ok(());
            }
            Err(_) => {
                return Err(
                    String::from("AppWrap could not list the selected source folder.").into(),
                )
            }
        };
        for entry in entries {
            check(control)?;
            if self.visited >= MAX_ENTRIES
                || self.probes >= MAX_EXE_PROBES
                || self.candidates.len() >= MAX_CANDIDATES
            {
                self.truncated = true;
                break;
            }
            self.visited += 1;
            let Ok(entry) = entry else {
                self.skipped += 1;
                continue;
            };
            let name = entry.file_name();
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                self.skipped += 1;
                continue;
            };
            if !ordinary_name(&name) || kind.is_symlink() {
                self.skipped += 1;
            } else if kind.is_dir() {
                if depth == MAX_DEPTH {
                    self.truncated = true;
                } else if let Ok(_held) = open_ordinary(&path, true) {
                    self.visit(root, &path, depth + 1, control)?;
                } else {
                    self.skipped += 1;
                }
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                self.probes += 1;
                let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
                    self.skipped += 1;
                    continue;
                };
                let Ok(file) = open_ordinary(&path, false) else {
                    self.skipped += 1;
                    continue;
                };
                if let Some((architecture, fields)) = pe::inspect(file) {
                    check(control)?;
                    let runtime_hints =
                        runtime_hints::inspect_adjacent(&path, fields.runtime_imports);
                    check(control)?;
                    self.candidates.push(ExecutableCandidate {
                        relative_path: relative.replace('\\', "/"),
                        architecture,
                        name: fields.name,
                        version: fields.version,
                        publisher: fields.publisher,
                        description: fields.description,
                        application_icon: fields.application_icon,
                        runtime_hints,
                    });
                } else {
                    self.skipped += 1;
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn ordinary_name(name: &OsStr) -> bool {
    let Some(text) = name.to_str() else {
        return false;
    };
    if text.is_empty()
        || text.ends_with(['.', ' '])
        || text
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = text
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    // Windows also treats the superscript digits as device suffixes.
    !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|tail| {
            matches!(
                tail,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// Hold the reviewed source root and each ordinary ancestor while inspecting
/// one declared payload or asset. This is a read-only authoring check, not
/// a guarantee about the bytes used by a later compiler invocation.
pub(crate) struct ReviewSourceRoot {
    root: PathBuf,
    _held: Vec<File>,
}

pub(crate) struct ReviewSourceFile<'a> {
    pub(crate) file: File,
    pub(crate) size: u64,
    _parents: Vec<File>,
    _root: &'a ReviewSourceRoot,
}

impl ReviewSourceRoot {
    pub(crate) fn open(source_root: &str) -> Result<Self, String> {
        let root = PathBuf::from(source_root);
        let held = retain_root(&root, source_root)?;
        Ok(Self { root, _held: held })
    }

    pub(crate) fn open_file(&self, relative: &Path) -> std::io::Result<ReviewSourceFile<'_>> {
        let invalid = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
        let text = relative.to_str().ok_or_else(invalid)?;
        if text.encode_utf16().take(MAX_PATH_UNITS + 1).count() > MAX_PATH_UNITS {
            return Err(invalid());
        }
        let parts: Vec<_> = text.split(['/', '\\']).take(MAX_SOURCE_DEPTH + 2).collect();
        if parts.len() > MAX_SOURCE_DEPTH + 1
            || parts
                .iter()
                .any(|part| matches!(*part, "." | "..") || !ordinary_name(OsStr::new(part)))
        {
            return Err(invalid());
        }
        let (name, folders) = parts.split_last().ok_or_else(invalid)?;
        let mut path = self.root.clone();
        let mut parents = Vec::with_capacity(folders.len());
        for folder in folders {
            path.push(folder);
            parents.push(open_ordinary(&path, true)?);
        }
        path.push(name);
        let file = open_ordinary(&path, false)?;
        let size = file.metadata()?.len();
        Ok(ReviewSourceFile {
            file,
            size,
            _parents: parents,
            _root: self,
        })
    }
}

fn retain_root(root: &Path, text: &str) -> Result<Vec<File>, String> {
    let invalid = || "Select an absolute source folder on a fixed local Windows drive.".to_string();
    if text.encode_utf16().take(MAX_PATH_UNITS + 1).count() > MAX_PATH_UNITS
        || text.contains('\0')
        || text
            .split(['\\', '/'])
            .any(|part| matches!(part, "." | ".."))
    {
        return Err(invalid());
    }
    let mut parts = root.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(invalid());
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(invalid());
    };
    if parts.next() != Some(Component::RootDir) {
        return Err(invalid());
    }
    let drive = format!("{}:", char::from(letter));
    let drive_root = format!("{drive}\\");
    let drive_name: Vec<u16> = drive.encode_utf16().chain(Some(0)).collect();
    let drive_name_root: Vec<u16> = drive_root.encode_utf16().chain(Some(0)).collect();
    let mut mapping = [0u16; 512];
    // Accept direct volume devices only: no UNC, mapped drives, or SUBST aliases.
    // SAFETY: the UTF-16 inputs are NUL terminated and the output has the stated length.
    if unsafe { GetDriveTypeW(drive_name_root.as_ptr()) } != DRIVE_FIXED
        || unsafe {
            QueryDosDeviceW(
                drive_name.as_ptr(),
                mapping.as_mut_ptr(),
                mapping.len() as u32,
            )
        } == 0
    {
        return Err(invalid());
    }
    let device = String::from_utf16_lossy(
        &mapping[..mapping
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(mapping.len())],
    );
    if !device
        .strip_prefix(r"\Device\HarddiskVolume")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err(invalid());
    }
    let parts: Vec<_> = parts.take(MAX_SOURCE_DEPTH + 1).collect();
    if parts.len() > MAX_SOURCE_DEPTH
        || parts
            .iter()
            .any(|part| !matches!(part, Component::Normal(name) if ordinary_name(name)))
    {
        return Err(invalid());
    }
    let mut path = PathBuf::from(drive_root);
    let mut held = Vec::with_capacity(parts.len() + 1);
    let open_dir = |p: &Path| {
        open_ordinary(p, true).map_err(|_| {
            "The source folder and its parent folders must be readable ordinary directories, not links or offline entries.".to_string()
        })
    };
    held.push(open_dir(&path)?);
    for part in parts {
        path.push(part.as_os_str());
        held.push(open_dir(&path)?);
    }
    Ok(held)
}

pub(crate) fn open_ordinary(path: &Path, directory: bool) -> std::io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(
            (FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
                | if directory {
                    FILE_FLAG_BACKUP_SEMANTICS
                } else {
                    0
                },
        )
        .open(path)?;
    let metadata = file.metadata()?;
    let rejected_attributes = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_DEVICE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    if metadata.file_attributes() & rejected_attributes != 0
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    if !directory {
        // Reject aliases to a file that can be named outside this source tree.
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // SAFETY: file owns a live Windows handle; the API fills the output on success.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0
            || unsafe { info.assume_init() }.nNumberOfLinks != 1
        {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_exact_image_and_binds_it_to_ordinary_source_bytes() {
        let work = tempfile::tempdir().unwrap();
        let nested = work.path().join("nested");
        fs::create_dir(&nested).unwrap();
        let exe = nested.join("Tool.exe");
        let mut original = pe::tests::icon_fixture();
        original[752..760].copy_from_slice(&[1, 2, 3, 255, 0, 0, 0, 0]);
        fs::write(&exe, &original).unwrap();
        let root = work.path().to_str().unwrap();
        let got = extract_application_icon(root, r"nested\Tool.exe")
            .unwrap()
            .unwrap();
        assert_eq!(got.relative_exe, "nested/Tool.exe");
        assert_eq!(
            got.source_sha256,
            appwrap_core::integrity::sha256_hex(&original)
        );
        assert_eq!(got.source_bytes, original.len() as u64);
        assert_eq!(
            got.description,
            ApplicationIcon {
                width: 1,
                height: 1,
                bit_depth: 32
            }
        );
        assert_eq!(
            &got.ico_bytes[..22],
            &[0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 32, 0, 48, 0, 0, 0, 22, 0, 0, 0]
        );
        assert_eq!(&got.ico_bytes[22..], &original[712..760]);
        assert_eq!(fs::read(exe).unwrap(), original);
        assert_eq!(fs::read_dir(nested).unwrap().count(), 1);
    }

    #[test]
    fn extraction_refuses_unsafe_selection_and_file_aliases() {
        let work = tempfile::tempdir().unwrap();
        let root = work.path().to_str().unwrap();
        for path in [
            "../Tool.exe",
            "./Tool.exe",
            "sub//Tool.exe",
            "C:/Tool.exe",
            "Tool.exe:stream",
            "NUL.exe",
            "Tool.ico",
        ] {
            assert!(extract_application_icon(root, path).is_err(), "{path}");
        }
        let target = work.path().join("Tool.exe");
        fs::write(&target, pe::tests::icon_fixture()).unwrap();
        let link = work.path().join("Alias.exe");
        fs::hard_link(&target, &link).unwrap();
        assert!(extract_application_icon(root, "Alias.exe").is_err());
        assert!(extract_application_icon(root, "Tool.exe").is_err());
        // Reparse creation needs privileges or Developer Mode on some Windows
        // hosts; the hard-link and unsafe path refusals above always execute.
        let nested = work.path().join("Nested");
        fs::create_dir(&nested).unwrap();
        let unique = nested.join("Tool.exe");
        fs::write(&unique, pe::tests::icon_fixture()).unwrap();
        assert!(extract_application_icon(root, "Nested/Tool.exe")
            .unwrap()
            .is_some());
        let symlink = work.path().join("Reparse.exe");
        if std::os::windows::fs::symlink_file(&unique, &symlink).is_ok() {
            assert!(extract_application_icon(root, "Reparse.exe").is_err());
        }
        let linked_dir = work.path().join("Linked");
        if std::os::windows::fs::symlink_dir(&nested, &linked_dir).is_ok() {
            assert!(extract_application_icon(root, "Linked/Tool.exe").is_err());
        }
    }

    #[test]
    fn extraction_skips_files_over_the_identity_budget() {
        let work = tempfile::tempdir().unwrap();
        let exe = work.path().join("Large.exe");
        fs::write(&exe, pe::tests::icon_fixture()).unwrap();
        OpenOptions::new()
            .write(true)
            .open(&exe)
            .unwrap()
            .set_len(128 * 1024 * 1024 + 1)
            .unwrap();
        assert!(
            extract_application_icon(work.path().to_str().unwrap(), "Large.exe")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn combined_request_has_typed_cancel_and_complete_responses() {
        use std::time::Duration;

        let stopped = ScanControl::new(Duration::from_secs(30));
        stopped.cancel();
        let result = inspect_studio_source("invalid", &stopped).unwrap();
        assert!(matches!(
            result,
            StudioSourceInspection::Canceled {
                reason: ScanCancelReason::Requested
            }
        ));
        let json = serde_json::to_value(result).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"status":"canceled", "reason":"requested"})
        );
        let expired = ScanControl::new(Duration::ZERO);
        assert_eq!(
            serde_json::to_value(inspect_studio_source("invalid", &expired).unwrap()).unwrap(),
            serde_json::json!({"status":"canceled", "reason":"deadline"})
        );

        let root = tempfile::tempdir().unwrap();
        let executable = pe::fixture(0x8664, true);
        fs::write(root.path().join("App.exe"), &executable).unwrap();
        fs::create_dir(root.path().join("assets")).unwrap();
        fs::write(root.path().join("assets/config.txt"), b"fixture").unwrap();
        let report = inspect_studio_source(
            root.path().to_str().unwrap(),
            &ScanControl::new(Duration::from_secs(30)),
        )
        .unwrap();
        let json = serde_json::to_value(report).unwrap();
        assert_eq!(json["status"], "complete");
        assert_eq!(json["inventory"]["files"].as_array().unwrap().len(), 2);
        assert_eq!(json["inventory"]["suggestedMainExecutable"], "App.exe");
        assert_eq!(json["metadata"]["candidates"][0]["relativePath"], "App.exe");
        assert_eq!(json["metadata"]["candidates"][0]["name"], "Example Tool");
        assert_eq!(fs::read(root.path().join("App.exe")).unwrap(), executable);
    }

    #[test]
    fn selected_tree_only_and_read_only() {
        let test = tempfile::tempdir().unwrap();
        let source = test.path().join("source");
        fs::create_dir_all(source.join("tools")).unwrap();
        let data = pe::fixture(0x8664, true);
        fs::write(source.join("app.exe"), &data).unwrap();
        fs::write(source.join("README.txt"), b"Ignore.").unwrap();
        fs::write(source.join("tools/helper.EXE"), pe::fixture(0xaa64, false)).unwrap();
        fs::write(test.path().join("outside.exe"), &data).unwrap();
        fs::hard_link(test.path().join("outside.exe"), source.join("linked.exe")).unwrap();

        let report = discover(source.to_str().unwrap()).unwrap();
        assert_eq!(report.candidates.len(), 2);
        assert!(!report.truncated);
        assert_eq!(report.candidates[0].relative_path, "app.exe");
        assert_eq!(report.candidates[0].name.as_deref(), Some("Example Tool"));
        assert_eq!(report.candidates[1].relative_path, "tools/helper.EXE");
        assert_eq!(report.candidates[1].architecture, "arm64");
        assert!(report.candidates[1].version.is_none());
        assert_eq!(fs::read(source.join("app.exe")).unwrap(), data);
        assert_eq!(fs::read(test.path().join("outside.exe")).unwrap(), data);
    }

    #[test]
    fn unsupported_source_forms_refuse_before_inspection() {
        for path in [
            r"\server\share\source",
            r"\\server\share\source",
            r"\\?\C:\source",
            r"C:relative",
            r"C:\source\..\other",
            r"C:\source:alternate",
            r"C:\source\LPT¹.exe",
        ] {
            assert!(discover(path).is_err(), "{path}");
        }
    }

    #[test]
    fn actual_windows_executable_is_read_without_launch() {
        let source = tempfile::tempdir().unwrap();
        fs::copy(
            std::env::current_exe().unwrap(),
            source.path().join("copy.exe"),
        )
        .unwrap();
        let report = discover(source.path().to_str().unwrap()).unwrap();
        assert_eq!(report.candidates.len(), 1);
        let expected = match std::env::consts::ARCH {
            "x86" => "x86",
            "x86_64" => "x64",
            "aarch64" => "arm64",
            _ => "unknown",
        };
        assert_eq!(report.candidates[0].architecture, expected);
    }

    #[test]
    fn stops_at_candidate_limit() {
        let source = tempfile::tempdir().unwrap();
        let data = pe::fixture(0x8664, false);
        for i in 0..MAX_CANDIDATES + 3 {
            fs::write(source.path().join(format!("tool{i}.exe")), &data).unwrap();
        }
        let report = discover(source.path().to_str().unwrap()).unwrap();
        assert_eq!(report.candidates.len(), MAX_CANDIDATES);
        assert!(report.truncated);
    }
}

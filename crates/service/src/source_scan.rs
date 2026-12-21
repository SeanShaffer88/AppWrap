//! Read-only source discovery shared by Studio, the command line, and MCP.

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::io;
use crate::source_inspection::{ScanControl, ScanError};
use crate::source_metadata::{open_ordinary, ordinary_name};
use appwrap_core::{Error, Result};

const MAX_FILES: usize = 10_000;
const MAX_ENTRIES: usize = 30_000;
const MAX_DEPTH: usize = 48;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    root: String,
    files: Vec<SourceFile>,
    total_bytes: u64,
    skipped_links: usize,
    launch_candidates: Vec<String>,
    suggested_main_executable: Option<String>,
}

#[derive(Debug, Serialize)]
struct SourceFile {
    source: String,
    size: u64,
}

struct Limits {
    files: usize,
    entries: usize,
    depth: usize,
}

const DEFAULT_LIMITS: Limits = Limits {
    files: MAX_FILES,
    entries: MAX_ENTRIES,
    depth: MAX_DEPTH,
};

struct Scan<'a> {
    root: &'a Path,
    limits: Limits,
    visited: usize,
    files: Vec<SourceFile>,
    total_bytes: u64,
    skipped_links: usize,
    launch_candidates: Vec<String>,
}

pub(crate) fn scan(path: &Path) -> Result<ScanReport> {
    let root = fs::canonicalize(path).map_err(|source| io(path, source))?;
    if !root.is_dir() {
        return Err(Error::Validation("Select a folder, not a file.".into()));
    }
    scan_with_limits(&root, DEFAULT_LIMITS)
}

fn scan_with_limits(root: &Path, limits: Limits) -> Result<ScanReport> {
    let mut scan = Scan::new(root, limits);
    scan.visit(root, 0)?;
    Ok(scan.finish())
}

/// New Studio-only inventory. The caller holds the ordinary local root and all
/// its ancestors open. Legacy CLI/MCP keep their existing source scan behavior.
pub(crate) fn scan_guarded(
    root: &Path,
    control: &ScanControl,
) -> std::result::Result<ScanReport, ScanError> {
    let mut scan = Scan::new(root, DEFAULT_LIMITS);
    scan.visit_guarded(root, 0, &|| control.check())?;
    control.check()?;
    Ok(scan.finish())
}

impl<'a> Scan<'a> {
    fn new(root: &'a Path, limits: Limits) -> Self {
        Self {
            root,
            limits,
            visited: 0,
            files: Vec::new(),
            total_bytes: 0,
            skipped_links: 0,
            launch_candidates: Vec::new(),
        }
    }

    fn finish(mut self) -> ScanReport {
        self.files
            .sort_by(|left, right| left.source.cmp(&right.source));
        self.launch_candidates.sort();
        let suggested_main_executable = match self.launch_candidates.as_slice() {
            [only] if !looks_like_maintenance_tool(only) => Some(only.clone()),
            _ => None,
        };
        ScanReport {
            root: self.root.to_string_lossy().into_owned(),
            files: self.files,
            total_bytes: self.total_bytes,
            skipped_links: self.skipped_links,
            launch_candidates: self.launch_candidates,
            suggested_main_executable,
        }
    }

    fn visit_guarded(
        &mut self,
        current: &Path,
        depth: usize,
        checkpoint: &dyn Fn() -> std::result::Result<(), ScanError>,
    ) -> std::result::Result<(), ScanError> {
        checkpoint()?;
        if depth > self.limits.depth {
            return Err(limit_error("folder depth", self.limits.depth).into());
        }
        let mut entries = fs::read_dir(current).map_err(|source| io(current, source))?;
        loop {
            checkpoint()?;
            let Some(entry) = entries.next() else { break };
            let entry = entry.map_err(|source| io(current, source))?;
            if self.visited >= self.limits.entries {
                return Err(limit_error("entries", self.limits.entries).into());
            }
            self.visited += 1;
            let path = entry.path();
            let name = entry.file_name();
            if !ordinary_name(&name) {
                return Err(String::from(
                    "A file or folder name is unsupported. Rename it, then scan again.",
                )
                .into());
            }
            let metadata = fs::symlink_metadata(&path).map_err(|source| io(&path, source))?;
            if metadata.file_type().is_symlink()
                || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                self.skipped_links += 1;
            } else if metadata.is_dir() {
                let _held = open_ordinary(&path, true).map_err(|source| io(&path, source))?;
                self.visit_guarded(&path, depth + 1, checkpoint)?;
            } else if metadata.is_file() {
                // File names and sizes only. Do not open, read, or hydrate the payload.
                self.record(path, metadata.len(), depth == 0)?;
            }
        }
        Ok(())
    }

    fn visit(&mut self, current: &Path, depth: usize) -> Result<()> {
        if depth > self.limits.depth {
            return Err(limit_error("folder depth", self.limits.depth));
        }
        let directory = current
            .canonicalize()
            .map_err(|source| io(current, source))?;
        if !directory.starts_with(self.root) {
            return Err(Error::Validation(
                "A folder changed or points outside the selected source folder. Select it again."
                    .into(),
            ));
        }
        let entries = fs::read_dir(&directory).map_err(|source| io(&directory, source))?;
        for entry in entries {
            let entry = entry.map_err(|source| io(&directory, source))?;
            if self.visited >= self.limits.entries {
                return Err(limit_error("entries", self.limits.entries));
            }
            self.visited += 1;
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).map_err(|source| io(&path, source))?;
            if metadata.file_type().is_symlink()
                || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                self.skipped_links += 1;
                continue;
            }
            if metadata.is_dir() {
                self.visit(&path, depth + 1)?;
            } else if metadata.is_file() {
                self.record(path, metadata.len(), depth == 0)?;
            }
        }
        Ok(())
    }

    fn record(&mut self, path: PathBuf, size: u64, top_level: bool) -> Result<()> {
        if self.files.len() >= self.limits.files {
            return Err(limit_error("files", self.limits.files));
        }
        let relative = path.strip_prefix(self.root).map_err(|_| {
            Error::Validation("A scanned file is outside the selected source folder.".into())
        })?;
        let source = relative
            .to_str()
            .ok_or_else(|| {
                Error::Validation(
                    "A file name cannot be represented in the project. Rename it, then scan again."
                        .into(),
                )
            })?
            .replace('/', std::path::MAIN_SEPARATOR_STR);
        self.total_bytes = self.total_bytes.checked_add(size).ok_or_else(|| {
            Error::Validation(
                "AppWrap cannot represent the total size of this folder. Select a smaller folder."
                    .into(),
            )
        })?;
        if top_level
            && relative
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        {
            self.launch_candidates.push(source.clone());
        }
        self.files.push(SourceFile { source, size });
        Ok(())
    }
}

fn looks_like_maintenance_tool(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    matches!(
        stem,
        "install" | "setup" | "update" | "updater" | "uninstall" | "uninstaller"
    ) || stem.starts_with("unins")
}

fn limit_error(kind: &str, limit: usize) -> Error {
    Error::Validation(format!(
        "The source scan reached its {kind} limit ({limit}). Select a smaller folder. AppWrap did not return an incomplete file list."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn guarded_inventory_stops_at_an_injected_mid_scan_checkpoint() {
        use crate::source_inspection::ScanCancelReason;
        use std::cell::Cell;

        let root = tempfile::tempdir().unwrap();
        for filename in ["a.txt", "b.txt", "c.txt"] {
            fs::write(root.path().join(filename), b"fixture").unwrap();
        }
        let checkpoints = Cell::new(0);
        let mut scan = Scan::new(root.path(), DEFAULT_LIMITS);
        let result = scan.visit_guarded(root.path(), 0, &|| {
            checkpoints.set(checkpoints.get() + 1);
            if checkpoints.get() == 3 {
                Err(ScanError::Canceled(ScanCancelReason::Requested))
            } else {
                Ok(())
            }
        });
        assert!(matches!(
            result,
            Err(ScanError::Canceled(ScanCancelReason::Requested))
        ));
        assert_eq!(scan.files.len(), 1);
        assert_eq!(checkpoints.get(), 3);
    }

    struct Fixture {
        root: PathBuf,
        files: Vec<PathBuf>,
        directories: Vec<PathBuf>,
    }

    impl Fixture {
        fn new() -> Self {
            static SERIAL: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "appwrap-source-scan-{}-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&root).unwrap();
            Self {
                root: root.canonicalize().unwrap(),
                files: Vec::new(),
                directories: Vec::new(),
            }
        }

        fn dir(&mut self, name: &str) {
            let directory = self.root.join(name);
            fs::create_dir(&directory).unwrap();
            self.directories.push(directory);
        }

        fn file(&mut self, name: &str, bytes: &[u8]) {
            let file = self.root.join(name);
            fs::write(&file, bytes).unwrap();
            self.files.push(file);
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for file in &self.files {
                let _ = fs::remove_file(file);
            }
            for directory in self.directories.iter().rev() {
                let _ = fs::remove_dir(directory);
            }
            let _ = fs::remove_dir(&self.root);
        }
    }

    #[test]
    fn scan_preserves_sources_and_suggests_one_top_level_candidate() {
        let mut fixture = Fixture::new();
        fixture.dir("data");
        fixture.file("Widget.EXE", b"metadata only");
        fixture.file("data/helper.exe", b"nested");
        fixture.file("notes.txt", b"help");
        let report = scan(&fixture.root).unwrap();
        assert_eq!(report.total_bytes, 23);
        assert_eq!(report.skipped_links, 0);
        assert_eq!(report.launch_candidates, ["Widget.EXE"]);
        assert_eq!(
            report.suggested_main_executable.as_deref(),
            Some("Widget.EXE")
        );
        assert_eq!(
            report
                .files
                .iter()
                .map(|file| file.source.as_str())
                .collect::<Vec<_>>(),
            ["Widget.EXE", "data\\helper.exe", "notes.txt"]
        );
        assert_eq!(
            fs::read(fixture.root.join("Widget.EXE")).unwrap(),
            b"metadata only"
        );
        fixture.file("Other.exe", b"another choice");
        let report = scan(&fixture.root).unwrap();
        assert_eq!(report.launch_candidates, ["Other.exe", "Widget.EXE"]);
        assert!(report.suggested_main_executable.is_none());
    }

    #[test]
    fn never_suggests_a_lone_maintenance_executable() {
        let mut fixture = Fixture::new();
        fixture.file("Unins000.EXE", b"metadata only");
        let report = scan(&fixture.root).unwrap();
        assert_eq!(report.launch_candidates, ["Unins000.EXE"]);
        assert!(report.suggested_main_executable.is_none());
    }

    #[test]
    fn limits_count_files_in_the_same_directory_and_empty_subdirectories() {
        let mut fixture = Fixture::new();
        fixture.file("one.txt", b"one");
        fixture.file("two.txt", b"two");
        let fits = scan_with_limits(
            &fixture.root,
            Limits {
                files: 2,
                entries: 10,
                depth: 0,
            },
        )
        .map(|report| report.files.len())
        .unwrap();
        assert_eq!(fits, 2);
        assert!(
            matches!(scan_with_limits(&fixture.root, Limits { files: 1, entries: 10, depth: 0 }), Err(Error::Validation(note)) if note.contains("files"))
        );
        fixture.dir("subdir");
        assert!(
            matches!(scan_with_limits(&fixture.root, Limits { files: 5, entries: 10, depth: 0 }), Err(Error::Validation(note)) if note.contains("folder depth"))
        );
        assert!(
            matches!(scan_with_limits(&fixture.root, Limits { files: 5, entries: 2, depth: 5 }), Err(Error::Validation(note)) if note.contains("entries"))
        );
    }
}

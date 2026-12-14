//! UI-only observation of the existing owned-file removal loop.

use std::path::Path;

use appwrap_core::{archive::safe_join, Result};

use crate::sink::InstallerExecutor;
use crate::uninstall_ownership::{verify_file, SignedFile};

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UninstallProgress {
    Files { removed: usize, total: usize },
    Finalizing { removed: usize, total: usize },
}

pub(super) type Observer<'a> = dyn Fn(UninstallProgress) + 'a;

pub(super) fn remove_owned_files(
    executor: &dyn InstallerExecutor,
    root: &Path,
    files: Vec<(String, SignedFile)>,
    dry_run: bool,
    observer: Option<&Observer<'_>>,
) -> Result<usize> {
    let total = files.len();
    // Bound IPC even for large payloads. Each update still reports the count
    // from actual successful deletes, never elapsed time or estimates.
    let interval = total.div_ceil(100).max(1);
    let mut removed = 0;
    if let Some(observer) = observer {
        observer(UninstallProgress::Files { removed, total });
    }
    for (relative, signed) in files {
        let path = safe_join(root, &relative)?;
        verify_file(&path, &relative, signed)?;
        if let Some(observer) = observer {
            if executor.remove_file_with_status(&path)? {
                removed += 1;
                if removed == total || removed.is_multiple_of(interval) {
                    observer(UninstallProgress::Files { removed, total });
                }
            }
        } else {
            // Preserve the ordinary uninstall's historical counter and dry
            // run behavior. It neither observes nor emits new events.
            executor.remove_file(&path)?;
            if !dry_run {
                removed += 1;
            }
        }
    }
    if let Some(observer) = observer {
        observer(UninstallProgress::Finalizing { removed, total });
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::sink::{from_mode, ExecutionMode};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "appwrap-remove-observer-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> (String, SignedFile) {
            fs::write(self.0.join(name), bytes).unwrap();
            (
                name.into(),
                SignedFile {
                    size: bytes.len() as u64,
                    sha256: appwrap_core::integrity::sha256(bytes),
                },
            )
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in ["first.txt", "second.txt"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn counts_follow_actual_owned_deletes_and_finalizing_is_not_success() {
        let fixture = Fixture::new();
        let files = vec![
            fixture.write("first.txt", b"owned first"),
            fixture.write("second.txt", b"owned second"),
        ];
        let executor = from_mode(ExecutionMode::Live);
        let events = RefCell::new(Vec::new());
        let count = remove_owned_files(
            executor.as_ref(),
            &fixture.0,
            files,
            false,
            Some(&|event| {
                let left = fs::read_dir(&fixture.0).unwrap().count();
                events.borrow_mut().push((event, left));
            }),
        )
        .unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            events.into_inner(),
            [
                (
                    UninstallProgress::Files {
                        removed: 0,
                        total: 2
                    },
                    2
                ),
                (
                    UninstallProgress::Files {
                        removed: 1,
                        total: 2
                    },
                    1
                ),
                (
                    UninstallProgress::Files {
                        removed: 2,
                        total: 2
                    },
                    0
                ),
                (
                    UninstallProgress::Finalizing {
                        removed: 2,
                        total: 2
                    },
                    0
                ),
            ]
        );
    }

    #[test]
    fn a_late_modified_file_is_kept_and_never_counted_or_reported_as_finalizing() {
        let fixture = Fixture::new();
        let files = vec![
            fixture.write("first.txt", b"owned first"),
            fixture.write("second.txt", b"owned second"),
        ];
        let executor = from_mode(ExecutionMode::Live);
        let events = RefCell::new(Vec::new());
        let result = remove_owned_files(
            executor.as_ref(),
            &fixture.0,
            files,
            false,
            Some(&|event| {
                if event
                    == (UninstallProgress::Files {
                        removed: 1,
                        total: 2,
                    })
                {
                    fs::write(fixture.0.join("second.txt"), b"external edit").unwrap();
                }
                events.borrow_mut().push(event);
            }),
        );
        assert!(result.is_err());
        assert_eq!(
            fs::read(fixture.0.join("second.txt")).unwrap(),
            b"external edit"
        );
        assert_eq!(
            events.into_inner(),
            [
                UninstallProgress::Files {
                    removed: 0,
                    total: 2
                },
                UninstallProgress::Files {
                    removed: 1,
                    total: 2
                },
            ]
        );
        assert!(!executor
            .remove_file_with_status(&fixture.0.join("first.txt"))
            .unwrap());
    }
}

//! Windows publication with a same-volume backup of the actual displaced file.

use super::{
    check_save_target, failure, io_failure, save_conflict, save_target, Fingerprint, SaveFailure,
    SaveFailureKind, MAX_PROJECT_BYTES,
};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::GENERIC_READ;
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, ReplaceFileW, SetFileAttributesW, SetFileInformationByHandle, DELETE,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

/// Unlike a replacing rename, ReplaceFileW keeps the file it actually
/// displaces. A final comparison made before calling it is not a CAS. Do
/// not attempt a second replacing rename to undo a conflict: the name may
/// already belong to another writer.
pub(super) fn replace(
    mut staged: tempfile::TempPath,
    path: &Path,
    expected: &Fingerprint,
    intended: &Fingerprint,
    before_replace: impl FnOnce(),
    after_replace: impl FnOnce(),
) -> Result<Option<String>, SaveFailure> {
    let parent = path.parent().expect("validated parent");
    let canonical = fs::canonicalize(parent).map_err(|error| io_failure(path, &error, true))?;
    // Keep the original extension so people can open this file in Studio.
    let name = path.file_name().expect("validated filename");
    let target = wide(&canonical.join(name));
    let source = wide(&canonical.join(staged.file_name().expect("staged file has a name")));
    // The directory must survive unwinding or interruption once ReplaceFileW
    // starts. Remove it only if empty; never recursively clean it up.
    let directory = tempfile::Builder::new()
        .prefix(".appwrap-recovery-")
        .tempdir_in(parent)
        .map_err(|error| io_failure(path, &error, true))?
        .keep();
    let backup = directory.join(name);
    let backup_wide = wide(
        &canonical
            .join(directory.file_name().expect("backup directory name"))
            .join(name),
    );
    // Match tempfile's normal Windows persistence behavior; the staged file
    // must not keep FILE_ATTRIBUTE_TEMPORARY after publication.
    // SAFETY: all paths are live, NUL-terminated, absolute UTF-16 buffers.
    if unsafe { SetFileAttributesW(source.as_ptr(), FILE_ATTRIBUTE_NORMAL) } == 0 {
        let error = io::Error::last_os_error();
        let _ = fs::remove_dir(&directory);
        return Err(io_failure(path, &error, true));
    }
    if let Err(error) = check_save_target(path, Some(expected)) {
        let _ = fs::remove_dir(&directory);
        return Err(error);
    }
    before_replace();
    // SAFETY: the encoded paths outlive the call and reserved inputs are null.
    let replaced = unsafe {
        ReplaceFileW(
            target.as_ptr(),
            source.as_ptr(),
            backup_wide.as_ptr(),
            0,
            null_mut(),
            null_mut(),
        )
    };
    if replaced == 0 {
        let error = io::Error::last_os_error();
        // In particular, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 may leave the
        // original only under the backup name. Never discard that file.
        let current = save_target(path).ok().flatten();
        if fs::remove_dir(&directory).is_ok() {
            if let Some(current) = current {
                if !expected.same_content(&current) {
                    return Err(save_conflict(path, Some(current)));
                }
                return Err(io_failure(path, &error, true));
            }
            return Err(io_failure(path, &error, false));
        }
        return Err(replacement_conflict(
            path,
            &backup,
            locked_displaced_fingerprint(&backup).is_ok(),
            &format!("Windows could not finish the replacement ({error})"),
        ));
    }
    // ReplaceFileW consumed the staged name. Do not unlink that name if it
    // happens to be reused after the call.
    staged.disable_cleanup(true);
    after_replace();

    let (displaced, actual) = locked_displaced_fingerprint(&backup).map_err(|error| {
        replacement_conflict(
            path,
            &backup,
            false,
            &format!("could not check the file Windows moved aside ({error})"),
        )
    })?;
    if !expected.same_content(&actual) {
        return Err(replacement_conflict(
            path,
            &backup,
            true,
            "another version was at this path when Windows saved",
        ));
    }
    match save_target(path) {
        Ok(Some(current)) if intended.same_content(&current) => {}
        _ => {
            return Err(replacement_conflict(
                path,
                &backup,
                true,
                "the file at this path did not match the save when checked",
            ))
        }
    }
    // Now that the parked file is known to be the approved version, remove
    // that same locked file by handle. If a writer has it open for writing,
    // locked_displaced_fingerprint fails and we preserve it instead.
    if delete_on_close(&displaced).is_err() {
        return Ok(Some(format!(
            "The project was saved. The previous version is at {}.",
            backup.display(),
        )));
    }
    drop(displaced);
    let _ = fs::remove_dir(&directory);
    Ok(None)
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn locked_displaced_fingerprint(path: &Path) -> io::Result<(File, Fingerprint)> {
    let mut file = OpenOptions::new()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_PROJECT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PROJECT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file is larger than 8 MiB",
        ));
    }
    Ok((file, Fingerprint::of_bytes(&bytes, 0)))
}

fn delete_on_close(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: the file handle and disposition buffer outlive the call. This
    // handle was opened with DELETE access and refers to the verified file.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn replacement_conflict(path: &Path, backup: &Path, verified: bool, reason: &str) -> SaveFailure {
    let recovery = if verified {
        format!("AppWrap checked the previous file at {}", backup.display())
    } else {
        format!("check {} for the previous file", backup.display())
    };
    failure(
        SaveFailureKind::PublicationConflict,
        path,
        false,
        &format!("{reason}. {recovery}. AppWrap did not restore a file over this path"),
    )
}

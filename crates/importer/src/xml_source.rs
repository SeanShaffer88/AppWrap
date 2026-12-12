//! Read one bounded XML input without following its references.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use crate::ImportOptions;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_NODES: usize = 16_384;
pub(crate) const MAX_DEPTH: usize = 32;

pub(crate) fn read(options: &ImportOptions, format: &str) -> Result<String, String> {
    let source = &options.source;
    let root = options
        .root
        .as_deref()
        .or_else(|| source.parent().filter(|path| !path.as_os_str().is_empty()))
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
        .map_err(|error| format!("Could not open the project root: {error}"))?;
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("Could not open the {format} source: {error}"))?;
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    if !metadata.is_file() || metadata.file_type().is_symlink() || reparse {
        return Err(format!(
            "The {format} source must be a regular file, not a link"
        ));
    }
    let real = source
        .canonicalize()
        .map_err(|error| format!("Could not open the {format} source: {error}"))?;
    if !root.is_dir() || !real.starts_with(&root) {
        return Err(format!(
            "The {format} source must be inside the selected project root"
        ));
    }
    let mut bytes = Vec::new();
    File::open(&real)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Could not read the {format} source: {error}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!(
            "The {format} source exceeds the 4 MiB inspection limit"
        ));
    }
    String::from_utf8(bytes)
        .map_err(|_| format!("Save a copy of the {format} source as UTF-8 XML before review."))
}

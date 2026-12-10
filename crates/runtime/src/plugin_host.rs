use std::fs::File;
use std::path::Path;

use appwrap_core::error::IoContext;
use appwrap_core::manifest::PluginDefinition;
use appwrap_core::plugin::{validate_plugin_digest, PluginRequest, PluginResponse};
use appwrap_core::{Error, Result};

/// Opens `path` so that nobody (including this process) can write, rename, or
/// delete it while the returned handle lives, and hashes it through that
/// handle. Loading the DLL while the handle is held closes the window between
/// "hash verified" and "image mapped" in which the file could be swapped.
fn lock_and_hash(path: &Path) -> Result<(File, [u8; 32])> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x1;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .context(path)?;
    let length = file.metadata().context(path)?.len();
    let digest = appwrap_core::integrity::sha256_range(&mut file, 0, length)?;
    Ok((file, digest))
}

/// Loads a native plugin only after its manifest hash, ABI, and explicit
/// installation approval have been verified. Native plugins are trusted code;
/// they are never loaded from an unapproved archive path.
pub fn execute_plugin(
    definition: &PluginDefinition,
    path: &Path,
    request: PluginRequest,
    approved: bool,
) -> Result<PluginResponse> {
    if !approved {
        return Err(Error::Validation(format!(
            "plugin '{}' requires explicit approval",
            definition.id
        )));
    }
    let (lock, digest) = lock_and_hash(path)?;
    validate_plugin_digest(definition, &digest)?;
    let library = unsafe { libloading::Library::new(path) }.map_err(|error| {
        Error::message(format!(
            "could not load plugin '{}': {error}",
            definition.id
        ))
    })?;
    // The mapped image section now pins the file contents; the lock is no
    // longer needed.
    drop(lock);
    let abi = unsafe {
        let symbol: libloading::Symbol<unsafe extern "system" fn() -> u32> =
            library.get(b"aw_plugin_abi_version\0").map_err(|_| {
                Error::Validation(format!("plugin '{}' lacks the ABI symbol", definition.id))
            })?;
        symbol()
    };
    if abi != appwrap_core::plugin::PLUGIN_ABI_VERSION {
        return Err(Error::Validation(format!(
            "plugin '{}' ABI mismatch: {abi}",
            definition.id
        )));
    }
    let execute: libloading::Symbol<
        unsafe extern "system" fn(*const u8, usize, *mut appwrap_plugin_api::AwBuffer) -> i32,
    > = unsafe {
        library.get(b"aw_plugin_execute\0").map_err(|_| {
            Error::Validation(format!(
                "plugin '{}' lacks the execute symbol",
                definition.id
            ))
        })?
    };
    let free: libloading::Symbol<unsafe extern "system" fn(*mut u8, usize)> = unsafe {
        library.get(b"aw_plugin_free\0").map_err(|_| {
            Error::Validation(format!("plugin '{}' lacks the free symbol", definition.id))
        })?
    };
    let request_bytes = serde_json::to_vec(&request)?;
    if request_bytes.len() > 4 * 1024 * 1024 {
        return Err(Error::Validation("plugin request exceeds 4 MiB".into()));
    }
    let mut response = appwrap_plugin_api::AwBuffer {
        ptr: std::ptr::null_mut(),
        len: 0,
    };
    let code = unsafe { execute(request_bytes.as_ptr(), request_bytes.len(), &mut response) };
    if response.ptr.is_null() || response.len == 0 || response.len > 16 * 1024 * 1024 {
        if !response.ptr.is_null() {
            unsafe { free(response.ptr, response.len) };
        }
        return Err(Error::message(format!(
            "plugin '{}' returned an invalid response (code {code})",
            definition.id
        )));
    }
    let response_bytes = unsafe { std::slice::from_raw_parts(response.ptr, response.len) };
    let parsed = serde_json::from_slice::<PluginResponse>(response_bytes);
    unsafe { free(response.ptr, response.len) };
    let parsed = parsed.map_err(|error| {
        Error::message(format!(
            "plugin '{}' returned invalid JSON: {error}",
            definition.id
        ))
    })?;
    if code != 0 || !parsed.success {
        return Err(Error::message(format!(
            "plugin '{}' action failed: {}",
            definition.id, parsed.message
        )));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "appwrap-plugin-host-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn locked_plugin_cannot_be_swapped_but_still_loads() {
        let directory = scratch("lock");
        let plugin = directory.join("plugin.dll");
        // Any real DLL proves the loader can open the file while it is locked.
        std::fs::copy(crate::platform::system_exe("version.dll"), &plugin).unwrap();
        let expected = appwrap_core::integrity::sha256_file(&plugin).unwrap();
        let (lock, digest) = lock_and_hash(&plugin).unwrap();
        assert_eq!(digest, expected);
        assert!(std::fs::write(&plugin, b"swapped").is_err());
        assert!(std::fs::remove_file(&plugin).is_err());
        assert!(std::fs::rename(&plugin, directory.join("moved.dll")).is_err());
        let library = unsafe { libloading::Library::new(&plugin) };
        assert!(library.is_ok(), "{:?}", library.err());
        drop(library);
        drop(lock);
        let _ = std::fs::remove_dir_all(&directory);
    }
}

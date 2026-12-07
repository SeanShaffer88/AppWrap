use std::path::Path;

use appwrap_core::manifest::PluginDefinition;
use appwrap_core::plugin::{validate_plugin_file, PluginRequest, PluginResponse};
use appwrap_core::{Error, Result};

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
    validate_plugin_file(definition, path)?;
    let library = unsafe { libloading::Library::new(path) }.map_err(|error| {
        Error::message(format!(
            "could not load plugin '{}': {error}",
            definition.id
        ))
    })?;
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

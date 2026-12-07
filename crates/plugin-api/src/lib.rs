//! Versioned C ABI shared by AppWrap and native action plugins.
//!
//! Plugins must not panic across the FFI boundary. The host validates the ABI,
//! SHA-256, and an explicit approval before loading a plugin.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const ABI_VERSION: u32 = 1;

#[repr(C)]
pub struct AwBuffer {
    pub ptr: *mut u8,
    pub len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRequest {
    pub action: String,
    pub install_root: String,
    pub version: String,
    pub scope: String,
    pub arguments: serde_json::Value,
    pub approvals: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginResponse {
    pub success: bool,
    pub message: String,
    pub artifacts: Vec<String>,
}

/// Return the ABI implemented by this plugin.
#[no_mangle]
pub extern "system" fn aw_plugin_abi_version() -> u32 {
    ABI_VERSION
}

/// Execute one action. The returned buffer must be released with
/// [`aw_plugin_free`]. The host always releases it, including on error.
///
/// # Safety
/// `request` must point to `request_len` readable bytes and `response` must
/// point to writable `AwBuffer` storage for the duration of the call.
#[no_mangle]
pub unsafe extern "system" fn aw_plugin_execute(
    request: *const u8,
    request_len: usize,
    response: *mut AwBuffer,
) -> i32 {
    std::panic::catch_unwind(|| execute_inner(request, request_len, response)).unwrap_or(-1)
}

unsafe fn execute_inner(request: *const u8, request_len: usize, response: *mut AwBuffer) -> i32 {
    if request.is_null() || response.is_null() || request_len > 4 * 1024 * 1024 {
        return -1;
    }
    let bytes = unsafe { std::slice::from_raw_parts(request, request_len) };
    let parsed = match serde_json::from_slice::<PluginRequest>(bytes) {
        Ok(request) => request,
        Err(_) => {
            return write_response(
                response,
                PluginResponse::error("Invalid plugin request JSON"),
                2,
            )
        }
    };
    let result = crate::handle_action(&parsed);
    let code = if result.success { 0 } else { 3 };
    write_response(response, result, code)
}

unsafe fn write_response(response: *mut AwBuffer, value: PluginResponse, code: i32) -> i32 {
    let bytes = match serde_json::to_vec(&value) {
        Ok(bytes) => bytes,
        Err(_) => return -1,
    };
    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    let ptr = Box::into_raw(boxed) as *mut u8;
    unsafe {
        *response = AwBuffer { ptr, len };
    }
    code
}

/// Release a buffer returned by [`aw_plugin_execute`].
///
/// # Safety
/// `ptr` and `len` must be the exact values from an `AwBuffer` returned by this
/// plugin, and the buffer must not have been freed already.
#[no_mangle]
pub unsafe extern "system" fn aw_plugin_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
}

/// Override this function in a plugin crate to implement actions.
pub fn handle_action(request: &PluginRequest) -> PluginResponse {
    PluginResponse::error(&format!(
        "No handler registered for action '{}'",
        request.action
    ))
}

impl PluginResponse {
    pub fn error(message: &str) -> Self {
        Self {
            success: false,
            message: message.into(),
            artifacts: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_handler_returns_a_structured_error() {
        let request = PluginRequest {
            action: "test".into(),
            install_root: String::new(),
            version: "1".into(),
            scope: "user".into(),
            arguments: serde_json::Value::Null,
            approvals: BTreeMap::new(),
        };
        assert!(!handle_action(&request).success);
    }
}

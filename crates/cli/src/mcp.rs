//! Dependency-free MCP stdio adapter.
//!
//! MCP uses newline-delimited JSON-RPC over stdin/stdout. Keeping the transport
//! here avoids adding a network stack or GUI runtime to headless clients. The
//! adapter exposes the public CLI as the single command boundary, so AI clients
//! receive exactly the same validation and compiler/runtime behavior as humans.
//! Start it with `AppWrap.exe --mcp`; stdout carries only protocol frames.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::help;
use appwrap_core::logging::{redact_diagnostic, RunLog};

const PROTOCOL_VERSION: &str = "2025-11-25";
const MAX_TOOL_OUTPUT: usize = 1024 * 1024;
const MAX_ERROR_OUTPUT: usize = 64 * 1024;

const COMMANDS: &[&str] = &[
    "keygen",
    "validate",
    "analyze",
    "scan",
    "source-hints",
    "import",
    "environment",
    "compile",
    "inspect",
    "verify",
    "preview",
    "sandbox",
    "install",
    "uninstall",
    "check-update",
    "update",
    "self-update",
    "rollback",
    "delta",
    "sign",
    "recommend",
    "plugins",
    "receipt",
    "template",
    "open-output",
    "log",
    "telemetry",
    "finish",
];

pub fn run() -> i32 {
    match serve() {
        Ok(()) => 0,
        Err(error) => {
            let message = redact_diagnostic(&error);
            let _ = RunLog::default().write("error", &message);
            eprintln!("AppWrap MCP server stopped: {message}");
            1
        }
    }
}

fn serve() -> Result<(), String> {
    let log = RunLog::default();
    let _ = log.write("info", "MCP stdio server started");
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| format!("cannot read MCP input: {error}"))?;
        if read == 0 {
            let _ = log.write("info", "MCP stdio server stopped");
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        if line.len() > 4 * 1024 * 1024 {
            let response = json_rpc_response(
                Value::Null,
                Err(json_rpc_error(-32700, "MCP message exceeds 4 MiB", None)),
            );
            write_response(&mut stdout, &response)?;
            continue;
        }
        let request = match serde_json::from_str::<Value>(line.trim()) {
            Ok(request) => request,
            Err(error) => {
                let response = json_rpc_response(
                    Value::Null,
                    Err(json_rpc_error(
                        -32700,
                        format!("Parse error: {error}"),
                        None,
                    )),
                );
                write_response(&mut stdout, &response)?;
                continue;
            }
        };
        let response = handle_request(&request, &log);
        if let Some(response) = response {
            write_response(&mut stdout, &response)?;
        }
    }
}

fn write_response(writer: &mut impl Write, response: &Value) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, response)
        .map_err(|error| format!("cannot write MCP output: {error}"))?;
    writer
        .write_all(b"\n")
        .map_err(|error| format!("cannot write MCP output: {error}"))?;
    writer
        .flush()
        .map_err(|error| format!("cannot flush MCP output: {error}"))
}

fn handle_request(request: &Value, log: &RunLog) -> Option<Value> {
    let object = match request.as_object() {
        Some(object) => object,
        None => {
            return Some(json_rpc_response(
                Value::Null,
                Err(json_rpc_error(-32600, "Invalid Request", None)),
            ));
        }
    };
    let id = object.get("id").cloned();
    let method = object
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || method.is_empty() {
        return Some(json_rpc_response(
            id.unwrap_or(Value::Null),
            Err(json_rpc_error(-32600, "Invalid Request", None)),
        ));
    }
    let notification = id.is_none();
    let result = match method {
        "initialize" => initialize(request),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => call_tool(request.get("params").cloned().unwrap_or(Value::Null), log),
        "resources/list" => Ok(json!({ "resources": [] })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "shutdown" => Ok(Value::Null),
        _ => Err(json_rpc_error(
            -32601,
            format!("Method not found: {method}"),
            None,
        )),
    };
    if notification {
        if method == "notifications/initialized" {
            let _ = log.write("info", "MCP client initialized");
        }
        return None;
    }
    Some(json_rpc_response(id.unwrap_or(Value::Null), result))
}

fn json_rpc_response(id: Value, result: Result<Value, Value>) -> Value {
    match result {
        Ok(value) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": value,
        }),
        Err(error) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": error,
        }),
    }
}

fn initialize(request: &Value) -> Result<Value, Value> {
    let requested = request
        .get("params")
        .and_then(|params| params.get("protocolVersion"))
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL_VERSION);
    let protocol = if ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"].contains(&requested)
    {
        requested
    } else {
        PROTOCOL_VERSION
    };
    Ok(json!({
        "protocolVersion": protocol,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false },
            "prompts": { "listChanged": false }
        },
        "serverInfo": { "name": "appwrap", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Use appwrap_help for the complete CLI. Use typed tools for common package workflows and appwrap_command for allowlisted CLI commands, including install, upgrade, rollback, templates, receipts, logs, and read-only migration. All operations are local; no telemetry or network service is started."
    }))
}

fn tool_definitions() -> Vec<Value> {
    vec![
        tool(
            "appwrap_help",
            "Return the complete AppWrap CLI command reference.",
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        ),
        tool(
            "appwrap_command",
            "Run an allowlisted AppWrap CLI command without a shell. Import returns a read-only migration report.",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "enum": COMMANDS },
                    "arguments": { "type": "array", "items": { "type": "string" }, "default": [] },
                    "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": 1800, "default": 300 }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
        ),
        tool(
            "validate_package",
            "Validate a TOML or JSON package manifest without reading payload files.",
            path_schema("manifest"),
        ),
        tool(
            "analyze_package",
            "Run pre-build analysis, compatibility forecast, input checks, signing checks, and install planning.",
            json!({
                "type": "object",
                "properties": {
                    "manifest": { "type": "string" },
                    "source_root": { "type": "string" },
                    "output": { "type": "string" },
                    "runtime_template": { "type": "string" },
                    "signing_key": { "type": "string" },
                    "key_id": { "type": "string", "default": "release" },
                    "hardware_id": { "type": "string" },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["manifest", "source_root", "output", "signing_key"],
                "additionalProperties": false
            }),
        ),
        tool(
            "scan_source_folder",
            "Recursively scan a build-machine folder locally without modifying it.",
            path_schema("source_root"),
        ),
        tool(
            "compile_package",
            "Compile a signed self-contained Windows installer and write its build record.",
            json!({
                "type": "object",
                "properties": {
                    "manifest": { "type": "string" },
                    "source_root": { "type": "string" },
                    "output": { "type": "string" },
                    "runtime_template": { "type": "string" },
                    "signing_key": { "type": "string" },
                    "key_id": { "type": "string", "default": "release" },
                    "hardware_id": { "type": "string" },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["manifest", "source_root", "output", "runtime_template", "signing_key"],
                "additionalProperties": false
            }),
        ),
        tool(
            "preview_install",
            "Simulate an installer journey without changing Windows.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "directory": { "type": "string" },
                    "scope": { "type": "string", "enum": ["user", "machine"], "default": "user" },
                    "components": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["installer"],
                "additionalProperties": false
            }),
        ),
        tool(
            "verify_installer",
            "Inspect an installer and verify its embedded Ed25519 signer.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "trusted_key": { "type": "string" }
                },
                "required": ["installer"],
                "additionalProperties": false
            }),
        ),
        tool(
            "verify_receipt",
            "Verify that an installer still matches the SHA-256 recorded in a build receipt.",
            path_schema("receipt"),
        ),
        tool(
            "read_run_log",
            "Read redacted timestamped lines from the local run.log.",
            json!({
                "type": "object",
                "properties": { "lines": { "type": "integer", "minimum": 1, "maximum": 1000, "default": 100 } },
                "additionalProperties": false
            }),
        ),
        // ---- Read-only diagnostics ----
        tool(
            "check_environment",
            "Report the host environment AppWrap detects (OS, WebView2, elevation, runtime paths).",
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        ),
        tool(
            "inspect_installer",
            "Read an installer's embedded metadata, payload file table, and overlay signature without installing.",
            path_schema("installer"),
        ),
        tool(
            "check_update",
            "Check a signed installer or feed for available updates without applying them.",
            installer_key_schema(),
        ),
        tool(
            "list_plugins",
            "List the plugin definitions embedded in an installer.",
            path_schema("installer"),
        ),
        tool(
            "rollback_list",
            "List the installed versions available for rollback.",
            installer_key_schema(),
        ),
        tool(
            "recommend_package",
            "Suggest packaging improvements from a manifest using offline heuristics.",
            path_schema("manifest"),
        ),
        tool(
            "template_list",
            "List the bundled starter templates.",
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        ),
        tool(
            "telemetry_status",
            "Show the local-only telemetry preference (nothing is uploaded).",
            json!({
                "type": "object",
                "properties": { "directory": { "type": "string" } },
                "additionalProperties": false
            }),
        ),
        // ---- Mutating tools (change the machine or write files) ----
        tool(
            "install_app",
            "Install an installer. Mutates Windows unless dry_run is true; requires license acceptance for license-required packages.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "directory": { "type": "string" },
                    "scope": { "type": "string", "enum": ["user", "machine"], "default": "user" },
                    "components": { "type": "array", "items": { "type": "string" } },
                    "silent": { "type": "boolean", "default": false },
                    "quiet": { "type": "boolean", "default": false },
                    "dry_run": { "type": "boolean", "default": false },
                    "no_launch": { "type": "boolean", "default": false },
                    "resume": { "type": "boolean", "default": false },
                    "accept_license": { "type": "boolean", "default": false },
                    "allow_untrusted": { "type": "boolean", "default": false },
                    "approve_action": { "type": "array", "items": { "type": "string" }, "description": "Approve privileged custom action ids" },
                    "approve_plugin": { "type": "array", "items": { "type": "string" }, "description": "Approve plugin ids" },
                    "shortcut": { "type": "array", "items": { "type": "string" }, "description": "Shortcut overrides in name=on|off form" },
                    "passthrough": { "type": "array", "items": { "type": "string" }, "description": "Arguments forwarded to the installed application" },
                    "trusted_key": { "type": "string" }
                },
                "required": ["installer"],
                "additionalProperties": false
            }),
        ),
        tool(
            "uninstall_app",
            "Uninstall an installed app by id. Mutates Windows unless dry_run is true.",
            json!({
                "type": "object",
                "properties": {
                    "app_id": { "type": "string" },
                    "scope": { "type": "string", "enum": ["user", "machine"], "default": "user" },
                    "silent": { "type": "boolean", "default": false },
                    "dry_run": { "type": "boolean", "default": false }
                },
                "required": ["app_id"],
                "additionalProperties": false
            }),
        ),
        tool(
            "apply_update",
            "Apply a signed update. Mutates Windows unless dry_run is true.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "silent": { "type": "boolean", "default": false },
                    "dry_run": { "type": "boolean", "default": false },
                    "trusted_key": { "type": "string" }
                },
                "required": ["installer"],
                "additionalProperties": false
            }),
        ),
        tool(
            "self_update",
            "Apply a signed self-update of AppWrap. Mutates Windows unless dry_run is true.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "silent": { "type": "boolean", "default": false },
                    "dry_run": { "type": "boolean", "default": false },
                    "trusted_key": { "type": "string" }
                },
                "required": ["installer"],
                "additionalProperties": false
            }),
        ),
        tool(
            "rollback_to",
            "Roll back an installed app to a previous version. Mutates Windows unless dry_run is true.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "version": { "type": "string" },
                    "dry_run": { "type": "boolean", "default": false },
                    "trusted_key": { "type": "string" }
                },
                "required": ["installer", "version"],
                "additionalProperties": false
            }),
        ),
        tool(
            "keygen",
            "Generate an Ed25519 signing key pair. Writes the private key to private_key; refuses to overwrite unless overwrite is true.",
            json!({
                "type": "object",
                "properties": {
                    "private_key": { "type": "string" },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["private_key"],
                "additionalProperties": false
            }),
        ),
        tool(
            "sign_authenticode",
            "Authenticode-sign an installer with an external signtool. Requires a certificate; no certificate workflow is embedded.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "signtool": { "type": "string" },
                    "certificate": { "type": "string" },
                    "password_env": { "type": "string" },
                    "timestamp_url": { "type": "string" }
                },
                "required": ["installer", "signtool", "certificate"],
                "additionalProperties": false
            }),
        ),
        tool(
            "create_delta",
            "Create a binary delta patch between two installers.",
            json!({
                "type": "object",
                "properties": {
                    "base": { "type": "string" },
                    "target": { "type": "string" },
                    "patch": { "type": "string" }
                },
                "required": ["base", "target", "patch"],
                "additionalProperties": false
            }),
        ),
        tool(
            "apply_delta",
            "Apply a delta patch to a base installer, writing the patched output.",
            json!({
                "type": "object",
                "properties": {
                    "base": { "type": "string" },
                    "patch": { "type": "string" },
                    "output": { "type": "string" }
                },
                "required": ["base", "patch", "output"],
                "additionalProperties": false
            }),
        ),
        tool(
            "save_receipt",
            "Save a build receipt for a compiled installer.",
            json!({
                "type": "object",
                "properties": {
                    "output": { "type": "string" },
                    "receipt": { "type": "string" }
                },
                "required": ["output", "receipt"],
                "additionalProperties": false
            }),
        ),
        tool(
            "template_export",
            "Export a manifest as a reusable template JSON.",
            json!({
                "type": "object",
                "properties": {
                    "manifest": { "type": "string" },
                    "template": { "type": "string" },
                    "name": { "type": "string" },
                    "template_version": { "type": "string" }
                },
                "required": ["manifest", "template"],
                "additionalProperties": false
            }),
        ),
        tool(
            "template_import",
            "Import a template JSON as a TOML or JSON manifest.",
            json!({
                "type": "object",
                "properties": {
                    "template": { "type": "string" },
                    "output": { "type": "string" },
                    "overwrite": { "type": "boolean", "default": false }
                },
                "required": ["template", "output"],
                "additionalProperties": false
            }),
        ),
        tool(
            "telemetry_set",
            "Set the local-only telemetry preference: enable, disable, or clear local telemetry storage.",
            json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["enable", "disable", "clear"] },
                    "directory": { "type": "string" }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
        ),
        tool(
            "finish_action",
            "Run a finish action embedded in an installer. Mutates state unless dry_run is true.",
            json!({
                "type": "object",
                "properties": {
                    "installer": { "type": "string" },
                    "index": { "type": "integer", "minimum": 0 },
                    "arguments": { "type": "array", "items": { "type": "string" } },
                    "allow_untrusted": { "type": "boolean", "default": false },
                    "dry_run": { "type": "boolean", "default": false },
                    "trusted_key": { "type": "string" }
                },
                "required": ["installer", "index"],
                "additionalProperties": false
            }),
        ),
    ]
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema
    })
}

fn installer_key_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "installer": { "type": "string" },
            "trusted_key": { "type": "string" }
        },
        "required": ["installer"],
        "additionalProperties": false
    })
}

fn flag(args: &Value, name: &str) -> bool {
    args.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn path_schema(name: &str) -> Value {
    json!({
        "type": "object",
        "properties": { name: { "type": "string" } },
        "required": [name],
        "additionalProperties": false
    })
}

fn call_tool(params: Value, log: &RunLog) -> Result<Value, Value> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| json_rpc_error(-32602, "tools/call requires a tool name", None))?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let result = dispatch_tool(name, &arguments, log);
    match result {
        Ok(value) => Ok(json!({
            "content": [{ "type": "text", "text": value.to_string() }],
            "structuredContent": value,
            "isError": false
        })),
        Err(error) => Ok(json!({
            "content": [{ "type": "text", "text": error.to_string() }],
            "structuredContent": { "error": error },
            "isError": true
        })),
    }
}

fn dispatch_tool(name: &str, args: &Value, log: &RunLog) -> Result<Value, Value> {
    match name {
        "appwrap_help" => Ok(json!({ "help": help() })),
        "appwrap_command" => {
            let command = required_string(args, "command")?;
            let arguments = string_array(args, "arguments")?;
            let timeout = optional_u64(args, "timeout_seconds")?
                .unwrap_or(300)
                .clamp(1, 1800);
            execute_cli(&command, &arguments, timeout, log)
        }
        "validate_package" => {
            execute_cli("validate", &[required_string(args, "manifest")?], 60, log)
        }
        "analyze_package" => {
            let mut arguments = vec![
                required_string(args, "manifest")?,
                "--root".into(),
                required_string(args, "source_root")?,
                "--output".into(),
                required_string(args, "output")?,
                "--signing-key".into(),
                required_string(args, "signing_key")?,
            ];
            push_option(
                &mut arguments,
                "--runtime",
                optional_string(args, "runtime_template")?,
            );
            push_option(&mut arguments, "--key-id", optional_string(args, "key_id")?);
            push_option(
                &mut arguments,
                "--hardware-id",
                optional_string(args, "hardware_id")?,
            );
            if args
                .get("overwrite")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                arguments.push("--overwrite".into());
            }
            execute_cli("analyze", &arguments, 120, log)
        }
        "scan_source_folder" => {
            execute_cli("scan", &[required_string(args, "source_root")?], 120, log)
        }
        "compile_package" => {
            let mut arguments = vec![
                required_string(args, "manifest")?,
                "--root".into(),
                required_string(args, "source_root")?,
                "--output".into(),
                required_string(args, "output")?,
                "--runtime".into(),
                required_string(args, "runtime_template")?,
                "--signing-key".into(),
                required_string(args, "signing_key")?,
            ];
            push_option(&mut arguments, "--key-id", optional_string(args, "key_id")?);
            push_option(
                &mut arguments,
                "--hardware-id",
                optional_string(args, "hardware_id")?,
            );
            if args
                .get("overwrite")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                arguments.push("--overwrite".into());
            }
            execute_cli("compile", &arguments, 1800, log)
        }
        "preview_install" => {
            let mut arguments = vec![required_string(args, "installer")?];
            push_option(&mut arguments, "--dir", optional_string(args, "directory")?);
            push_option(&mut arguments, "--scope", optional_string(args, "scope")?);
            for component in string_array(args, "components")? {
                arguments.push("--component".into());
                arguments.push(component);
            }
            execute_cli("preview", &arguments, 300, log)
        }
        "verify_installer" => {
            let mut arguments = vec![required_string(args, "installer")?];
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            execute_cli("verify", &arguments, 120, log)
        }
        "verify_receipt" => execute_cli(
            "receipt",
            &["verify".into(), required_string(args, "receipt")?],
            120,
            log,
        ),
        "check_environment" => execute_cli("environment", &[], 60, log),
        "inspect_installer" => {
            execute_cli("inspect", &[required_string(args, "installer")?], 120, log)
        }
        "check_update" => {
            let mut arguments = vec![required_string(args, "installer")?];
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            execute_cli("check-update", &arguments, 120, log)
        }
        "list_plugins" => execute_cli("plugins", &[required_string(args, "installer")?], 120, log),
        "rollback_list" => {
            let mut arguments = vec!["list".into(), required_string(args, "installer")?];
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            execute_cli("rollback", &arguments, 120, log)
        }
        "recommend_package" => {
            execute_cli("recommend", &[required_string(args, "manifest")?], 60, log)
        }
        "template_list" => execute_cli("template", &["list".into()], 60, log),
        "telemetry_status" => {
            let mut arguments = vec!["status".into()];
            push_option(
                &mut arguments,
                "--directory",
                optional_string(args, "directory")?,
            );
            execute_cli("telemetry", &arguments, 60, log)
        }
        "install_app" => {
            let mut arguments = vec![required_string(args, "installer")?];
            push_option(&mut arguments, "--dir", optional_string(args, "directory")?);
            push_option(&mut arguments, "--scope", optional_string(args, "scope")?);
            for component in string_array(args, "components")? {
                arguments.push("--component".into());
                arguments.push(component);
            }
            if flag(args, "silent") {
                arguments.push("--silent".into());
            }
            if flag(args, "quiet") {
                arguments.push("--quiet".into());
            }
            if flag(args, "dry_run") {
                arguments.push("--dry-run".into());
            }
            if flag(args, "no_launch") {
                arguments.push("--no-launch".into());
            }
            if flag(args, "resume") {
                arguments.push("--resume".into());
            }
            if flag(args, "accept_license") {
                arguments.push("--accept-license".into());
            }
            for action in string_array(args, "approve_action")? {
                arguments.push("--approve-action".into());
                arguments.push(action);
            }
            for plugin in string_array(args, "approve_plugin")? {
                arguments.push("--approve-plugin".into());
                arguments.push(plugin);
            }
            for shortcut in string_array(args, "shortcut")? {
                arguments.push("--shortcut".into());
                arguments.push(shortcut);
            }
            if flag(args, "allow_untrusted") {
                arguments.push("--allow-untrusted".into());
            }
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            let passthrough = string_array(args, "passthrough")?;
            if !passthrough.is_empty() {
                arguments.push("--".into());
                arguments.extend(passthrough);
            }
            execute_cli("install", &arguments, 1800, log)
        }
        "uninstall_app" => {
            let mut arguments = vec!["--app-id".into(), required_string(args, "app_id")?];
            push_option(&mut arguments, "--scope", optional_string(args, "scope")?);
            if flag(args, "silent") {
                arguments.push("--silent".into());
            }
            if flag(args, "dry_run") {
                arguments.push("--dry-run".into());
            }
            execute_cli("uninstall", &arguments, 1800, log)
        }
        "apply_update" => {
            let mut arguments = vec![required_string(args, "installer")?];
            if flag(args, "silent") {
                arguments.push("--silent".into());
            }
            if flag(args, "dry_run") {
                arguments.push("--dry-run".into());
            }
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            execute_cli("update", &arguments, 1800, log)
        }
        "self_update" => {
            let mut arguments = vec![required_string(args, "installer")?];
            if flag(args, "silent") {
                arguments.push("--silent".into());
            }
            if flag(args, "dry_run") {
                arguments.push("--dry-run".into());
            }
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            execute_cli("self-update", &arguments, 1800, log)
        }
        "rollback_to" => {
            let mut arguments = vec![
                "to".into(),
                required_string(args, "installer")?,
                required_string(args, "version")?,
            ];
            if flag(args, "dry_run") {
                arguments.push("--dry-run".into());
            }
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            execute_cli("rollback", &arguments, 1800, log)
        }
        "keygen" => {
            let mut arguments = vec![required_string(args, "private_key")?];
            if flag(args, "overwrite") {
                arguments.push("--overwrite".into());
            }
            execute_cli("keygen", &arguments, 120, log)
        }
        "sign_authenticode" => {
            let mut arguments = vec![
                required_string(args, "installer")?,
                "--signtool".into(),
                required_string(args, "signtool")?,
                "--certificate".into(),
                required_string(args, "certificate")?,
            ];
            push_option(
                &mut arguments,
                "--password-env",
                optional_string(args, "password_env")?,
            );
            push_option(
                &mut arguments,
                "--timestamp-url",
                optional_string(args, "timestamp_url")?,
            );
            execute_cli("sign", &arguments, 1800, log)
        }
        "create_delta" => execute_cli(
            "delta",
            &[
                "create".into(),
                required_string(args, "base")?,
                required_string(args, "target")?,
                required_string(args, "patch")?,
            ],
            1800,
            log,
        ),
        "apply_delta" => execute_cli(
            "delta",
            &[
                "apply".into(),
                required_string(args, "base")?,
                required_string(args, "patch")?,
                required_string(args, "output")?,
            ],
            1800,
            log,
        ),
        "save_receipt" => execute_cli(
            "receipt",
            &[
                "save".into(),
                required_string(args, "output")?,
                required_string(args, "receipt")?,
            ],
            120,
            log,
        ),
        "template_export" => {
            let mut arguments = vec![
                "export".into(),
                required_string(args, "manifest")?,
                required_string(args, "template")?,
            ];
            push_option(&mut arguments, "--name", optional_string(args, "name")?);
            push_option(
                &mut arguments,
                "--template-version",
                optional_string(args, "template_version")?,
            );
            execute_cli("template", &arguments, 120, log)
        }
        "template_import" => {
            let mut arguments = vec![
                "import".into(),
                required_string(args, "template")?,
                required_string(args, "output")?,
            ];
            if flag(args, "overwrite") {
                arguments.push("--overwrite".into());
            }
            execute_cli("template", &arguments, 120, log)
        }
        "telemetry_set" => {
            let action = required_string(args, "action")?;
            if !["enable", "disable", "clear"].contains(&action.as_str()) {
                return Err(json_rpc_error(
                    -32602,
                    "action must be one of enable, disable, clear",
                    None,
                ));
            }
            let mut arguments = vec![action];
            push_option(
                &mut arguments,
                "--directory",
                optional_string(args, "directory")?,
            );
            execute_cli("telemetry", &arguments, 60, log)
        }
        "finish_action" => {
            let index = optional_u64(args, "index")?.ok_or_else(|| {
                json_rpc_error(-32602, "Missing unsigned integer argument: index", None)
            })?;
            let mut arguments = vec![required_string(args, "installer")?, index.to_string()];
            if flag(args, "allow_untrusted") {
                arguments.push("--allow-untrusted".into());
            }
            if flag(args, "dry_run") {
                arguments.push("--dry-run".into());
            }
            push_option(
                &mut arguments,
                "--trusted-key",
                optional_string(args, "trusted_key")?,
            );
            let passthrough = string_array(args, "arguments")?;
            if !passthrough.is_empty() {
                arguments.push("--".into());
                arguments.extend(passthrough);
            }
            execute_cli("finish", &arguments, 1800, log)
        }
        "read_run_log" => {
            let lines = optional_u64(args, "lines")?.unwrap_or(100).clamp(1, 1000) as usize;
            let log = RunLog::default();
            let entries = log
                .tail(1024 * 1024, lines)
                .map_err(|error| tool_error("log_read_failed", &error.to_string(), None))?;
            Ok(json!({ "path": log.path(), "lines": entries }))
        }
        _ => Err(json_rpc_error(
            -32602,
            format!("Unknown tool: {name}"),
            None,
        )),
    }
}

fn execute_cli(
    command: &str,
    arguments: &[String],
    timeout_seconds: u64,
    log: &RunLog,
) -> Result<Value, Value> {
    if !COMMANDS.contains(&command) {
        return Err(tool_error(
            "unknown_command",
            &format!("Unknown AppWrap command: {command}"),
            Some(json!({ "allowedCommands": COMMANDS })),
        ));
    }
    if arguments.len() > 256 || arguments.iter().any(|argument| argument.contains('\0')) {
        return Err(tool_error(
            "invalid_arguments",
            "Arguments must contain at most 256 values and no NUL characters",
            None,
        ));
    }
    if command == "import" {
        validate_import_arguments(arguments)?;
    }
    if command == "source-hints" {
        validate_source_hints_arguments(arguments)?;
    }
    let executable = std::env::current_exe()
        .map_err(|error| tool_error("executable_path_failed", &error.to_string(), None))?;
    let _ = log.write("info", &format!("MCP command started: {command}"));
    let mut process = Command::new(executable)
        .arg("--cli")
        .arg(command)
        .arg("--json")
        .args(arguments)
        .env("APPWRAP_HEADLESS", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| tool_error("spawn_failed", &error.to_string(), None))?;
    let child_id = process.id();
    let stdout = process.stdout.take();
    let stderr = process.stderr.take();
    let stdout_thread =
        stdout.map(|output| thread::spawn(move || read_capped(output, MAX_TOOL_OUTPUT)));
    let stderr_thread =
        stderr.map(|output| thread::spawn(move || read_capped(output, MAX_ERROR_OUTPUT)));
    let (sender, receiver) = mpsc::channel();
    let waiter = thread::spawn(move || {
        let _ = sender.send(process.wait());
    });
    let status = match receiver.recv_timeout(Duration::from_secs(timeout_seconds)) {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            return Err(tool_error("process_wait_failed", &error.to_string(), None));
        }
        Err(_) => {
            drop(receiver);
            // The waiter owns the Child handle, so terminate the isolated
            // process tree through the Windows adapter before joining it.
            let _ = Command::new("taskkill.exe")
                .args(["/PID", &child_id.to_string(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let _ = waiter.join();
            return Err(tool_error(
                "timeout",
                &format!("AppWrap command exceeded {timeout_seconds} seconds"),
                Some(json!({ "command": command, "timeoutSeconds": timeout_seconds })),
            ));
        }
    };
    let stdout = stdout_thread
        .and_then(|thread| thread.join().ok())
        .and_then(Result::ok)
        .unwrap_or_default();
    let stderr = stderr_thread
        .and_then(|thread| thread.join().ok())
        .and_then(Result::ok)
        .unwrap_or_default();
    let _ = waiter.join();
    let stderr = redact_diagnostic(&stderr);
    if command == "import" && matches!(status.code(), Some(0 | 6 | 7)) {
        let report = migration_result(status.code().unwrap_or(1), &stdout)?;
        let _ = log.write("info", "MCP migration review report completed");
        return Ok(report);
    }
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        let _ = log.write(
            "error",
            &format!("MCP command failed: {command} (exit {code})"),
        );
        let structured = serde_json::from_str::<Value>(stderr.trim()).ok();
        let message = structured
            .as_ref()
            .and_then(|value| value.get("error"))
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .unwrap_or(&stderr)
            .to_string();
        let error_code = structured
            .as_ref()
            .and_then(|value| value.get("error"))
            .and_then(|error| error.get("code"))
            .and_then(Value::as_str)
            .unwrap_or("command_failed")
            .to_string();
        return Err(tool_error(
            &error_code,
            &message,
            Some(json!({ "command": command, "exitCode": code, "stderr": stderr })),
        ));
    }
    let _ = log.write("info", &format!("MCP command completed: {command}"));
    if stdout.trim().is_empty() {
        return Ok(json!({ "command": command, "completed": true }));
    }
    serde_json::from_str(&stdout).map_err(|error| {
        tool_error(
            "invalid_cli_output",
            &format!("AppWrap returned invalid JSON: {error}"),
            Some(json!({ "stdout": redact_diagnostic(&stdout) })),
        )
    })
}

/// Guard the exact argument vector before the child sees any global mode flags.
fn validate_source_hints_arguments(arguments: &[String]) -> Result<(), Value> {
    if arguments.len() == 1 && !arguments[0].trim().is_empty() && !arguments[0].starts_with('-') {
        Ok(())
    } else {
        Err(tool_error(
            "invalid_source_hints_arguments",
            "source-hints accepts exactly one local source folder, not options.",
            None,
        ))
    }
}

/// Keep review read-only on this entry point. A human can explicitly save
/// the project or report via the CLI after seeing its review outcome.
fn validate_import_arguments(arguments: &[String]) -> Result<(), Value> {
    let valid_value = |value: &str| !value.trim().is_empty() && !value.starts_with('-');
    let invalid = || {
        tool_error(
            "invalid_import_arguments",
            "For an MCP import review, pass the source path first, then optional --from and --root values. To save a project or report, use the CLI separately.",
            None,
        )
    };
    let (source, options) = arguments.split_first().ok_or_else(invalid)?;
    let (pairs, tail) = options.as_chunks::<2>();
    if !valid_value(source) || !tail.is_empty() {
        return Err(invalid());
    }
    let mut has_from = false;
    let mut has_root = false;
    for [option, value] in pairs {
        let seen = match option.as_str() {
            "--from" => &mut has_from,
            "--root" => &mut has_root,
            _ => return Err(invalid()),
        };
        if *seen || !valid_value(value) {
            return Err(invalid());
        }
        *seen = true;
    }
    Ok(())
}

/// The CLI returns a report even when work remains. Preserve that report
/// instead of converting the domain outcome into an empty transport error.
fn migration_result(code: i32, stdout: &str) -> Result<Value, Value> {
    let expected = match code {
        0 => "ready",
        6 => "manual_work",
        7 => "blocked",
        _ => "",
    };
    let invalid = || {
        tool_error(
            "invalid_import_response",
            "The migration review did not return a complete report. For a large project, use the CLI with --report.",
            Some(json!({ "exitCode": code })),
        )
    };
    let value: Value = serde_json::from_str(stdout).map_err(|_| invalid())?;
    if value.get("schema_version").and_then(Value::as_u64) != Some(1)
        || value.get("outcome").and_then(Value::as_str) != Some(expected)
        || value.get("findings").and_then(Value::as_array).is_none()
    {
        return Err(invalid());
    }
    Ok(value)
}

fn read_capped<R: Read>(mut reader: R, maximum: usize) -> std::io::Result<String> {
    let mut retained = Vec::with_capacity(maximum.min(64 * 1024));
    let mut buffer = [0u8; 8192];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let remaining = maximum.saturating_sub(retained.len());
        if remaining > 0 {
            retained.extend_from_slice(&buffer[..count.min(remaining)]);
        }
    }
    Ok(String::from_utf8_lossy(&retained).into_owned())
}

fn required_string(args: &Value, name: &str) -> Result<String, Value> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| json_rpc_error(-32602, format!("Missing string argument: {name}"), None))
}

fn optional_string(args: &Value, name: &str) -> Result<Option<String>, Value> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.clone())),
        Some(_) => Err(json_rpc_error(
            -32602,
            format!("{name} must be a string"),
            None,
        )),
    }
}

fn string_array(args: &Value, name: &str) -> Result<Vec<String>, Value> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value.as_str().map(str::to_string).ok_or_else(|| {
                    json_rpc_error(-32602, format!("{name} must contain only strings"), None)
                })
            })
            .collect(),
        Some(_) => Err(json_rpc_error(
            -32602,
            format!("{name} must be an array"),
            None,
        )),
    }
}

fn optional_u64(args: &Value, name: &str) -> Result<Option<u64>, Value> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| {
            json_rpc_error(-32602, format!("{name} must be an unsigned integer"), None)
        }),
    }
}

fn push_option(arguments: &mut Vec<String>, flag: &str, value: Option<String>) {
    if let Some(value) = value {
        arguments.push(flag.into());
        arguments.push(value);
    }
}

fn tool_error(code: &str, message: &str, data: Option<Value>) -> Value {
    json!({
        "code": code,
        "message": redact_diagnostic(message),
        "data": data.map(redact_value),
    })
}

fn redact_value(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_diagnostic(&text)),
        Value::Array(values) => Value::Array(values.into_iter().map(redact_value).collect()),
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, redact_value(value)))
                .collect(),
        ),
        other => other,
    }
}

fn json_rpc_error(code: i64, message: impl Into<String>, data: Option<Value>) -> Value {
    json!({ "code": code, "message": message.into(), "data": data })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialization_advertises_tools_and_no_network_transport() {
        let result = initialize(&json!({
            "params": { "protocolVersion": "2025-03-26" }
        }))
        .unwrap();
        assert_eq!(result["protocolVersion"], "2025-03-26");
        assert_eq!(result["capabilities"]["tools"]["listChanged"], false);
        assert!(tool_definitions()
            .iter()
            .any(|tool| tool["name"] == "appwrap_command"));
    }

    #[test]
    fn invalid_tool_arguments_are_structured() {
        let error = required_string(&json!({}), "manifest").unwrap_err();
        assert_eq!(error["code"], -32602);
    }

    #[test]
    fn malformed_protocol_requests_receive_invalid_request() {
        let log = RunLog::default();
        let response = handle_request(&json!({ "method": "ping" }), &log).unwrap();
        assert_eq!(response["error"]["code"], -32600);
        let response = handle_request(&json!([]), &log).unwrap();
        assert_eq!(response["error"]["code"], -32600);
    }

    #[test]
    fn tool_names_are_unique_with_object_schemas() {
        let tools = tool_definitions();
        let mut names: Vec<&str> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "duplicate tool names");
        for tool in &tools {
            assert_eq!(
                tool["inputSchema"]["type"], "object",
                "tool {} lacks an object inputSchema",
                tool["name"]
            );
        }
        for required in [
            "install_app",
            "uninstall_app",
            "apply_update",
            "self_update",
            "rollback_list",
            "rollback_to",
            "create_delta",
            "apply_delta",
            "sign_authenticode",
            "keygen",
            "save_receipt",
            "template_list",
            "template_export",
            "template_import",
            "telemetry_status",
            "telemetry_set",
            "check_environment",
            "inspect_installer",
            "check_update",
            "list_plugins",
            "recommend_package",
            "finish_action",
        ] {
            assert!(names.contains(&required), "missing tool {required}");
        }
    }

    #[test]
    fn source_hints_never_accepts_mode_or_mutation_flags() {
        let arguments = |items: &[&str]| {
            items
                .iter()
                .map(|item| (*item).into())
                .collect::<Vec<String>>()
        };
        assert!(COMMANDS.contains(&"source-hints"));
        assert!(validate_source_hints_arguments(&arguments(&[r"C:\Source folder"])).is_ok());
        for invalid in [
            &[][..],
            &[""],
            &["--mcp"],
            &["C:/Source", "--mcp"],
            &["C:/Source", "--overwrite"],
            &["C:/Source", "D:/Other"],
        ] {
            assert!(
                validate_source_hints_arguments(&arguments(invalid)).is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn migration_only_accepts_read_only_arguments() {
        let arguments = |items: &[&str]| {
            items
                .iter()
                .map(|item| (*item).into())
                .collect::<Vec<String>>()
        };
        assert!(COMMANDS.contains(&"import"));
        assert!(validate_import_arguments(&arguments(&[
            "project.nsi",
            "--from",
            "nsis",
            "--root",
            "Project Folder"
        ]))
        .is_ok());
        for invalid in [
            &[][..],
            &["--root", "project.nsi"],
            &["project.nsi", "--root"],
            &["project.nsi", "--output", "project.toml"],
            &["project.nsi", "--report", "report.json"],
            &["project.nsi", "--from", "nsis", "--from", "inno"],
            &["project.nsi", "--root", " "],
        ] {
            assert!(
                validate_import_arguments(&arguments(invalid)).is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn migration_reports_keep_nonzero_review_outcomes() {
        for (code, outcome) in [(0, "ready"), (6, "manual_work"), (7, "blocked")] {
            let data = json!({ "schema_version": 1, "outcome": outcome, "findings": [] });
            assert_eq!(migration_result(code, &data.to_string()).unwrap(), data);
        }
        assert!(migration_result(6, "{}").is_err());
        assert!(
            migration_result(7, r#"{"schema_version":1,"outcome":"ready","findings":[]}"#).is_err()
        );
        assert!(migration_result(7, "\n").is_err());
    }

    #[test]
    fn command_allowlist_rejects_shell_metacharacters() {
        let log = RunLog::default();
        let error = execute_cli("install; calc", &[], 1, &log).unwrap_err();
        assert_eq!(error["code"], "unknown_command");
    }
}

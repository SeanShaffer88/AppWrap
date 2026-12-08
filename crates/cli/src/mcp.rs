//! Dependency-free MCP stdio adapter.
//!
//! MCP uses newline-delimited JSON-RPC over stdin/stdout. Keeping the transport
//! here avoids adding a network stack or GUI runtime to headless clients. The
//! adapter exposes the public CLI as the single command boundary, so AI clients
//! receive exactly the same validation and compiler/runtime behavior as humans.
//! Start it with `AppWrap.exe --mcp`; stdout carries only protocol frames.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Mutex;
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
    serde_json::to_writer(writer, response)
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
        "instructions": "Use appwrap_help for the complete CLI. Use typed tools for common package workflows and appwrap_command for every CLI command, including install, update, rollback, delta, signing, templates, receipts, and logs. All operations are local; no telemetry or network service is started."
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
            "Execute any public AppWrap CLI command with structured JSON output. Arguments are passed without a shell.",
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
    ]
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema
    })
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

fn required_string<'a>(args: &'a Value, name: &str) -> Result<String, Value> {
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
        "data": data.map(|value| redact_value(value)),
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
                .collect::<BTreeMap<_, _>>(),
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
    fn command_allowlist_rejects_shell_metacharacters() {
        let log = RunLog::default();
        let error = execute_cli("install; calc", &[], 1, &log).unwrap_err();
        assert_eq!(error["code"], "unknown_command");
    }
}

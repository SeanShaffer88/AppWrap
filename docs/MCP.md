# MCP server reference

AppWrap 1.6.0 embeds an MCP server in the existing Windows `AppWrap.exe`.
There is no second server executable, icon set, installer asset, or runtime to
install. MCP and CLI mode start without WebView2 and do not display desktop UI.

## Start the server

The server speaks newline-delimited JSON-RPC 2.0 over standard input/output.
`stdout` is reserved exclusively for protocol messages; diagnostics go to stderr
and the local `run.log`.

Configure an MCP client with argument-vector configuration equivalent to:

```json
{
  "mcpServers": {
    "appwrap": {
      "command": "C:\\Program Files\\AppWrap\\AppWrap.exe",
      "args": ["--mcp"]
    }
  }
}
```

Use the actual installed or extracted executable path. Portable launches also
work: `AppWrapPortable.exe --mcp` forwards the argument to the packaged
`AppWrap.exe`. Close the client's stdin to stop the server cleanly. No network
listener or background process is started by AppWrap itself.

The server negotiates protocol versions `2024-11-05`, `2025-03-26`,
`2025-06-18`, and `2025-11-25`. Unknown requested versions receive
`2025-11-25`. It advertises tools and empty resource/prompt lists.

## Tool design

The server exposes focused tools for common workflows:

- `appwrap_help` — complete public CLI reference.
- `appwrap_command` — every public CLI command, including install, uninstall,
  update, self-update, rollback, delta, Authenticode signing, plugins,
  recommendations, receipts, templates, logs, telemetry, and finish actions.
- `validate_package` — parse and validate a TOML/JSON manifest.
- `analyze_package` — run the same pre-build checks as Studio Review.
- `scan_source_folder` — inspect build-machine inputs without modifying them.
- `compile_package` — build an installer through the normal compiler.
- `preview_install` — simulate an install journey without host changes.
- `verify_installer` — inspect payload metadata and trust.
- `verify_receipt` — compare an output hash with its build receipt.
- `read_run_log` — read bounded, redacted local diagnostic lines.

Each focused tool accepts explicit arguments; `appwrap_command` accepts a
command name plus an argument array and an optional timeout (1–1800 seconds,
default 300). `compile_package` allows up to 1800 seconds. Commands are launched
as a child of the same executable with `--cli` and `--json`; no shell is used.
The focused tools delegate to the same boundary rather than duplicating package,
compiler, installer, or trust logic.

Every call returns MCP `content` plus `structuredContent`. Tool failures use
`isError: true`, a stable `code`, a redacted `message`, and optional `data`.
Protocol errors use JSON-RPC error codes. CLI failures preserve their error
category (for example `io`, `validation`, `integrity`, `crypto`, or
`elevation_required`), exit code, and bounded stderr. On timeout the isolated
Windows process tree is terminated.

## Example: initialize and scan

Requests and responses are one JSON object per line.

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"example","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"scan_source_folder","arguments":{"source_root":"C:\\work\\sample-source"}}}
```

A successful scan returns canonical `root`, `files` (relative `source` and
`size`), and `totalBytes`. Symlinks are skipped. The scanner reports a validation
error rather than silently truncating selections above 10,000 files.

## Safety and permissions

- All paths are build-machine paths unless a command explicitly concerns an
  installed app. The server does not interpret paths relative to the AI client;
  supply absolute paths or a documented client working directory.
- Compilation, analysis, and preview are local and do not require network access.
  Updates use signed local feeds; Authenticode timestamping is opt-in.
- Install/uninstall/update/rollback can change the computer. Use preview and
  review first. Privileged actions and plugins still require their normal
  explicit approval flags; MCP does not bypass them.
- MCP sets `APPWRAP_HEADLESS=1`. Elevation-required commands return exit code 5
  and a structured error instead of spawning UAC or a hidden elevated process.
  Run a trusted interactive CLI separately if elevation is intentionally needed.
- Private keys and credentials are never required in tool arguments. Pass only
  local key paths. Sensitive values should use the CLI's environment-variable
  mechanisms, never chat prompts, manifests, or template files.
- Output and diagnostics are redacted. Review output paths before opening or
  deploying generated installers.
- AppWrap has no telemetry beacon, automatic update check, or auto-start.
  `telemetry` remains local-only and off by default.

## Logging

The default log is `%LOCALAPPDATA%\AppWrap\Logs\run.log`. The portable launcher
redirects `LOCALAPPDATA` below its own `Data` directory. Entries are timestamped
UTC JSONL with levels and redacted messages. Logging is best-effort and cannot
turn a successful operation into a failure. Use `--log <file>` for an additional
CLI log, `log path`, or `log tail --lines <count>`.

Studio Preferences includes **Open local run.log…**. The desktop crash hook opens
the log only for an interactive desktop panic; CI, CLI/MCP, and detached loops
never receive pop-ups. Timing-sensitive events are not retained in memory rings;
only bounded command output and bounded log-tail reads are used.

## Client interoperability

The transport and schemas are implemented directly in `crates/cli/src/mcp.rs`
to keep dependencies and release size small. The Windows smoke test in
`scripts/test-cli-mcp.ps1` covers initialization, tool discovery, a local command,
structured failure, and clean EOF shutdown. It runs against the release binary
in Rust checks before release packaging.

# AppWrap v1.3.0

Automation release for the guided Windows installer compiler. The new AppWrap
icon is used by the desktop app, portable launcher, and portable installer. The
release still contains exactly two assets.

## Included

- `AppWrap-v1.3.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.3.0-x64-Portable.paf.exe` — real PortableApps.com installer with a custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Added

- **Embedded MCP server:** `AppWrap.exe --mcp` speaks newline-delimited JSON-RPC over stdio without WebView2, a second executable, a listener, or an SDK dependency. The portable launcher forwards the same argument.
- **AI operation of AppWrap:** focused MCP tools cover package validation, Studio analysis, source scanning, compilation, install preview, installer verification, receipt verification, and log reading. `appwrap_command` exposes every public CLI command, including install, uninstall, updates, rollback, delta, signing, plugins, templates, telemetry, and finish actions.
- **Complete CLI parity:** analysis, source scanning, environment diagnostics, team template import/export, receipt save/verify, log path/tail, and output-folder opening now join the existing compiler and installer commands. Authenticode options are accepted by the CLI parser.
- **Shared headless services:** Studio, CLI, and MCP use the same `appwrap-service` analysis/template/receipt code and the same compiler/runtime libraries. Native folder/file dialogs and output opening remain desktop adapters.
- **Structured failures:** stable core error categories, redacted JSON CLI error envelopes, and structured MCP tool failures preserve codes, messages, and relevant context. Headless elevation requirements never launch UAC or a hidden process.
- **Local diagnostics:** timestamped, secret-redacted `%LOCALAPPDATA%\AppWrap\Logs\run.log`, bounded log-tail reads, Studio **Open local run.log…**, and desktop-only crash-log opening. CLI/MCP/CI do not pop windows.
- **Atomic template/receipt output:** complete writes are staged beside the destination before replacement; existing files still require explicit overwrite from the CLI.
- **Portable lifecycle:** the launcher uses the new icon, a Windows kill-on-close process job, concurrent-session coordination, stale-session recovery, package-local state, and exit cleanup that preserves settings/logs while removing temporary and WebView2 state.
- **PortableApps.com installer:** the portable asset is now a verified `.paf.exe` built with official PortableApps.com Installer 3.9.26 and a custom 328×628 AppWrap welcome/finish banner.

## Engineering safeguards

- Commands reuse the public CLI as the MCP boundary rather than duplicating package, compiler, installer, or trust logic.
- MCP starts isolated child processes with argument vectors, bounded captured output, explicit timeouts, and Windows process-tree termination on timeout.
- Logging is best-effort and cannot turn a successful transaction into a failure.
- The desktop release unwinds through its crash logger so Rust panics produce a local `run.log` before exit.
- No telemetry beacon, auto-update, auto-start, host/registry pollution, or new network dependency was added.

## Verification

- Windows CI runs core, compiler, plugin API, portable launcher, runtime, shared service, and CLI tests.
- The Windows release binary is exercised through an MCP stdio smoke test: initialize, tool discovery, source scan, structured failure, key generation, compilation, embedded-signer verification, receipt verification, and clean EOF shutdown.
- Browser suites passed the Standard first-run build, Expert changes, actionable failure recovery, preview, quality checks, dry-run sandbox, receipts, compact layout, and generated-installer controls.
- The release workflow retains MSVC release builds, embedded frontend/capability checks, installer-overlay verification, portable-launcher lifecycle tests, PAF structure/banner hash verification, and exactly two published assets.
- Full implementation and remaining qualifications are documented in `docs/VERIFICATION.md` and `ROADMAP.md`.

## Limits

The MCP server runs locally and is not a remote multi-user service. It does not
bypass privileged action/plugin approvals. The Test sandbox remains a dry-run
rehearsal, not a disposable VM. Native Windows install, elevation, WebView2,
services, firewall, plugins, rollback, updates, and Authenticode still require
qualification on real Windows 10/11 hosts. The embedded Ed25519 payload signature
is separate from Authenticode.

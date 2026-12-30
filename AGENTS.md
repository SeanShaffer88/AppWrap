# AGENTS.md — working with AppWrap

AppWrap is an offline-first Windows installer compiler and generated-installer
runtime, packaged as a Rust/Tauri desktop app. This guide is for local AI
agents (and humans driving them) that want to use or develop AppWrap.

## Read-on-entry map

Before changing a subsystem, read the relevant context below in addition to this guide. For cross-subsystem work, read each applicable context. These are navigation aids, not replacements for the rules, specifications, or release gates.

- Studio and generated installer interface: [ui/CONTEXT.md](ui/CONTEXT.md).
- Release packaging, signatures, and output files: [packaging/CONTEXT.md](packaging/CONTEXT.md).
- Test runners, fixtures, and qualification: [scripts/CONTEXT.md](scripts/CONTEXT.md). Start here for changes in `scripts/` or `tests/`.

## Using the product headlessly

Two equivalent surfaces; everything else is sugar on top of both:

- **MCP**: `AppWrap.exe --mcp` — newline-delimited JSON-RPC 2.0 over stdio.
  32 tools: core workflow (`validate_package`, `analyze_package`,
  `scan_source_folder`, `compile_package`, `preview_install`,
  `verify_installer`, `verify_receipt`, `read_run_log`, `appwrap_help`,
  `appwrap_command`), read-only diagnostics, and typed mutating tools. See
  [docs/MCP.md](docs/MCP.md).
- **CLI**: `AppWrap.exe --cli <command> [args...] [--json]` — the complete
  public surface, including install, uninstall, update, self-update,
  rollback, delta, Authenticode signing, plugins, templates, receipts,
  telemetry, and finish actions. `AppWrap.exe --cli --help` lists everything;
  every command supports `--json`.

Client configuration:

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

Set `APPWRAP_HEADLESS=1` to suppress interactive prompts. Elevation-required
commands then return exit code 5 with a structured `elevation_required`
error instead of triggering UAC; run them from an elevated interactive shell
if elevation is intentional.

## Safety contract

- **Dry-run first.** Every host-mutating command supports
  `--dry-run`/`--simulate` (MCP: `"dry_run": true`). Simulated installs,
  uninstalls, updates, rollbacks, and finish actions never change the host.
- **Approvals are real.** Privileged actions, plugins, and Authenticode
  signing each require their normal explicit flags; MCP and CLI never bypass
  them.
- **No silent elevation.** Headless elevation fails closed.
- **Keys stay local.** Private keys are referenced by path or environment
  variable (`--password-env`, DPAPI-protected Ed25519 key files); never paste
  keys into prompts, manifests, or templates.
- **Telemetry is local-only**, off by default. `telemetry status|enable|disable|clear` manages it; nothing is uploaded.
- **Build paths are host paths.** MCP/CLI tools read and write the machine
  running AppWrap, not the agent's workspace; use absolute paths.

## Sample demonstration installer

Every release (from v1.10.0) publishes
`AppWrap-v<version>-x64-Sample-Setup.exe` alongside Setup and Portable. It is
built from [`packaging/sample/`](packaging/sample/) with the release signing
key and is inert:

- Installs `Sample.txt`, `README.txt`, `LICENSE.txt` (required `core`
  component) and `Extras.txt` (optional `extras` component) to
  `{localappdata}\Programs\AppWrap Sample`.
- Demonstrates the MIT license page (acceptance required), component
  selection, install-location editing, progress, and the finish page
  ("Open the install folder", "Visit the AppWrap project on GitHub").
- Contains no executables, shortcuts, actions, or plugins.
- Uninstall: Settings > Apps, or `AppWrap.exe --cli uninstall --app-id appwrap-sample`.

Verify integrity before running it:

```powershell
./scripts/verify-release-assets.ps1 -ReleaseTag v1.13.0 `
  -ExpectedSetupSha256 <hash> -ExpectedPortableSha256 <hash> -ExpectedSampleSha256 <hash>
```

## Developing this repository

Platform reality: the Tauri/CLI/MCP crates are `#![cfg(windows)]`; the
platform-neutral core builds and tests anywhere. On Linux you can run the
core suites (`cargo test -p appwrap-core ...` or `cargo test --workspace`
with the platform-neutral crates) and the packaging/contract tests
(`python3 scripts/test-portable-packaging.py`). Windows is required for the
full workspace build, CLI/MCP stdio smoke (`scripts/test-cli-mcp.ps1`),
portable-launcher lifecycle tests, and the release packaging itself.

Key paths:

- `crates/core` — manifest schema, compiler/install/runtime primitives,
  platform-neutral and unit-tested.
- `crates/cli` — `--cli` parser, `mcp.rs` (stdio JSON-RPC server).
- `src-tauri` — desktop Studio (Tauri commands; GUI-only capabilities live
  here and are intentionally not in CLI/MCP).
- `packaging/` — installer manifest templates, portable-package inputs, and
  the sample package; `scripts/package_release.py` builds/verifies all
  release assets and aborts on any signature/hash mismatch.
- `.github/workflows/release-v<version>.yml` — tag-guarded release:
  rebuilds, verifies, and publishes exactly the expected assets, then the
  read-only `verify-release.yml` re-checks them post-publication.

Rules of the house:

- Do not commit `devtools-portableapps-appwrap-lessons.patch` (local notes).
- Keep the tagged release contract in sync everywhere: workflow,
  `verify-release.yml`, `scripts/verify-release-assets.ps1`,
  `scripts/test-portable-packaging.py`, `packaging/RELEASE-NOTES.md`,
  `docs/VERIFICATION.md`. Currently: exactly three assets.
- `docs/MCP.md` must match `crates/cli/src/mcp.rs`; update both together.
- Tagging/publishing is a separate, explicitly confirmed step — the release
  workflow runs on tag push and mutates the GitHub release.

## Docs map

- [docs/MCP.md](docs/MCP.md) — MCP server reference.
- [docs/AGENT-CAPABILITIES.md](docs/AGENT-CAPABILITIES.md) — full Studio-command ↔ CLI/MCP audit.
- [docs/CLI.md](docs/CLI.md) — CLI reference.
- [docs/MANIFEST.md](docs/MANIFEST.md) — manifest schema reference.
- [docs/DRY-RUN.md](docs/DRY-RUN.md) — simulation mode and side-effect boundary.
- [docs/RELEASE-SIGNING.md](docs/RELEASE-SIGNING.md) — signing and asset verification.
- [docs/VERIFICATION.md](docs/VERIFICATION.md) — release verification log and required Windows qualification.

<!-- toolbox-contract:begin -->
## Toolbox handoff

Use the [shared Toolbox guide](https://github.com/SeanShaffer88/aitools/blob/main/docs/LOCAL-TOOLBOX.md) before planning a build, test, package check, or release check. Use the project's own instructions and pinned tool versions first.

- On a configured Windows workbench, run the local Toolbox status check and use the relevant Headroom preflight before a large job. For GateRunner, preview the project gate, review its commands and checkout, then run the reviewed gate. Without the workbench, use the same repository-native commands and report which Toolbox checks were not run.
- Delegate only named, reviewed checks. Pass the checkout and revision, the files or fixture, the expected result, and the evidence to return. Use Toolbox handoff for supported offline evidence checks. Do not give another worker release, publish, credential, or cleanup authority through a handoff.
- Reuse PublishPilot for release-file verification, PortableProfiles for portable launcher checks, and the project's documented tools for native tests. A helper result is evidence for that check only; it cannot waive any required project or release gate.
<!-- toolbox-contract:end -->

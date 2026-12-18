# AppWrap

Build Windows setup programs with a guided desktop editor or command-line tools.

AppWrap is free and open source, with no paid tier, bundleware, or adware.
It is a Windows-native, offline-first, project-based, wizard-driven, and
portable-aware installer builder. AppWrap sends no telemetry; optional local
diagnostics stay on the PC.

**Design target:** Workflow-compatible and option-equivalent with Install
Creator 2 Pro, with an original interface and implementation. This is a goal,
not a claim of complete parity or project-file interchange. The three-step
wizard stays the default. Full Setup and Advanced expose the detailed workflow.
AppWrap uses a typed, schema-driven project and is designed to be secure by
default, keyboard-first, and audit-friendly. Test build, signing, and rollback
claims against the actual artifact and Windows configuration. See the
[product design standard and PortableApps scope](docs/WORKFLOW-PARITY.md).

**On this page:** [Start here](#start-here) · [Screenshots](#screenshots) · [Guide](#help-and-reference)

## Start here

Download the Windows setup or portable edition of **AppWrap itself**. In 1.15.0, the desktop editor provides guided Basic and configurable Expert workflows for Windows MSI, PortableApps.com, and sample installer output. The sample installer is a demo.

[Download and release notes](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.15.0)

**First installer:** Open a starter project, add your app files, and choose **Build installer**. Test the result before distributing it.

**Studio needs Microsoft Edge WebView2 Runtime.** If Studio cannot open, install or repair the runtime, then open AppWrap again. For an offline PC, get the x64 [Evergreen Standalone Installer](https://developer.microsoft.com/en-us/microsoft-edge/webview2/#download-section) on a PC with internet access. The AppWrap CLI and MCP server do not need WebView2.

## Screenshots

![AppWrap showing Basic and Expert modes over the setup editor](docs/screenshots/appwrap-1.13.0-first-launch.png)

The screenshot is retained as a historical layout reference; current 1.15.0 builds use the Basic/Expert studio workflow.

## Help and reference

<details>
<summary>Usage and troubleshooting</summary>

AppWrap is an offline-first Windows installer compiler and generated-installer runtime. Package authors write a declarative TOML or JSON manifest, review a virtual install preview, sign the payload with an Ed25519 key, and produce a self-contained `.exe`. No account, network service, .NET runtime, MSBuild, Inno Setup, NSIS, or PortableApps backend is required at install time.

> **Status:** v1.15.0 packages the Rust/Tauri compiler/runtime—including embedded MCP automation and CLI support—as a per-user MSI, a PortableApps.com `.paf.exe` installer, and an inert **Sample** demonstration installer. Basic mode is guided; Expert mode exposes the full configuration surface. AppWrap remains offline and does not require an Authenticode certificate. See [verification](docs/VERIFICATION.md) for observed Windows qualification and remaining limits.

## Guided studio

**Setup Wizard** opens over **Advanced** at each launch by default. On the first page, select **Do not open Setup Wizard at startup** to go directly to Advanced next time. Use **Next** and **Back** to work through the same project without leaving the wizard. Close it at any time to return to Advanced; **Wizard…** reopens it and lets you change the startup preference. The six Advanced icons are Files, Wizard Texts, Window, Options, Uninstaller, and Build. Hover to see a label.

**View → Expert Pipeline** opens the existing pipeline beside a simulated installer preview. It shares the same project and build safeguards as Advanced and the setup wizard. Select a node to edit its inputs or run checks. The bottom tabs open Manifest, Assets, Pipeline, Rehearsal, PortableApps, Build and Receipt. The timeline shows stage order. Its bars do not measure elapsed time. Read actual build messages and receipts in the output console.

Drag a divider or use the arrow keys to resize panes. Toggle the explorer with **Ctrl+B**, inspector with **Ctrl+Alt+B**, and timeline and console with **Ctrl+J**. In small windows, use the same controls to open the side panels over the editor. **Ctrl+1**, **Ctrl+2** and **Ctrl+3** open Manifest, Build and Receipt. **Ctrl+Shift+B** starts the build workflow.

1. Describe the app in everyday language or choose a starter template.
2. Select the app files folder **on the build machine** and choose **Include all files**. AppWrap generates editable package entries.
3. Choose the output `.exe` path and create or select a local signing key. Private keys are never embedded in the installer.
4. Review compatibility, planned changes, uninstall/rollback behavior, accessibility checks, and any warnings.
5. Build locally. The Rust compiler reports progress; the result includes the output folder, hashes, and a reproducible receipt.

The studio also provides an installer-screen preview, receipt comparison, grouped diagnostics, and an offline dry-run install rehearsal. Templates can be imported/exported as local versioned JSON. Complex TOML comments and multiline strings are best kept in Expert Code view; see the visual-editor limitations in [ROADMAP.md](ROADMAP.md). A true disposable-VM sandbox is also tracked there. The browser preview cannot invoke compiler commands; launch `AppWrap.exe` for real builds.

## Quick start (CLI)

1. Create a signing key:

   ```powershell
   .\target\release\appwrap.exe --cli keygen .\keys\release.key
   ```

2. Copy `ui/examples/minimal.toml` and place `App.exe` and `extras.txt` in a source folder. Adjust package identity and file sizes/hashes as needed.
3. Compile:

   ```powershell
   .\target\release\appwrap.exe --cli compile .\package.toml `
     --root .\source --output .\Sample-Setup.exe `
     --runtime .\target\release\appwrap.exe `
     --signing-key .\keys\release.key --key-id release
   ```

4. Verify the embedded signer before deployment:

   ```powershell
   .\target\release\appwrap.exe --cli verify .\Sample-Setup.exe --trusted-key <public-key-hex>
   ```

5. Preview or install:

   ```powershell
   .\target\release\appwrap.exe --cli preview .\Sample-Setup.exe --scope user
   .\Sample-Setup.exe
   ```

See [the CLI reference](docs/CLI.md) and [manifest reference](docs/MANIFEST.md) for the complete command and schema surface.

## AI automation and MCP

`AppWrap.exe --mcp` starts the embedded [MCP stdio server](docs/MCP.md) without a
second executable or a network service. It exposes 32 tools: focused
package/review/build tools, read-only diagnostics (`check_environment`,
`inspect_installer`, `check_update`, `list_plugins`, `rollback_list`,
`recommend_package`, `template_list`, `telemetry_status`), typed mutating tools
(`install_app`, `uninstall_app`, `apply_update`, `self_update`, `rollback_to`,
`keygen`, `sign_authenticode`, `create_delta`, `apply_delta`, `save_receipt`,
`template_export`, `template_import`, `telemetry_set`, `finish_action`), and
`appwrap_command` for the complete CLI, including install, uninstall, update,
rollback, signing, templates, receipts, and diagnostics. Compiler and installer
logic is shared with Studio rather than reimplemented. See [AGENTS.md](AGENTS.md)
for the agent-oriented quickstart and safety contract.

Example client configuration:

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

MCP failures contain structured, redacted error codes. Elevation-required
commands return an actionable error instead of opening UAC. AppWrap starts no
listener, beacon, or background updater.

Local timestamped diagnostics are available under
`%LOCALAPPDATA%\AppWrap\Logs\run.log` (below portable `Data` when redirected).
Studio Preferences includes **Open local run.log…**; the desktop opens it
automatically only after an interactive crash, never in CI/headless loops.

## Release packages

The v1.15.0 release contains exactly three assets:

- `AppWrap-v1.15.0-x64-Setup.msi` — per-user Windows installer.
- `AppWrap-v1.15.0-x64-Portable.paf.exe` — install the PortableApps.com package and run `AppWrapPortable.exe`.
- `AppWrap-v1.15.0-x64-Sample-Setup.exe` — inert demonstration of the generated installer UI.

The portable installer follows the PortableApps.com format with `AppInfo`, `App`,
and `Data` directories and includes a custom AppWrap left-pane banner. Its
MIT-licensed launcher forwards arguments to
`App\AppWrap.exe`, redirects mutable state below `Data`, terminates remaining child processes on
exit, and removes temporary/WebView2 state while preserving settings and logs.
See [release packaging](packaging/README.md) for reproducible commands.

## Safety model

- Every payload chunk is authenticated and every file hash is checked during extraction.
- The overlay signature binds the runtime-template hash, archive hash, and manifest hash.
- Paths are validated against traversal, absolute paths, drive/UNC paths, and unsupported destination tokens.
- Host mutations are journaled; failures restore the previous installation.
- Per-machine installation requires elevation. Elevated, PowerShell, service, firewall, and plugin actions require explicit approval.
- Plugins are opt-in, pinned by SHA-256, and isolated behind a versioned C ABI.
- Telemetry is local-only, off by default, and opt-in.

## Documentation

- [Architecture and format](docs/ARCHITECTURE.md)
- [Manifest reference](docs/MANIFEST.md)
- [CLI reference](docs/CLI.md)
- [MCP server reference](docs/MCP.md)
- [Security policy](docs/SECURITY.md)
- [Verification status](docs/VERIFICATION.md)
- [Studio layout verification](docs/ui-layout.md)
- [Product roadmap](ROADMAP.md)
- [Offline source-cache audit](docs/SOURCE-CACHE-AUDIT.md)
- [Source availability](SOURCE-AVAILABILITY.md)
- [Third-party notices](THIRD-PARTY-NOTICES.md)

## License

MIT. See [LICENSE](LICENSE).

</details>

<details>
<summary>Build, tests and automation</summary>

## Workspace

| Crate | Responsibility |
| --- | --- |
| `appwrap-core` | Manifest model, conditions, archive/overlay format, signatures, delta, journal, updates, themes, i18n, telemetry, and planning |
| `appwrap-compiler` | Offline package compilation, atomic publication, build records, signing helpers |
| `appwrap-runtime` | Transactional install/uninstall, Windows integration, WebView2 preflight, plugin host |
| `appwrap-plugin-api` | Versioned C ABI with panic/ownership boundaries |
| `appwrap-cli` | Complete Windows CLI and embedded MCP stdio server |
| `appwrap-service` | Headless Studio analysis, source scanning, environment, templates, signing-key creation, and receipts |
| `appwrap-portable-launcher` | PortableApps.com-format launcher with package-local mutable state |
| `src-tauri` | Windows desktop studio and generated-installer UI |

## Build

Install a current stable Rust toolchain with the Windows MSVC target and the Tauri platform prerequisites, then:

```powershell
cargo fetch
cargo test --workspace
cargo build --release -p appwrap
```

The desktop application is written to `target/release/appwrap.exe`. Release builds embed the UI through Tauri's `custom-protocol` feature and do not need the development server. Use the same executable as the `--runtime` template when compiling a package. The compiler appends the signed archive to a copy of that runtime and refuses to overwrite an existing output unless `--overwrite` is explicit.

For UI-only development:

```powershell
node scripts/dev-server.mjs
```

The browser preview can display the studio, but compiler/installer commands require the Tauri desktop bridge.

</details>

# AppWrap

Build Windows setup programs with a guided desktop editor or command-line tools.

**On this page:** [Start here](#start-here) · [Screenshots](#screenshots) · [Guide](#help-and-reference)

## Start here

Download the Windows setup or portable edition of **AppWrap itself**. In 1.13.0, the desktop editor builds standard setup programs. Its PortableApps output controls are not available yet. The sample installer is a demo.

[Download and release notes](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.13.0)

**First installer:** Open a starter project, add your app files, and choose **Build installer**. Test the result before distributing it.

**Studio needs Microsoft Edge WebView2 Runtime.** If Studio cannot open, install or repair the runtime, then open AppWrap again. For an offline PC, get the x64 [Evergreen Standalone Installer](https://developer.microsoft.com/en-us/microsoft-edge/webview2/#download-section) on a PC with internet access. The AppWrap CLI and MCP server do not need WebView2.

## Screenshots

![AppWrap showing Basic and Expert modes over the setup editor](docs/screenshots/appwrap-1.13.0-first-launch.png)

Captured from AppWrap 1.13.0 on Windows. The app is showing its built-in sample project.

## Help and reference

<details>
<summary>Usage and troubleshooting</summary>

AppWrap is an offline-first Windows installer compiler and generated-installer runtime. Package authors write a declarative TOML or JSON manifest, review a virtual install preview, sign the payload with an Ed25519 key, and produce a self-contained `.exe`. No account, network service, .NET runtime, MSBuild, Inno Setup, NSIS, or PortableApps backend is required at install time.

> **Status:** v1.13.0 packages the Rust/Tauri compiler/runtime—including embedded MCP automation (32 tools) and complete CLI support—as a per-user installer, a real PortableApps.com `.paf.exe` portable installer, and an inert **Sample** demonstration installer. Agents can drive the whole product through `AppWrap.exe --mcp` or `AppWrap.exe --cli` (see [AGENTS.md](AGENTS.md)). v1.13.0 ships an original, classic Windows desktop setup-compiler studio: a caption bar and classic menu bar (File/View/Tools/Help) with a compact icon toolbar, a numbered **Setup stages** list down the left — **Project → Files → Installation Options → Appearance → Welcome & Text Pages → Shortcuts → Uninstaller → Build & Test** (plus the inert PortableApps preview) — a large work area on the right, and a bottom strip with Back / Next / Cancel (a **Build installer** button replaces Next on Build & Test), the output dock, and the status bar. Neutral grays, white group panels, 1px borders, a `#0067b8` accent; no third-party artwork or branding. The first-launch screenshot shows the Windows editor. The original layout checks used static gates and a browser test harness. A screenshot does not verify installer operations (see [verification](docs/VERIFICATION.md)). The **Layout** chooser (Studio default, Wide Canvas, Two-Pane Split, Focus Mode; live preview; per-computer persistence) remains available from the View menu. Platform-neutral and Windows automation checks cover the shared services, CLI, MCP stdio, and portable-launcher lifecycle; tagged Windows CI/release results are confirmed before publication. Packaging verifies the setup installer's Ed25519 overlay, archive, manifest, runtime binding, payload hashes, and the portable PAF's structure, icons, and embedded custom banner. Windows execution, Authenticode, and platform integration still require qualification on Windows 10/11.

## Guided studio

The desktop studio starts with a **Basic / Expert** choice. In v1.13.0 the workspace is an original classic setup-compiler wizard: a classic menu bar (File/View/Tools/Help) and icon toolbar across the top, a numbered **Setup stages** list down the left — **Project → Files → Installation Options → Appearance → Welcome & Text Pages → Shortcuts → Uninstaller → Build & Test** (plus the inert PortableApps preview) — a large work area on the right, and a bottom strip with Back / Next / Cancel (a **Build installer** button replaces Next on Build & Test), the output dock, and the status bar. Basic mode is the recommended first-run path and gates later stages until the package definition passes validation; Expert mode replaces the wizard with an IDE-style workspace while the Basic path stays untouched.

Expert mode is a true IDE layout inside the same window: a package explorer with live metadata and the virtual filesystem preview on the left, a tabbed document area (Manifest, Build settings, Receipt) in the center, a Properties & Diagnostics inspector on the right, and an Output/Receipts console at the bottom. Panes are resizable with splitters (drag, or arrow keys with Shift for larger steps and Home/End for the limits), collapsible (Ctrl+B explorer, Ctrl+J console, Ctrl+Alt+B inspector), and the layout, splitters, and active tab persist locally. Ctrl+1/2/3 switches documents and Ctrl+Shift+B builds. The sidebar steps map onto the IDE (Package → Manifest, Configure → Build settings, Build → Receipt, Review → Diagnostics). Basic mode keeps the guided checklists (in the package page and the Files page) and never blocks Expert; both modes share the same validated package format and safeguards. In Basic mode, Files and Build stay locked until the package gate passes; in Expert mode, every page is always available but privileged build actions still require review.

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

The v1.13.0 release contains exactly three assets:

- `AppWrap-v1.13.0-x64-Setup.exe` — per-user installer.
- `AppWrap-v1.13.0-x64-Portable.paf.exe` — install the PortableApps.com package and run `AppWrapPortable.exe`.
- `AppWrap-v1.13.0-x64-Sample-Setup.exe` — inert demonstration of the generated installer UI (MIT license page with required acceptance, required + optional components, finish page). It installs four small text files under `{localappdata}\Programs\AppWrap Sample` and nothing else; uninstall it from Settings > Apps or with `AppWrap.exe --cli uninstall --app-id appwrap-sample`.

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

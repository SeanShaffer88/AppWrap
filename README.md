<div align="center">

<img src="docs/appwrap-icon.png" alt="AppWrap application icon" width="112">

# AppWrap

**Build your own Windows installers.**

Create Windows Setup (`.exe`) and PortableApps packages in one offline-first desktop workspace, or automate Windows Setup builds from the command line.

**Documentation:** **English** · [Español](docs/i18n/README.es.md) · [Français](docs/i18n/README.fr.md) · [Deutsch](docs/i18n/README.de.md) · [Italiano](docs/i18n/README.it.md) · [Português (Brasil)](docs/i18n/README.pt-BR.md) · [Polski](docs/i18n/README.pl.md) · [日本語](docs/i18n/README.ja.md) · [简体中文](docs/i18n/README.zh-Hans.md)

[Downloads](#start-here) · [First package](#quick-start) · [Generated Setup behavior](#generated-windows-setup) · [Screenshots](#screenshots) · [Guide](#help-and-reference)

[![Latest stable release](https://img.shields.io/github/v/release/SeanShaffer88/AppWrap?label=Stable)](https://github.com/SeanShaffer88/AppWrap/releases/latest)
[![Rust checks on main](https://github.com/SeanShaffer88/AppWrap/actions/workflows/rust-checks.yml/badge.svg?branch=main)](https://github.com/SeanShaffer88/AppWrap/actions/workflows/rust-checks.yml?query=branch%3Amain)
[![Windows 11 x64](https://img.shields.io/badge/Windows-11%20x64-0078d4)](docs/VERIFICATION.md)
[![MIT license](https://img.shields.io/badge/license-MIT-green)](LICENSE)

</div>

## Start here

**[Latest stable release](https://github.com/SeanShaffer88/AppWrap/releases/latest) · [All releases](https://github.com/SeanShaffer88/AppWrap/releases)**

Current verified stable release: [AppWrap 1.17.0](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0). The unified Studio workspace is released, with a single composer and optional Advanced Options. Windows 11 x64 is the verified target.

| Choose a package | Download 1.17.0 | What you get |
| --- | --- | --- |
| Windows Studio installer (.msi) | [Download MSI](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Setup.msi) | Install AppWrap Studio for the current user |
| Studio PortableApps (.paf.exe) | [Download PortableApps](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Portable.paf.exe) | Extract the PortableApps package, then run `AppWrapPortable.exe` |
| Sample generated Setup (.exe) | [Download inert sample](https://github.com/SeanShaffer88/AppWrap/releases/download/v1.17.0/AppWrap-v1.17.0-x64-Sample-Setup.exe) | Example of generated Windows Setup, **not** the Studio installer |
| File integrity and sample signer | [Release notes and SHA-256 values](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0) | Published hashes for all three packages and the exact sample's public key |

**Download safely:** verify the official release source and SHA-256 before launching any downloaded file. These are not Authenticode-signed release assertions. A matching hash establishes integrity against the published artifact, not independent publisher identity. For the sample Setup, verify its Ed25519 public key from the trusted release notes outside the installer; do not trust a key copied from the file itself. The sample key does not apply to Studio MSI or PortableApps. Stop if the source or file cannot be verified, and do not bypass Windows warnings automatically.

[Verification status](docs/VERIFICATION.md) · [Security policy](docs/SECURITY.md) · [Release notes](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0)

**Studio needs Microsoft Edge WebView2 Runtime.** If Studio cannot open, install or repair the runtime, then open AppWrap again. For an offline PC, get the x64 [Evergreen Standalone Installer](https://developer.microsoft.com/en-us/microsoft-edge/webview2/#download-section) on a PC with internet access. The AppWrap CLI and MCP server do not need WebView2.

The localized documentation links are machine-translated quick guides awaiting review. The detailed manual below remains canonical English; the links do not imply localized Studio UI.

## Quick start

1. Drop or choose your application folder; AppWrap reads metadata locally without running the app.
2. Review detected fields, including candidate-specific dependency evidence where available, choose Windows Installer, PortableApps, or both, and select an output location. These metadata hints do not install prerequisites automatically.
3. Expand **Advanced Options** for signing, PortableApps configuration, the manifest, or installation behavior. Windows Setup needs an explicit local signing key; PortableApps needs a formatted source folder and authorized pinned tools.
4. Build locally and test the resulting package before distributing it. Review the [generated installer behavior](#generated-windows-setup) and [security policy](docs/SECURITY.md).

## Generated Windows Setup

AppWrap 1.16.4 introduced maintenance improvements for signed per-user applications with a proven hidden-window graceful-close contract. Package authors may opt in through [`upgrade_close_window_class`](docs/MANIFEST.md#installation); the application must save and exit or veto `WM_CLOSE`. The installer does not force termination or preserve unsaved memory, and refuses ambiguous or non-exiting applications before payload changes. A signed `upgrade_hidden_restart_flag` can restore the app to the notification area when its verified main window was hidden; it does not copy process command lines. Existing packages keep the visible-window policy. Setup now selects its package-specific view before revealing the native window; an automatic upgrade begins only after the compact progress view is prepared. Invalid or unreadable executable/package startup reports an error instead of opening Studio.

These behaviors apply to Windows `.exe` installers generated with the current AppWrap runtime, not to AppWrap Studio's own `.msi` or PortableApps package.

- **Remember setup choices.** The installer records Desktop shortcut and Start at login selections separately for each installed application. On compatible owned upgrades, it preserves them. An explicitly deselected old shortcut is removed only when its ownership is verified.
- **Progress-only upgrades.** Ordinary Setup launch skips repeated setup questions only for a strictly newer, compatible signed package matching a verified owned current-user installation. First installs keep the wizard. Ambiguous paths, signer changes, machine-wide scope and complex integrations require review. Downgrades are refused; use explicit rollback instead. Version 1.16.3 also accepts ordinary mixed slash spelling and final-folder capitalization of a verified default root, not arbitrary aliases.
- **Graceful restart.** For admitted automatic upgrades, Setup requests graceful closure of the exact current-user app. It does not force-close an unresponsive application. Setup reopens the verified new entry point only if that app was running; the app is responsible for restoring its own saved data. Unsaved memory and arbitrary window or tray state are not restored by Setup; the explicit signed hidden-start contract above is the scoped exception for a verified hidden main window.
- **Hidden background helpers.** AppWrap-owned console and PowerShell helpers run without terminal windows while retaining output, errors and timeout handling. Actual app launches, UAC consent, interactive prerequisites, and third-party programs that deliberately open windows are outside this behavior.

Already generated or registered installers retain the runtime embedded in them. A new compatible, verified update can replace that installer; releasing AppWrap alone does not modify previously published packages.

## Screenshots

![AppWrap 1.16.4 Studio with an empty sample project, folder drop zone, package types, destination and Advanced Options](docs/screenshots/appwrap-1.16.4-studio.png)

*Actual 1.16.4 Studio launch with an empty synthetic project in the qualified PortableApps run; cropped to the application window.*

<details>
<summary>Earlier workspace and first-launch examples</summary>

![AppWrap unified workspace on a synthetic application fixture](docs/screenshots/appwrap-unified-workspace.png)

Illustrative unified composer, not an exact capture of every release state.

![AppWrap 1.13.0 first launch](docs/screenshots/appwrap-1.13.0-first-launch.png)

Historical 1.13.0 first-launch view.

</details>

## Help and reference

<details>
<summary>Usage and troubleshooting</summary>

AppWrap is an offline-first Windows installer compiler and generated-installer runtime. Package authors write a declarative TOML or JSON manifest, review a virtual install preview, sign the payload with an Ed25519 key, and produce a self-contained `.exe`. Standard Setup does not need an AppWrap account, server, MSBuild, Inno Setup, NSIS, or a PortableApps backend. Its graphical wizard uses WebView2; applications and configured prerequisite actions may have their own requirements.

> Build and release qualification is tracked in [verification](docs/VERIFICATION.md). Studio authoring and the generated Setup wizard are separate interfaces; see the [current generated installer behavior](#generated-windows-setup).

## One workspace

1. **Choose Folder** or drop a folder. AppWrap inspects executable metadata without running the application. Select the main executable if there are several. Detected fields are suggestions, not proof of identity.
2. Review the app name and version. Supply any missing publisher details in **Advanced Options**. A .NET metadata hint is not a dependency guarantee.
3. Select **Windows Installer**, **PortableApps**, or **Both Packages** and review the output paths. Windows Setup requires an explicit local signing key. PortableApps requires an existing formatted source folder and locally authorized pinned tools.
4. Build locally. The result reports names, sizes and validation, with open-folder and log actions. Installer preview, rehearsal, detailed logs, receipts and raw TOML/JSON remain under **Advanced Options**.

Use **File** to open or save existing projects. **Ctrl+S** saves only; **F7** starts the build workflow. Recent projects and draft recovery stay local. The browser layout fixture cannot invoke the compiler. Use the Windows app for real packages and see the [redesign audit](docs/UNIFIED-WORKSPACE-AUDIT.md) for limits.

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

Example client configuration (replace `YourName` with your Windows account name, or provide the actual path to `AppWrap.exe`):

```json
{
  "mcpServers": {
    "appwrap": {
      "command": "C:\\Users\\YourName\\AppData\\Local\\AppWrap Studio\\AppWrap.exe",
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

The standard AppWrap release publishes its own per-user MSI, a PortableApps.com package, and an inert generated Setup demonstration. The [current 1.17.0 downloads](#start-here) are listed above. AppWrap Studio creates separate Windows Setup `.exe` and PortableApps output packages from your own application files.

The portable installer follows the PortableApps.com format with `AppInfo`, `App`,
and `Data` directories and includes a custom AppWrap left-pane banner. Its
MIT-licensed launcher forwards arguments to
`App\AppWrap.exe`, redirects mutable state below `Data`, terminates remaining child processes on
exit, and removes temporary/WebView2 state while preserving settings and logs.
See [release packaging](packaging/README.md) for reproducible commands.

## Safety model

- Every payload chunk is authenticated and every file hash is checked during extraction.
- The overlay signature binds the runtime-template hash, archive hash, and manifest hash.
- Manifest payload destinations are validated against traversal, absolute paths, drive/UNC paths, and unsupported destination tokens.
- Host mutations are journaled. Supported recovery and rollback paths are qualified; unsafe or uncertain states require review rather than a blanket recovery guarantee.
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

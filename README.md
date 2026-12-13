# AppWrap

Build Windows installers with the desktop editor or command line. [Download AppWrap 1.13.0](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.13.0).

> [!WARNING]
> If AppWrap 1.13.0 refuses to update a per-user installation of 1.12.0, keep your current installation. Do not uninstall it to get past the warning.

## Features

- Use **Basic** mode for guided steps or **Expert** mode to edit your package directly.
- Check which files and shortcuts Setup will add before you build it.
- Build and sign a setup file on your computer without an online account.
- Use the command line or MCP to build and check packages.

## Demo

Try the **Sample Setup** from the [release page](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.13.0). It installs four text files. You can remove it in **Settings → Apps**.

## Screenshots

![AppWrap showing Basic and Expert mode over the setup editor](docs/screenshots/appwrap-1.13.0-first-launch.png)

AppWrap 1.13.0 on Windows, with the sample project open.

<details>
<summary>Installation</summary>

Choose **Setup** to install AppWrap for your Windows account. Choose **PortableApps** to install it to a folder of your choice, then run `AppWrapPortable.exe`.

### Release packages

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

</details>

<details>
<summary>Usage</summary>

Open a starter project. Add your app files, then select **Build installer**. Test the installer on a separate Windows system before you give it to users.

### Guided studio

The desktop studio starts with a **Basic / Expert** choice. In v1.13.0 the workspace is an original classic setup-compiler wizard: a classic menu bar (File/View/Tools/Help) and icon toolbar across the top, a numbered **Setup stages** list down the left — **Project → Files → Installation Options → Appearance → Welcome & Text Pages → Shortcuts → Uninstaller → Build & Test** (plus the inert PortableApps preview) — a large work area on the right, and a bottom strip with Back / Next / Cancel (a **Build installer** button replaces Next on Build & Test), the output dock, and the status bar. Basic mode is the recommended first-run path and gates later stages until the package definition passes validation; Expert mode replaces the wizard with an IDE-style workspace while the Basic path stays untouched.

Expert mode is a true IDE layout inside the same window: a package explorer with live metadata and the virtual filesystem preview on the left, a tabbed document area (Manifest, Build settings, Receipt) in the center, a Properties & Diagnostics inspector on the right, and an Output/Receipts console at the bottom. Panes are resizable with splitters (drag, or arrow keys with Shift for larger steps and Home/End for the limits), collapsible (Ctrl+B explorer, Ctrl+J console, Ctrl+Alt+B inspector), and the layout, splitters, and active tab persist locally. Ctrl+1/2/3 switches documents and Ctrl+Shift+B builds. The sidebar steps map onto the IDE (Package → Manifest, Configure → Build settings, Build → Receipt, Review → Diagnostics). Basic mode keeps the guided checklists (in the package page and the Files page) and never blocks Expert; both modes share the same validated package format and safeguards. In Basic mode, Files and Build stay locked until the package gate passes; in Expert mode, every page is always available but privileged build actions still require review.

1. Describe the app in everyday language or choose a starter template.
2. Select the app files folder **on the build machine** and choose **Include all files**. AppWrap generates editable package entries.
3. Choose the output `.exe` path and create or select a local signing key. Private keys are never embedded in the installer.
4. Review compatibility, planned changes, uninstall/rollback behavior, accessibility checks, and any warnings.
5. Build locally. The Rust compiler reports progress; the result includes the output folder, hashes, and a reproducible receipt.

The studio also provides an installer-screen preview, receipt comparison, grouped diagnostics, and an offline dry-run install rehearsal. Templates can be imported/exported as local versioned JSON. Complex TOML comments and multiline strings are best kept in Expert Code view; see the visual-editor limitations in [ROADMAP.md](ROADMAP.md). A true disposable-VM sandbox is also tracked there. The browser preview cannot invoke compiler commands; launch `AppWrap.exe` for real builds.

</details>

<details>
<summary>Configuration</summary>

Use **View → Layout** to select a layout. Use the [manifest reference](docs/MANIFEST.md) to find the settings for your app. Keep your private signing key on your computer.

### Safety model

- Every payload chunk is authenticated and every file hash is checked during extraction.
- The overlay signature binds the runtime-template hash, archive hash, and manifest hash.
- Paths are validated against traversal, absolute paths, drive/UNC paths, and unsupported destination tokens.
- Host mutations are journaled; failures restore the previous installation.
- Per-machine installation requires elevation. Elevated, PowerShell, service, firewall, and plugin actions require explicit approval.
- Plugins are opt-in, pinned by SHA-256, and isolated behind a versioned C ABI.
- Telemetry is local-only, off by default, and opt-in.

</details>

<details>
<summary>API / Commands</summary>

### Quick start (CLI)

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

### AI automation and MCP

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

</details>

## FAQ

**Q: Can the desktop editor make PortableApps installers?**  
A: Not in 1.13.0. The downloadable PortableApps package runs AppWrap itself. The editor builds standard setup files.

**Q: Where can I find the log?**  
A: In Studio Preferences, select **Open local run.log…**. The portable edition keeps the log in its `Data` folder.

<details>
<summary>Contributing</summary>

Before you make changes, read [verification status](docs/VERIFICATION.md) and the [security policy](docs/SECURITY.md).

### Documentation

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

### Workspace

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

### Build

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

## License

MIT. See [LICENSE](LICENSE) and [third-party notices](THIRD-PARTY-NOTICES.md).

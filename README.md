# AppWrap

Build Windows and PortableApps installers in one desktop workspace. Use the command line to automate Windows Setup builds.

**On this page:** [Start here](#start-here) · [Screenshots](#screenshots) · [Guide](#help-and-reference)

## Start here

[Download the latest verified AppWrap release](https://github.com/SeanShaffer88/AppWrap/releases/latest). Stable releases may still show the legacy workspace.

**First package:** Drop or choose the application folder, review the detected fields, select the package type and choose an output location. Expand **Advanced Options** for signing, PortableApps configuration, the manifest, or installation behavior. Test the resulting package before distributing it.

**Studio needs Microsoft Edge WebView2 Runtime.** If Studio cannot open, install or repair the runtime, then open AppWrap again. For an offline PC, get the x64 [Evergreen Standalone Installer](https://developer.microsoft.com/en-us/microsoft-edge/webview2/#download-section) on a PC with internet access. The AppWrap CLI and MCP server do not need WebView2.

## Screenshots

![AppWrap unified workspace on a synthetic application fixture](docs/screenshots/appwrap-unified-workspace.png)

The new workspace shown here is under qualification. Older released versions open the legacy authoring interface.

## Help and reference

<details>
<summary>Usage and troubleshooting</summary>

AppWrap is an offline-first Windows installer compiler and generated-installer runtime. Package authors write a declarative TOML or JSON manifest, review a virtual install preview, sign the payload with an Ed25519 key, and produce a self-contained `.exe`. No account, network service, .NET runtime, MSBuild, Inno Setup, NSIS, or PortableApps backend is required at install time.

> Build and release qualification is tracked in [verification](docs/VERIFICATION.md). The authoring redesign does not change the generated installer's runtime or its normal installation prompts.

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

The standard AppWrap release contains three assets. File names below show the format used for v1.15.0:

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

# AppWrap v1.3.1

Patch release focused on faster, more responsive GUI startup for both Installer
Studio and generated installers. The release still contains exactly two assets.

## Included

- `AppWrap-v1.3.1-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.3.1-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Fixed

- **Responsive Studio startup:** Rust compiler/environment detection and system appearance queries now run off the UI thread, so they cannot hold the Windows busy cursor during first paint.
- **Faster installer mode detection:** startup checks only the overlay trailer magic before creating the window; full payload authentication still occurs before installer data or branding is trusted.
- **Single-pass installer branding:** generated installers load the verified manifest, icon, and banner through one archive reader instead of rehashing and reopening the overlay for each asset.
- **Earlier first frame:** Studio defers optional appearance and initial validation work, and generated installers render their first step before optional branding completes.
- **Correct asset payloads:** Tauri asset responses now serialize `dataBase64` in the camelCase shape expected by the frontend, covering icons, banners, and license text.

## Engineering safeguards

- Overlay presence probing is explicitly non-authenticating; package loading continues to verify the runtime hash, archive hash, manifest hash, and embedded Ed25519 signature before use.
- Heavy startup commands use `tauri::async_runtime::spawn_blocking` rather than blocking the window message loop.
- The portable launcher, official PortableApps.com Installer 3.9.26 pin, compiled-banner hash check, and exactly-two-asset publication set are unchanged.

## Verification

- Linux and Windows Rust checks cover formatting, core/compiler/runtime/service/CLI tests, Clippy, MSVC release builds, CLI/MCP stdio, and portable-launcher lifecycle behavior.
- The tag-driven Windows release workflow rebuilds both assets, verifies the Setup overlay and payload, verifies the PAF structure and compiled custom banner, uploads only the two allowed files, appends SHA-256 hashes, and publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services, firewall integration, plugins, rollback, updates, and Authenticode still require qualification on real Windows 10/11 hosts. The Setup overlay uses Ed25519; the PAF remains unsigned.

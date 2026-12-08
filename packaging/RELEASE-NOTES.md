# AppWrap v1.2.0

Guided installer studio release.

## Included

- `AppWrap-v1.2.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.2.0-x64-Portable.zip` — PortableApps.com-format package; extract it and run `AppWrapPortable.exe`.

## Highlights

- Standard and Expert modes with a guided Package → Configure → Review → Build workflow.
- Plain-language package generation, four starter templates, local recursive file scanning, and editable TOML/JSON definitions.
- Pre-build compatibility forecast, signing and hardware-binding checks, install/uninstall/rollback plans, and clear blocking errors versus warnings.
- Interactive setup preview, local accessibility and credential checks, and an explicitly labeled dry-run install rehearsal.
- Compiler progress events, grouped actionable diagnostics, detailed logs, output-folder opening, reproducible receipts, receipt verification, and build comparison.
- Versioned local template import/export, responsive dark studio, supplied AppWrap icon, and expanded translations.
- Tauri window resized to a 760 × 560 minimum with responsive navigation and panels.

## Verification

- Browser integration checks passed for first-run success, Expert setting changes, failed-build recovery, preview, quality checks, dry-run sandbox, receipts, and compact layouts.
- Generated-installer navigation and controls remain available at compact widths.
- JavaScript syntax, HTML ID uniqueness, JSON parsing, and patch whitespace checks passed.
- The Windows release workflow builds with MSVC, verifies embedded frontend and Tauri capabilities, packages both assets, and verifies the installer overlay before publishing.

## Limits

The new Rust command/progress code was not compiled or executed in the local Linux sandbox; the tagged Windows workflow is the first MSVC build of this release. Native Windows installation, elevation, WebView2, services, firewall, plugins, rollback, updates, and Authenticode still require qualification on real Windows hosts. The Test sandbox is a dry-run rehearsal, not a disposable VM. The embedded Ed25519 overlay signature is separate from Authenticode. See `ROADMAP.md` and `docs/VERIFICATION.md` for the remaining qualification matrix.

# AppWrap v1.2.1

Patch release for the guided installer studio.

## Included

- `AppWrap-v1.2.1-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.2.1-x64-Portable.zip` — PortableApps.com-format package; extract it and run `AppWrapPortable.exe`.

## Fixes

- Corrected the Tauri IPC argument shape for package analysis and compilation. Both commands now receive their struct under `request`, matching the Rust command signatures.
- Native string errors are now displayed instead of appearing as a blank validation message.
- Review failures retain the actual diagnostic and route to the relevant setting when recognizable.
- Added regression coverage that rejects flattened IPC arguments and verifies string-error display.

## Verification

- Browser integration checks passed for first-run success, Expert changes, failed-build recovery, review-error display, preview, quality checks, dry-run sandbox, receipts, and compact layouts.
- Generated-installer navigation and controls remain available at compact widths.
- The Windows release workflow builds with MSVC, verifies embedded frontend and Tauri capabilities, packages both assets, and verifies the installer overlay before publishing.

## Limits

Native Windows installation, elevation, WebView2, services, firewall, plugins, rollback, updates, and Authenticode still require qualification on real Windows hosts. The Test sandbox is a dry-run rehearsal, not a disposable VM. The embedded Ed25519 overlay signature is separate from Authenticode. See `ROADMAP.md` and `docs/VERIFICATION.md` for the remaining qualification matrix.

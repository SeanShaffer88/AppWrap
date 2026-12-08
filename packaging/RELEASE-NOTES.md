# AppWrap v1.1.0

Rust/Tauri rewrite release.

## Included

- `AppWrap-v1.1.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.1.0-x64-Portable.zip` — PortableApps.com-format package; extract it and run `AppWrapPortable.exe`.

## Highlights

- Rust/Tauri rewrite with an offline manifest compiler and transactional generated-installer runtime.
- Signed `AWRAPKG1` overlays binding the runtime, archive, and manifest hashes.
- Windows integration, WebView2 preflight, plugin ABI, updates, delta, journaling, and rollback.
- Framework-free compiler studio and generated-installer UI embedded in the executable; no development server is required.
- PortableApps.com-format distribution with package-local preferences, telemetry, logs, temporary files, and WebView2 state.

## Verification

- Linux core and compiler tests pass (22 tests).
- Windows library tests, Clippy, and release build pass.
- Full Windows-GNU all-target check and optimized cross-build passed.
- Release installer overlay signature, archive, manifest, payload, and extraction verified.
- Portable package metadata, layout, and embedded checksums validated.

## Limits

This release was structurally verified and cross-built in a Linux sandbox. The
published binaries are built by the Windows release workflow, but they have not
been executed on Windows, signed with Authenticode, or qualified for elevation,
WebView2, shortcuts, services, firewall, rollback, or updates on real Windows
hosts. The embedded Ed25519 overlay signature is separate from Authenticode.

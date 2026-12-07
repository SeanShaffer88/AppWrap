# AppWrap v@VERSION@

Rust/Tauri rewrite release.

## Included

- `AppWrap-v@VERSION@-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v@VERSION@-x64-Portable.zip` — PortableApps.com-format package; extract it and run `AppWrapPortable.exe`.

## Highlights

- Offline manifest compiler and transactional generated-installer runtime.
- Signed `AWRAPKG1` overlays binding the runtime, archive, and manifest hashes.
- Windows integration, WebView2 preflight, plugin ABI, updates, delta, journaling, and rollback.
- Framework-free compiler studio and generated-installer UI.
- PortableApps.com-format distribution with package-local mutable state.

## Verification

- 22 platform-neutral tests passed.
- Full Windows-GNU all-target check and optimized cross-build passed.
- Release installer overlay signature, archive, manifest, payload, and extraction verified.
- Portable package metadata and layout validated.

## Limits

This release was cross-built and structurally verified in a Linux sandbox. It has
not been executed on Windows, linked with MSVC, signed with Authenticode, or
qualified for elevation, WebView2, shortcuts, services, firewall, rollback, or
updates on real Windows hosts. The embedded Ed25519 overlay signature is separate
from Authenticode.

# AppWrap v1.4.0

Minor release focused on install-time security hardening, supply-chain and
release-integrity controls, and interface polish. The release still contains
exactly two assets.

## Included

- `AppWrap-v1.4.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.4.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Added

- **Install policy layer** (`crates/runtime/src/policy.rs`): authorization is
  centralized into validated install receipts bound to app id and version, with
  per-user/per-machine scope resolution and signer pinning. Install, finish,
  update, and rollback all consume the same policy decisions.
- **End-to-end license enforcement**: the runtime refuses to install a package
  whose manifest requires license acceptance unless the user accepted in the UI
  or the caller passed `--accept-license`; acceptance is persisted in the
  receipt and carried forward into updates. The Studio UI surfaces acceptance
  through the canonical `licenseAccepted` field.
- **Release-integrity tooling**: dispatchable `verify-release.yml` workflow
  (exactly-two-assets, SHA-256, optional Authenticode) and
  `scripts/verify-release-assets.ps1`; secret-gated `sign-release.yml`
  Authenticode workflow for future signed releases; dispatchable
  `inspect-paf.yml` PAF inspection.
- **DPAPI-protected signing keys** on Windows for locally stored signing keys.
- **CI accessibility and contrast gates** (`scripts/test-ui-a11y.mjs`,
  `scripts/test-ui-contrast.mjs`) covering the UI.
- **Finish-action validation**: finish targets are validated at compile time
  (token-rooted roots only) and re-validated at execution; URLs are restricted
  to credential-free http(s). Install-root tokens (`{localappdata}`,
  `{programfiles}`, `{programdata}`, `{app.id}`, `{version}`) are expanded
  instead of creating literal folders.
- **LED dot-matrix progress bars**: the install hero, Studio build, and health
  dashboard progress bars share a new glowing dot-matrix fill with a sheen
  animation (disabled under `prefers-reduced-motion`) and forced-colors
  support.

## Changed

- Runtime hard limits: bounded process output with capped readers, process-tree
  termination on timeout (`System32` `taskkill /T /F`), ZIP extraction caps
  (entries/bytes/ratio), capped UI asset reads, and one cached verified archive
  reader per loaded package.
- Studio analysis commands run off the UI thread; helper executables resolve
  from the system directory; signing-key ACLs are restricted on Windows.
- All GitHub Actions are pinned to immutable commit SHAs.
- Atomic file writes are centralized (`journal::atomic_write_bytes`): a unique
  `create_new` temporary beside the destination, fsync before rename, and
  unlink on failure. The install journal, service atomic writes, and staged
  payload copies all use it; stranded temporary files are removed on failure
  and staging directories are deleted on rollback.

## Fixed

- License UI field is now the canonical `licenseAccepted` end to end.
- Assorted CI-stability fixes across format gates, the finish-target test
  fixtures, and the Tauri `app.state()` import in the Studio backend.
- Removed tracked .NET build output from the repository and ignored `bin/obj`.

## Engineering safeguards

- Overlay presence probing remains explicitly non-authenticating; package
  loading continues to verify the runtime hash, archive hash, manifest hash,
  and embedded Ed25519 signature before use.
- v1.3.0 and v1.3.1 release assets are immutable and remain unsigned; v1.4.0
  is likewise published **without** Authenticode (no certificate is
  available), and the Setup overlay uses Ed25519.
- The portable launcher, official PortableApps.com Installer 3.9.26 pin,
  compiled-banner hash check, and exactly-two-asset publication set are
  unchanged; all workflows pin actions to immutable commits.

## Verification

- Linux and Windows Rust checks cover formatting, core/compiler/runtime/service/
  CLI tests, Clippy, MSVC release builds, CLI/MCP stdio, the portable-launcher
  lifecycle, the a11y and contrast gates, and the packaging test suite.
- The tag-driven Windows release workflow rebuilds both assets, verifies the
  Setup overlay and payload, verifies the PAF structure and compiled custom
  banner, uploads only the two allowed files, appends SHA-256 hashes, and
  publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services,
  firewall integration, plugins, rollback, updates, and Authenticode still
  require qualification on real Windows 10/11 hosts.

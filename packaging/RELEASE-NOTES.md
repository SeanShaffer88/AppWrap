# AppWrap v1.8.0

Minor release: the installer pipeline gains a **dry-run execution mode** — a
single side-effect boundary with a simulated executor that records a
structured trace instead of touching the host — and the studio gains a
**workspace layout gallery** offered at launch after the first-run mode
choice (and from Preferences). The v1.7.0 design language and the `AppWrapPortable/`
install-folder fix ship unchanged. The release still contains exactly two
assets.

## Included

- `AppWrap-v1.8.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.8.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Added

- **Dry-run execution mode.** One `ExecutionMode` configuration selects Live
  or `DryRun { label, record_trace }`; every host-touching operation
  (filesystem writes, archive extraction, registry mutation, shortcuts,
  markers, rollback, updates, finish actions) flows through a single
  `InstallerExecutor` side-effect boundary. `SystemExecutor` performs real
  I/O; `DryRunExecutor` validates in memory and appends a structured
  `PlannedAction` (op, target, step) to a trace while returning simulated
  success. Install, uninstall, update, self-update, rollback and finish
  CLIs accept `--dry-run` (alias `--simulate`); the Studio UI walks every
  page, validation rule, toggle and progress transition exactly as in a
  live run. The completion summary reports `isDryRun` and the planned
  actions behind a "Simulation Mode — No Host Changes" banner. See
  docs/DRY-RUN.md.
- **Launch workspace layout gallery.** After the first-run Basic/Expert
  choice — and anytime via Preferences → "Workspace layout…" — pick how
  Installer Studio looks: **Studio** (default), **Wide Canvas** (collapsed
  icon rail, full-width canvas), **Two-Pane Split** (rail with form left and
  live preview pinned right), or **Focus Mode** (no nav rail, centered
  column). Selection previews the layout live behind the panel; Cancel
  reverts; Apply persists per computer. Every layout is pure CSS over the
  same DOM — the wizard logic never branches on layout.

## Changed

- **Expert inspector density.** Diagnostics issue cards reflow for the
  narrow rail without collapsing to one word per line, and the green
  validation banner no longer overclaims ("Ready to build") — it scopes
  itself to what the structure checks prove.
- **CI diagnostics.** Windows Library-tests failures now emit whole rustc
  diagnostic blocks as workflow annotations instead of keyword-greps.

## Fixed

- **CLI dry-run summary logging.** The `InstallEvent::Complete` logger arm
  passed a bare `String` where `&str` was expected (E0308); the summary
  message is now passed by reference.
- **Dry-run executor compile fixes.** `ItemSimulated` targets use
  `to_string_lossy()` instead of `Display` on paths; the plugin-runner no
  longer returns `Result` into an `Ok(())` tail; planned-path display is
  lossy-safe.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the
  tag-guarded release workflow rebuilds both assets, verifies the Setup
  overlay and PAF structure/banner, uploads only the two allowed files, and
  appends SHA-256 hashes to these notes at publish time.
- ZIP extraction remains on `zip` 9.0.5 (deflate only) with
  `enclosed_name()` + `safe_join` and the v1.6.0 caps (4096 entries,
  256 MiB per file, 2 GiB total, 1000:1 ratio).
- v1.3.0, v1.3.1, v1.4.0, v1.5.0, v1.6.0 and v1.7.0 release assets are
  immutable and remain unsigned; v1.8.0 is likewise published **without**
  Authenticode (no certificate is available), and the Setup overlay uses
  Ed25519.
- Exactly-two-asset publication set and the official PortableApps.com
  Installer pin are unchanged.

## Verification

- The dry-run executor is covered by new unit tests (structured
  `PlannedAction` trace, simulated success, side-effect-free cancellation
  and rollback paths) in addition to the suites below.
- Basic wizard and Expert IDE remain covered by dedicated linkedom harnesses
  running the real UI sources, plus the a11y and WCAG AA contrast gates for
  all four themes (they pass on this change), in addition to the
  Linux/Windows Rust suites, CLI/MCP stdio tests, portable launcher
  lifecycle, and packaging tests (repointed at `release-v1.8.0.yml`).
- The tag-driven Windows release workflow rebuilds both assets, verifies the
  Setup overlay and payload, verifies the PAF structure and compiled custom
  banner, uploads only the two allowed files, appends SHA-256 hashes, and
  publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services,
  firewall integration, plugins, rollback, updates, and Authenticode still
  require qualification on real Windows 10/11 hosts.

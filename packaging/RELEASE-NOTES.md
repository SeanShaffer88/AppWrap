# AppWrap v1.9.0

UI patch release: fixes from the v1.8.0 launch-layout work and a header
Layout button that reopens the workspace layout chooser at any time. The
release still contains exactly two assets.

## Included

- `AppWrap-v1.9.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.9.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Added

- **Header Layout button.** A columns-icon button in the header (between the
  save status and the Basic/Expert toggle) reopens the workspace layout
  chooser at any time after the initial choice — previously only reachable
  via the first-run flow or Preferences → "Workspace layout…". The label
  collapses to icon-only under 900px; both entries open the same chooser
  (live preview, Cancel reverts, Apply persists per computer).

## Fixed

- **Focus Mode scrollbar.** `#main-content` stays the full-width scroll
  container and centers the view inside it — the scrollbar no longer floats
  mid-window with dead bands on both sides. The Expert IDE keeps its
  edge-to-edge layout.
- **Layout gallery hit targets.** The radio inputs are 17px with a pointer
  cursor (they were ~13px and hard to hit).

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the
  tag-guarded release workflow rebuilds both assets, verifies the Setup
  overlay and PAF structure/banner, uploads only the two allowed files, and
  appends SHA-256 hashes to these notes at publish time.
- ZIP extraction remains on `zip` 9.0.5 (deflate only) with
  `enclosed_name()` + `safe_join` and the v1.6.0 caps (4096 entries,
  256 MiB per file, 2 GiB total, 1000:1 ratio).
- v1.3.0, v1.3.1, v1.4.0, v1.5.0, v1.6.0, v1.7.0 and v1.8.0 release assets
  are immutable and remain unsigned; v1.9.0 is likewise published **without**
  Authenticode (no certificate is available), and the Setup overlay uses
  Ed25519.
- Exactly-two-asset publication set and the official PortableApps.com
  Installer pin are unchanged.

## Verification

- a11y and WCAG AA contrast gates pass on this change (all four themes);
  the header Layout button and Focus Mode rules are static CSS/HTML over
  the existing DOM with no wizard-logic changes.
- Basic wizard and Expert IDE remain covered by dedicated linkedom harnesses
  running the real UI sources, plus the Linux/Windows Rust suites, CLI/MCP
  stdio tests, portable launcher lifecycle, and packaging tests (repointed
  at `release-v1.9.0.yml`).
- The tag-driven Windows release workflow rebuilds both assets, verifies the
  Setup overlay and payload, verifies the PAF structure and compiled custom
  banner, uploads only the two allowed files, appends SHA-256 hashes, and
  publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services,
  firewall integration, plugins, rollback, updates, and Authenticode still
  require qualification on real Windows 10/11 hosts.

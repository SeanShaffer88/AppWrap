# AppWrap v1.6.0

Minor release focused on the desktop studio's authoring experience: a
readability and honesty overhaul of the v1.5.0 Basic wizard, Expert IDE,
first-run chooser, and Preferences. The release still contains exactly two
assets.

## Included

- `AppWrap-v1.6.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.6.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Changed

- **Larger, more readable type everywhere.** The studio's base size went
  from 14px to 15px with looser line-height, and all 86 sub-`.8rem` font-size
  declarations were raised proportionally — the smallest text (badges, pills,
  previews) is now ~11.7px instead of ~8.7px, help text ~12.3px, field
  labels and panel headings ~13.7px, and mono editors/logs/tree are 12–13.5px.
  Radio-group labels, diagnostics, and the Preferences panel all scale with
  the new tokens; the effective text floor is ~11.7px.
- **Larger touch targets.** Small buttons 32px → 36px, the header build
  button 38px → 40px, icon buttons 34px → 36px, and small checkboxes keep
  their hit areas with bigger type. The Expert IDE workspace got extra
  padding to keep panels uncrowded at the larger sizes.
- **Honest build states.** The header primary action now reads
  "Build installer"/"Review & build" until a build receipt exists and
  "Build again" only after a completed build; clicking it at the Basic
  build step triggers the build directly. A green validation banner no
  longer claims "Ready to build" — it scopes itself to what the structure
  checks prove ("Package definition is valid … files and signing are
  verified against this machine before the build starts"), so it no longer
  contradicts machine-level diagnostics errors.
- **Denser-but-richer empty states.** The Receipt panel's "Your installer
  will appear here" placeholder is now a compact dashed callout listing what
  the build produces (installer path/size/time, SHA-256 & signed receipt,
  copy/open actions) instead of a large dead area.
- **Plain Windows paths.** Rust dialogs return verbatim paths
  (`\\?\E:\…`); the Source folder, Output, Signing-key fields and the
  default-key placeholder now render them as plain paths for drive and UNC
  forms (paths over 240 characters stay verbatim).
- **Pluralized counts** ("1 file", "2 folders", "N components/actions/
  prerequisites") across the validation summary, virtual filesystem, scan
  toasts, review/compatibility payload rows, the installer screens, and the
  receipt detail ("1 file hashed").

## Fixed

- The header build label could read "Build again" while the Output console
  still said no build had run in this session.
- Validation-banner wording contradicted the Diagnostics list when the
  package definition parsed but machine-level checks (source folder, signing
  key) failed.

## Engineering safeguards

- ZIP extraction now depends on `zip` 9.0.5 (deflate only), replacing
  2.6.1; `extract_zip` remains capped (4096 entries, 256 MiB per file,
  2 GiB total, 1000:1 ratio) with `enclosed_name()` + `safe_join`.
- All GitHub Actions remain pinned to immutable commit SHAs; the
  tag-guarded release workflow rebuilds both assets, verifies the Setup
  overlay and PAF structure/banner, uploads only the two allowed files, and
  appends SHA-256 hashes to these notes at publish time.
- v1.3.0, v1.3.1, v1.4.0 and v1.5.0 release assets are immutable and
  remain unsigned; v1.6.0 is likewise published **without** Authenticode
  (no certificate is available), and the Setup overlay uses Ed25519.
- Exactly-two-asset publication set and the official PortableApps.com
  Installer pin are unchanged.

## Verification

- Basic wizard and Expert IDE remain covered by dedicated linkedom harnesses
  running the real UI sources (checklist gating, panel relocation round-trip,
  diagnostics rendering, splitter persistence, build gating, mode switch),
  plus the a11y and WCAG AA contrast gates for all four themes (they pass on
  this change), in addition to the Linux/Windows Rust suites, CLI/MCP stdio
  tests, portable launcher lifecycle, and packaging tests.
- The tag-driven Windows release workflow rebuilds both assets, verifies the
  Setup overlay and payload, verifies the PAF structure and compiled custom
  banner, uploads only the two allowed files, appends SHA-256 hashes, and
  publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services,
  firewall integration, plugins, rollback, updates, and Authenticode still
  require qualification on real Windows 10/11 hosts.

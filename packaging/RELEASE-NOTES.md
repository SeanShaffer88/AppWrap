# AppWrap v1.7.0

Minor release: the desktop studio is restyled to a darker, deeper-navy
enterprise design language, and the portable package now installs into
`AppWrapPortable/` by default. The v1.6.0 readability overhaul ships
unchanged. The release still contains exactly two assets.

## Included

- `AppWrap-v1.7.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.7.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Changed

- **Studio design language.** The Slate (default) theme deepens toward a
  polished dark enterprise palette: near-black navy page (`#0a1120`), panels
  at `#101a2e` with hairline borders and an inset top highlight, and sunken
  input wells. All four themes adapt through the same tokens (contrast gate
  re-verified; the tightest pair, accent on surface, is 4.72:1).
- **Primary buttons** are now a token-derived vertical gradient with a soft
  colored glow and a lit top edge; hover brightens both. Secondary buttons
  keep the flat, quiet treatment.
- **Sidebar.** A new `WORKFLOW` section label precedes the steps; the footer
  is now an identity card — app icon, "AppWrap Studio", an "Offline ·
  Windows x64" status line with the green status dot, a divider, and the
  existing Preferences disclosure. The active navigation item is a solid
  raised pill with a 2px accent inset bar.
- **Validation banners and wizard checklists** use filled-disc status checks
  (adaptive glyph color per theme) instead of outlined rings.
- **Diagnostics issue cards** in the Expert inspector reflow for the narrow
  rail: the body no longer collapses to one word per line — the button sits
  on its own row below the text.
- **Layout polish.** The virtual-filesystem summary ("n files · m folders")
  stays on one line in the Expert explorer; panel headings wrap gracefully
  instead of squeezing side content.

## Fixed

- **Portable install folder.** The PortableApps.com package installed into
  `AppWrapPortable-SeanShaffer88/` because of the AppID. The AppID is now
  `AppWrapPortable`, so fresh installs land in `AppWrapPortable/`, matching
  the launcher layout, Start entry, and docs. Existing installs made with
  the old AppID are not migrated and will sit side-by-side.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the
  tag-guarded release workflow rebuilds both assets, verifies the Setup
  overlay and PAF structure/banner, uploads only the two allowed files, and
  appends SHA-256 hashes to these notes at publish time.
- v1.3.0, v1.3.1, v1.4.0, v1.5.0 and v1.6.0 release assets are immutable
  and remain unsigned; v1.7.0 is likewise published **without** Authenticode
  (no certificate is available), and the Setup overlay uses Ed25519.
- Exactly-two-asset publication set and the official PortableApps.com
  Installer pin are unchanged.

## Verification

- Basic wizard and Expert IDE remain covered by dedicated linkedom harnesses
  running the real UI sources, plus the a11y and WCAG AA contrast gates for
  all four themes (they pass on this change), in addition to the
  Linux/Windows Rust suites, CLI/MCP stdio tests, portable launcher
  lifecycle, and packaging tests.
- The tag-driven Windows release workflow rebuilds both assets, verifies the
  Setup overlay and payload, verifies the PAF structure and compiled custom
  banner, uploads only the two allowed files, appends SHA-256 hashes, and
  publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services,
  firewall integration, plugins, rollback, updates, and Authenticode still
  require qualification on real Windows 10/11 hosts.

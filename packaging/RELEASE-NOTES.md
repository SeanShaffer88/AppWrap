# AppWrap v1.5.0

Minor release focused on the desktop studio's authoring experience: a guided
path for first-time package authors and a docked IDE for experts. Both paths
share the same validated package format, Rust compiler, and review safeguards.
The release still contains exactly two assets.

## Included

- `AppWrap-v1.5.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.5.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.

## Added

- **Basic-mode guided wizard**: plain-language steps with per-step checklists,
  a live "n of m" counter, and hard gating — Continue stays disabled and
  later steps stay locked until the required items pass. A first-run chooser
  explains the two working modes.
- **Basic/Expert switch**: a header toggle (persisted) flips the studio
  between the guided wizard and Expert at any time. Both modes run locally;
  neither requires an account or a network service.
- **Maximized window**: the studio starts maximized on first launch.
- **Expert IDE workspace** (Phase 1): docked layout inside the Expert view —
  - left: package explorer with live metadata (name, version, publisher,
    format, source, output, signing state) and the virtual filesystem preview;
  - center: tabbed documents — Manifest (visual/TOML), Build settings (Files,
    output & signing), Receipt (result card + reproducible receipt);
  - right: Properties & Diagnostics inspector — installer preview, diagnostics
    from `analyze_package` with an errors/warnings count pill, build summary,
    and local recommendations;
  - bottom: Output/Receipts console — mirrored build log with an All/Errors
    filter, stage line, clear button, and a receipts history view.
  - Panes resize via pointer or keyboard splitters (Shift for larger steps,
    Home/End for the limits) and collapse via Ctrl+B (explorer), Ctrl+J
    (console), Ctrl+Alt+B (inspector). Ctrl+1/2/3 switch documents (arrow
    keys supported), Ctrl+Shift+B builds. Layout, splitter sizes, collapsed
    state, and the active tab persist locally.
- **Build safeguards in the IDE**: diagnostics block the build until
  `analyze_package` reports no errors; "Go to setting" jumps to the Manifest
  or Build settings document and focuses the offending field; a clean Expert
  build auto-activates the Receipt document and lists the fresh receipt in
  the console Receipts view.
- **Sidebar mapping in Expert mode**: Package → Manifest, Configure → Build
  settings, Build → Receipt, Review → Diagnostics flash — the wizard chrome
  stays consistent with the IDE.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the
  tag-guarded release workflow rebuilds both assets, verifies the Setup
  overlay and PAF structure/banner, uploads only the two allowed files, and
  appends SHA-256 hashes to these notes at publish time.
- v1.3.0 and v1.3.1 release assets are immutable and remain unsigned; v1.4.0
  and v1.5.0 are likewise published **without** Authenticode (no certificate
  is available), and the Setup overlay uses Ed25519.
- Exactly-two-asset publication set and the official PortableApps.com
  Installer pin are unchanged.

## Verification

- Basic wizard and Expert IDE are covered by dedicated linkedom harnesses
  running the real UI sources (checklist gating, panel relocation round-trip,
  diagnostics rendering, splitter persistence, build gating, mode switch) in
  addition to the Linux/Windows Rust suites, CLI/MCP stdio tests, portable
  launcher lifecycle, a11y/contrast gates, and packaging tests.
- The tag-driven Windows release workflow rebuilds both assets, verifies the
  Setup overlay and payload, verifies the PAF structure and compiled custom
  banner, uploads only the two allowed files, appends SHA-256 hashes, and
  publishes the release.
- Interactive PAF installation/upgrade, WebView2 GUI behavior, services,
  firewall integration, plugins, rollback, updates, and Authenticode still
  require qualification on real Windows 10/11 hosts.

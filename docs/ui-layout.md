# Studio layout verification

## Current workspace

Choose Basic or Expert from View. Basic keeps the stage position and next action beside the wizard controls. Expert shares the project and validation state. Its pipeline opens the editors and checks shown on the nodes. The installer preview is simulated. Timeline bars show stage order, with actual stage events and output reported separately.

At **760 × 560** and **820 × 600** CSS pixels, the explorer and inspector open over the Expert editor from the bottom controls. The inspector docks above 940 pixels wide and the explorer above 1120 pixels. In wide windows, the timeline sits below the explorer and document area, next to the console. Toggle both bottom panels with Ctrl+J for extra editing space.

The verification notes below describe earlier versions. They do not establish runtime results for the current workspace.

## The Classic Desktop wizard (v1.13.0)

In v1.13.0 the studio was reorganized again (branch `arena/325b62c6-appwrap`), this time as an
**original classic Windows desktop setup-compiler application**: a 30px frameless
caption bar (AppWrap logo, title, project, window controls), a flat classic menu bar
(File/View/Tools/Help) and compact toolbar (New/Open/Save, Preview/Test, Build, Help)
across the top; a left "Setup stages" navigation listing nine numbered stages
(Project, Files, Installation Options, Appearance, Welcome & Text Pages, Shortcuts,
Uninstaller, Build & Test, plus the inert PortableApps preview) with per-stage
one-line descriptions; a larger white-on-gray work area on the right; and a bottom
strip made of the wizard footer (stage position, Back / Next / Cancel — Next becomes
"Build installer" on the Build & Test stage), the output dock (Setup / PAF / Both,
PAF and Both disabled), and the recessed status bar. Basic-mode locking is unchanged,
now driving the footer as well as the stage list.

The former "Wizard Texts" page split into **Project** (package definition, starter
templates; Welcome preview moved out) and **Welcome & Text Pages** (welcome preview,
page list/usage notes, License editor). The Files-page Shortcuts sub-tab was replaced
by a read-only **Shortcuts** stage that lists the `[[install.shortcuts]]` entries
actually parsed from the definition. The single built-in look is **Classic Desktop**
(`data-theme="classic"`): neutral grays, white group panels, crisp 1px borders,
`#0067b8` accent (5.78:1 on white), `#107c10` success, system typography, 2–3px radii.
No third-party artwork, icons, or branding; nothing recreates another vendor's setup
compiler look.

Verified on the branch (static only): `node --check`, a11y gate, AA contrast gate
re-baselined on the Classic Desktop tokens, JSDOM smoke (~60 assertions), and the
Tauri-stubbed tree-check harness (20/20). **Not verified:** any real Chromium/WebView2
rendering pass — the 760 × 560 zero-overflow evidence recorded below remains
pre-rework in both directions; menu/keyboard/gating behavior is exercised only through
JSDOM dispatch; no Windows pixel verification exists for the caption bar, menu bar,
stage list, or footer. Treat every visual claim here as structural, not rendered.

## The AppWrap Dark redesign (this release)

The workspace was rebuilt as an original, bespoke dark interface (**AppWrap
Dark**): frameless window chrome (AppWrap cube logo, wordmark, project name,
minimize/maximize/close), a flat toolbar (New, Open, Save, Preview, Test)
with a "More actions" overflow menu, a text tab strip (Files, Wizard Texts,
Appearance, Options, Uninstaller, PortableApps, Build) with an amber active
indicator, a Files page with a live source tree and a File options panel,
and a full-width output dock (Setup / PAF / Both — PAF and Both disabled —
plus an amber "Build installer" action). The PortableApps tab is a labeled,
inert preview of the planned PortableApps Builder. It uses no third-party
artwork, icons, or branding; the supplied mockup screens served as visual
references only.

Verification performed on this branch:

- `node --check ui/studio.js ui/app.js` — pass.
- `node scripts/test-ui-a11y.mjs` — pass.
- `node scripts/test-ui-contrast.mjs` — pass, re-baselined on the AppWrap
  Dark token block (text/muted on `--bg`, `--panel`, `--panel-2`,
  `--sunken`; amber `#e8a33d` family; teal `#3ecfba`; selected-row text;
  forced-colors block retained).
- A `forced-colors: active` (Windows high contrast) block is present in the
  stylesheet.
- A JSDOM smoke run exercised the real `index.html` + `studio.js` + `app.js`:
  default tab is Wizard Texts; Build and Files lock in Basic mode until the
  package gate passes; the overflow menu opens/closes/escapes correctly;
  Preferences and About open, trap focus, and close by button and Escape;
  the first-run wizard runs to completion and opens the layout picker;
  wizard-page usage text follows the selected page; the Files sub-tabs
  (General/Shortcuts/Run) switch; File options controls are disabled with no
  selection and the "File found." indicator stays hidden; the PortableApps
  page activates with its fields disabled; the output dock shows Setup
  selected and PAF/Both disabled. No script errors occurred.

**Not yet re-verified for this redesign:** a headless-Chromium pass against
`scripts/dev-server.mjs` at 760 × 560 and at the wider sizes listed below
(no Chromium is available in the current Linux sandbox — missing system
libraries, and the Playwright CDN/Electron mirrors are unreachable from this
network). The 760 × 560 zero-overflow evidence below was recorded for the
pre-redesign chrome and must be re-measured before relying on it; the
same applies to the generated-installer view, which kept its structure but
not its stylesheet coverage, re-verified only via JSDOM.

## Native reference viewport and compact window contract

- Tauri configured startup size: **820 × 600**; actual startup may be fitted to the monitor.
- Studio reference inner size: **760 × 560**. The compact runtime may
  relax its minimum to 430 × 330 logical pixels to fit the monitor.
- Tauri configuration uses logical pixels. Windows/WebView2 converts these to
  physical pixels using the display scale factor, so the same content area is
  targeted at 100%, 125%, 150%, and 175% native Windows scaling. These
  are required native qualification points, not a claim of prior results.
  200% native scaling is optional and never a release blocker. Keep existing
  simulated 200% browser tests: they are separate evidence.
- Before attempting the 760 x 560 reference, verify the monitor work area
  contains the physical client (760 x 560, 950 x 700, 1140 x 840, or
  1330 x 980 respectively) plus the measured native frame. The taskbar
  is outside the usable work area. If unsupported, record that point as
  unverified; do not substitute browser zoom or claim a layout failure.
- The interface uses CSS Grid, `minmax(0, …)`, `clamp()`, `rem`/relative sizing,
  and width-based reflow. There are no JavaScript-driven pixel sizes.
- At widths below 760 CSS pixels (for example, when the browser is zoomed to
  200%), the menu bar, toolbar, and tab bar stay reachable (horizontal
  scroll/reflow) and the panels stack; the main area scrolls. Zooming
  therefore does not clip the layout.

## Pre-redesign browser evidence (superseded, recorded for history)

The pre-redesign compact layout was measured at 760 × 560 and checked with
headless Chromium through Playwright (the test doubles replaced only the
Tauri IPC bridge; the real UI, stylesheet, manifest example, and frontend
logic were loaded from `scripts/dev-server.mjs`). Verified viewport sizes:
1440 × 900 and 1280 × 800 (two-column studio), 1120 × 720 through 820 × 600
(stacked panels), 760 × 560 (measured minimum), and 720/640/600 × 560
(zoom-equivalent narrow). At every tested size the document, header,
sidebar, main content, and panels had zero horizontal overflow, and all
package, signing, validation, preview, filesystem, recommendation,
Preferences, and installer controls were present and could be scrolled into
view; TOML↔visual sync worked; invalid TOML produced a visible validation
state; theme selection, navigation, output copying, and live preview worked;
the generated-installer view kept all seven steps at 640 × 560; no browser
page errors occurred.

## Guided-flow verification

The Standard/Expert studio was tested through the complete first-run path (pre-redesign chrome; re-run pending) at
760 × 560 and at 640 × 560 / 600 × 560 zoom-equivalent widths:

- First-run mode selection has no horizontal overflow and Standard is selected
  by default.
- A desktop template can be loaded, a local payload folder scanned, all files
  included, an output selected, and a signing key created.
- Review reports readiness and exposes compatibility, install/recovery plans,
  safety/accessibility checks, setup preview, dry-run sandbox, and receipt diff.
- A successful mocked build receives real-shaped progress events, completes all
  five phases, opens the output folder, and verifies the receipt hash.
- An Expert version change synchronizes between TOML and the visual form.
- A failed compiler call produces a grouped signing diagnostic, preserves the
  raw log, and focuses the relevant setting.
- The generated-installer view does not show the studio first-run prompt; all
  seven steps and install controls remain available without horizontal overflow.

These browser tests mock only the Tauri IPC bridge. Native Rust compilation and
Windows execution still require the release build environment; see
[ROADMAP.md](../ROADMAP.md) for the remaining disposable-VM and Windows
qualification work.

## Earlier Expert IDE verification (linkedom, no browser)

The Expert mode shell was verified with a linkedom harness that runs the real
`ui/studio.js` and `ui/app.js` against the real `index.html`:

- Entering Expert relocates the live panels (Manifest definition, Files /
  output & signing, build result and receipt, virtual filesystem, installer
  preview, build summary, recommendations) into the docked IDE panes;
  returning to Standard restores every panel to its original wizard position,
  including build-result-before-receipt ordering.
- Package explorer rows track the form; diagnostics dock renders
  `analyze_package` issues with an errors/warnings count pill; build logs are
  mirrored into the Output console with an All/Errors filter.
- Tabs (Manifest / Build settings / Receipt) activate by click, Ctrl+1/2/3,
  or arrow keys; in Expert mode the workflow steps map onto the same IDE
  tabs (Manifest, Build settings, Receipt/Diagnostics) as the
  `View`/`Go`-equivalent command surface.
- Splitters resize by pointer drag and by keyboard (Arrows, Shift for larger
  steps, Home/End to clamp), collapse via Ctrl+B / Ctrl+J / Ctrl+Alt+B, and
  the layout, splitters, collapsed state, and active tab persist across
  restarts via localStorage.
- A blocked build never reaches the compiler; a clean Expert build runs
  `compile_package`, renders the result card and receipt in the Receipt tab,
  auto-activates it, and lists the fresh receipt in the console Receipts view.
- Standard mode behavior is unchanged: all prior guided-wizard assertions
  still pass after the round-trip.

Visual layout at 1440×900 and compact widths still needs a human pass in the
desktop app; the playwright/Chromium suites could not run in the current
Linux sandbox (missing system libraries, and the browser-download mirrors
are unreachable from this network), so no screenshots are attached for the
classic-chrome redesign either.

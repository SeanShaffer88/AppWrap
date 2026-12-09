# Studio layout verification

The redesign uses a 100%-zoom reference viewport of **760 × 560 CSS pixels**.
This is deliberately a compact viewport: the page heading, header, navigation,
package definition, build preview, filesystem, and recommendations all remain
usable by scrolling instead of requiring a large desktop window.

## Minimum window contract

- Tauri startup size: **760 × 560**.
- Tauri minimum inner size: **760 × 560**.
- Tauri configuration uses logical pixels. Windows/WebView2 converts these to
  physical pixels using the display scale factor, so the same content area is
  retained at 100%, 125%, 150%, and 200% scaling. The native title bar is outside
  the measured content area.
- The interface uses CSS Grid, `minmax(0, …)`, `clamp()`, `rem`/relative sizing,
  and width-based reflow. There are no JavaScript-driven pixel sizes.
- At widths below 760 CSS pixels (for example, when the browser is zoomed to
  200%), the sidebar becomes a drawer, the panels stack, and the main area
  scrolls. Zooming therefore does not clip the layout.

## Browser verification

The measured compact layout uses a 105.2 CSS-pixel header (including its wrapped
action row), a 722 CSS-pixel package panel at the 760-pixel viewport, and
relative vertical gaps. It intentionally scrolls vertically rather than forcing
a nearly 2,100-pixel-tall window. Advanced settings remain in a disclosure and
the sidebar becomes a full-height drawer, so those controls do not create a
second, larger minimum window size.

The layout and behavior were checked with headless Chromium through Playwright.
The test doubles replaced only the Tauri IPC bridge; the real UI, stylesheet,
manifest example, and frontend logic were loaded from `scripts/dev-server.mjs`.

Verified viewport sizes:

- 1440 × 900 and 1280 × 800: two-column studio.
- 1120 × 720, 1024 × 768, 960 × 640, 900 × 600, and 820 × 600: stacked panels.
- 760 × 560: measured minimum, collapsed navigation drawer.
- 720 × 560, 640 × 560, and 600 × 560: zoom-equivalent narrow layout.

At every tested size:

- The document, header, sidebar, main content, and panels had zero horizontal
  overflow across all eleven sizes.
- Package name/version, description, publisher, advanced options, source/output
  paths, signing key, key ID, hardware ID, overwrite, validation, preview,
  filesystem, recommendations, Preferences, and installer controls were
  present and could be scrolled into view.
- Visual edits synchronized to TOML without deleting component or file tables.
- TOML edits synchronized back to the visual fields.
- Invalid TOML produced a visible validation state.
- Theme selection, navigation, output copying, and live preview worked.
- The generated-installer view kept all seven steps and its controls at
  640 × 560, with no horizontal overflow.
- No browser page errors occurred.

## Guided-flow verification

The Standard/Expert studio was tested through the complete first-run path at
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

## Expert IDE verification (linkedom, no browser)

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
  or arrow keys; sidebar steps map onto the same tabs (Package → Manifest,
  Configure → Build settings, Build → Receipt, Review → Diagnostics flash).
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
Linux sandbox (missing system libraries), so no screenshots are attached.

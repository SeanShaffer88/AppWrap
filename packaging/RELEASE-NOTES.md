# AppWrap v1.13.0

Design release: the desktop studio is reorganized once more — this time as an
**original, classic Windows desktop setup-compiler application** — while sharing
the same compiler/runtime, package format, and offline guarantees as before.
No third-party artwork, icons, or branding is used; the design is original to
AppWrap.

## Included

- `AppWrap-v1.13.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.13.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.
- `AppWrap-v1.13.0-x64-Sample-Setup.exe` — inert demonstration of the generated installer UI (welcome, MIT license page with required acceptance, optional + required components, install location, progress, finish page with "Open the install folder" and project-link actions). It installs four small text files under `{localappdata}\Programs\AppWrap Sample` and nothing else; uninstall from Settings > Apps or `AppWrap.exe --cli uninstall --app-id appwrap-sample`.

## Changed

- **Classic Desktop wizard.** The studio now opens with a classic shell: a 30px frameless caption bar (AppWrap cube logo, "AppWrap Install Creator" + project name, minimize / maximize-restore / close), a classic menu bar — **File** (New Ctrl+N, Open… Ctrl+O, Save, Exit), **View** (Basic / Expert mode, Workspace layout…), **Tools** (Run checks, Test rehearsal, Safety & accessibility checks, Open local run.log…), **Help** (Preferences…, About…) — and a compact icon toolbar (New, Open, Save, Preview, Test, Build, Help). F7 builds. All menu entries route through the same gated actions as before.
- **Setup stages.** The left side of the workspace is a numbered stage list: **1 Project · 2 Files · 3 Installation Options · 4 Appearance · 5 Welcome & Text Pages · 6 Shortcuts · 7 Uninstaller · 8 Build & Test · 9 PortableApps** (the inert PortableApps preview, unchanged). Basic-mode locking is preserved (Files and Build & Test stay locked until the gate checks pass).
- **Work area per stage.** The former "Wizard Texts" page splits into **Project** (package definition, starter templates) and **Welcome & Text Pages** (welcome-page preview, page list and usage notes, the license editor). The Files-page Shortcuts sub-tab is replaced by a read-only **Shortcuts** stage listing the `[[install.shortcuts]]` entries actually parsed live from the definition (name, location, target, arguments, default_enabled), plus a reference of the default locations.
- **Bottom strip.** A wizard footer shows "Stage N of 9 — <stage>" with **Back / Next / Cancel** (Next becomes **Build installer** on Build & Test; Cancel exits), above the output dock (Setup / PAF / Both; PAF and Both disabled; amber Build action) and the recessed status bar (Ready · Offline · Windows x64).
- **Classic Desktop built-in look.** Neutral grays, white group panels, 1px crisp borders, `#0067b8` accent (AA-checked on white and panel surfaces), `#107c10` success, Segoe UI / Tahoma system typography, 2–3px radii; panels carry a group-box header rule, chrome bands open with an etched top highlight, and the stage list and file tree use soft Explorer-style selection with an inset accent edge. Stored legacy theme values still open the studio; theme JSON/CSS loaders remain; `forced-colors` is honored.
- **Layout-critical fixes.** Added the missing base layer (`box-sizing`, zeroed html/body margins, 12px system font, `#main-content` flex fill) — the window now fills its bounds; repaired the wizard footer placement inside the work area and balanced the document structure; styled the `.build-phases li.active/.complete`, `.ide-splitter.dragging`, `.validation-banner.invalid` and `.tree-size` hooks the code always toggled.
- **Accessibility and keyboard hardening.** Focus-trapping dialogs and Escape handling are retained; the AA gate was re-baselined on the Classic Desktop tokens (16 pairs, including the new `--stage-active-*` tokens); the static a11y gate and the JSDOM smoke harness were updated for the new shell (Project default launch, stage footer, footer Next gating, File menu, Shortcuts stage).
- Unchanged on purpose: Rust/Tauri/CLI/MCP behavior, the manifest schema, the build pipeline, signing, receipts, the installer payload, layout persistence, the first-run wizard, Basic/Expert gating semantics, the inert PortableApps preview, and the IDE view (re-themed light, logic untouched).

## Verification

- `node --check` on the shipped frontend; the static accessibility gate and the WCAG 2.1 AA contrast gate (Classic Desktop token block, forced-colors retained) pass.
- A JSDOM smoke harness runs the real `index.html` + `studio.js` + `app.js`: Project as the launch stage, stage-1-of-9 footer, Basic-mode footer gating, the File menu (open/outside-click close), the Shortcuts stage reading the parsed definition, and the gated build path — ~60 assertions, no script errors. A Tauri-stubbed harness (`tree-check`) exercises the stage tree and gating (20/20).
- **Honest limits (unchanged in substance):** the redesigned chrome has not yet had a real-Chromium/WebView2 pass and has no Windows pixel verification (no browser is runnable in the build sandbox); interactive installer UI, lifecycle on clean Windows 10/11, elevation, rollback/update flows, PAF upgrade behavior, and Authenticode remain unqualified; the importer shipped in v1.11.0 is automation-verified only. See `docs/VERIFICATION.md` and `docs/ui-layout.md` for what was and was not exercised.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the tag-guarded release workflow rebuilds all three assets, verifies the Setup and Sample overlays and the PAF structure/banner, uploads only the three allowed files, appends SHA-256 hashes to these notes at publish time.
- The release workflow fails before packaging unless `docs/DEVELOPMENT-NOTES.md` exists and mentions the release version, and after publishing it appends a dated release record to the same file (falling back to a `release-notes/v1.13.0` PR if the push is rejected).
- ZIP extraction remains on `zip` 9.0.5 (deflate only) with `enclosed_name()` + `safe_join` and the v1.6.0 caps (4096 entries, 256 MiB per file, 2 GiB total, 1000:1 ratio).
- v1.3.0 – v1.12.0 release assets are immutable and remain unsigned; v1.13.0 is likewise published **without** Authenticode (no certificate is available), and the Setup and Sample overlays use Ed25519. Distributions are automation-verified only.

## Verification history

v1.12.0 (AppWrap Dark) content is unchanged by this release; see the v1.12.0 release notes and `docs/VERIFICATION.md` for it.

# AppWrap v1.12.0

Design release: the desktop studio is rebuilt as an original dark interface —
an AppWrap-branded workspace in the spirit of a modern design tool — while
sharing the same compiler/runtime, package format, and offline guarantees as
before.

## Included

- `AppWrap-v1.12.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.12.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.
- `AppWrap-v1.12.0-x64-Sample-Setup.exe` — inert demonstration of the generated installer UI (welcome, MIT license page with required acceptance, optional + required components, install location, progress, finish page with "Open the install folder" and project-link actions). It installs four small text files under `{localappdata}\Programs\AppWrap Sample` and nothing else; uninstall from Settings > Apps or `AppWrap.exe --cli uninstall --app-id appwrap-sample`.

## Changed

- **AppWrap Dark, a bespoke dark interface.** The studio now opens as a frameless window: an AppWrap cube logo and wordmark in the title bar with the project name and window controls (minimize, maximize/restore, close); a flat toolbar with New, Open, Save, Preview, and Test plus a "More actions" overflow menu (Basic/Expert mode, workspace layout, checks, preferences, about, exit); a text tab strip — **Files, Wizard Texts, Appearance, Options, Uninstaller, PortableApps, Build** — with an amber active indicator; and a full-width output dock with a Setup / PAF / Both target selector, the output file names, and an amber **Build installer** action. No third-party artwork, icons, or branding is used; the design is original to AppWrap.
- **Files page rebuilt around a real source tree.** Adding a folder scans it locally (symlink-skipping, 10,000-file cap) and renders a collapsible tree — folders with chevrons and file counts, files with page icons. Selecting a file fills **File options** (General / Shortcuts / Run sub-tabs): destination root (App folder, per-user app data, Program data, Program Files), file name, file role (Main app sets `main_executable`), the source folder, and a teal "File found." confirmation. In Basic mode a checklist stays inline; the Files and Build tabs stay locked until the package passes validation.
- **Output dock.** Setup builds are the supported path. **PAF** and **Both** are shown disabled, and the **PortableApps** tab is a labeled preview of the planned PortableApps Builder (PAF-only badge, inert form, illustrative wizard mock) — the builder itself lands in a later release and builds nothing today.
- **Single built-in look.** Preferences no longer pretend to ship Classic/Porcelain/Graphite/Mocha themes; **AppWrap Dark** is the built-in theme. Stored legacy theme values still open the studio. Theme JSON/CSS file loaders remain, and AppWrap honors the Windows high-contrast setting (`forced-colors`).
- **Accessibility and keyboard hardening.** Focus-trapping dialogs, Escape handling, arrow/Home/End navigation with roving focus on tab strips, an AA WCAG 2.1 contrast gate re-baselined on the dark palette (body/muted text on every surface, amber on panels, teal success, selected-row text), and the static accessibility gate — all wired into CI.
- **Fixed a boot crash in `app.js`** (an element removed with the old chrome was still written to), `[hidden]` vs `display` conflicts, and stale wiring left over from the classic chrome.
- **Wizard Pages list** on the Wizard Texts page still explains the selected screen, and a missing license page still hides itself at runtime as before.

## Verification

- `node --check` on the shipped frontend; the static accessibility gate and the WCAG 2.1 AA contrast gate (AppWrap Dark token block plus a forced-colors block) pass.
- A JSDOM smoke harness runs the real `index.html` + `studio.js` + `app.js`: first-run wizard → layout picker, Wizard Texts as the default page, Basic-mode tab/build locking, checklist counters following field input, the overflow menu, dialogs, the gated build path, the Files tree/sub-tab/File-found behavior, the disabled PortableApps preview, and the output dock — ~60 assertions, no script errors.
- **Honest limits (unchanged in substance):** the redesigned layout has not yet had a real-Chromium/WebView2 pass on this branch (no browser is runnable in the build sandbox), interactive installer UI, lifecycle on clean Windows 10/11, elevation, rollback/update flows, PAF upgrade behavior, and Authenticode remain unqualified; the importer shipped in v1.11.0 is automation-verified only. See `docs/VERIFICATION.md` and `docs/ui-layout.md` for what was and was not exercised.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the tag-guarded release workflow rebuilds all three assets, verifies the Setup and Sample overlays and the PAF structure/banner, uploads only the three allowed files, appends SHA-256 hashes to these notes at publish time.
- The release workflow fails before packaging unless `docs/DEVELOPMENT-NOTES.md` exists and mentions the release version, and after publishing it appends a dated release record to the same file (falling back to a `release-notes/v1.12.0` PR if the push is rejected).
- ZIP extraction remains on `zip` 9.0.5 (deflate only) with `enclosed_name()` + `safe_join` and the v1.6.0 caps (4096 entries, 256 MiB per file, 2 GiB total, 1000:1 ratio).
- v1.3.0 – v1.11.0 release assets are immutable and remain unsigned; v1.12.0 is likewise published **without** Authenticode (no certificate is available), and the Setup and Sample overlays use Ed25519. Distributions are automation-verified only.

## Verification history

v1.11.0 (importer, CrimsonInstall hardening) content is unchanged by this release; see the v1.11.0 release notes and `docs/VERIFICATION.md` for it.

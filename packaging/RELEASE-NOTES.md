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

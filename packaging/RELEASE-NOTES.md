# AppWrap v1.12.0

Design release: the desktop studio is rebuilt as an original, bespoke
property-sheet interface in the classic Windows Install Creator tradition —
menu bar, icon toolbar, six pages, and a status bar — while sharing the
same compiler/runtime, package format, and offline guarantees as before.

## Included

- `AppWrap-v1.12.0-x64-Setup.exe` — per-user Windows installer.
- `AppWrap-v1.12.0-x64-Portable.paf.exe` — real PortableApps.com installer with the custom AppWrap left-pane banner; install it and run `AppWrapPortable.exe`.
- `AppWrap-v1.12.0-x64-Sample-Setup.exe` — inert demonstration of the generated installer UI (welcome, MIT license page with required acceptance, optional + required components, install location, progress, finish page with "Open the install folder" and project-link actions). It installs four small text files under `{localappdata}\Programs\AppWrap Sample` and nothing else; uninstall from Settings > Apps or `AppWrap.exe --cli uninstall --app-id appwrap-sample`.

## Changed

- **Classic Install Creator-style studio shell (bespoke, original).** Menu bar (File/View/Tools/Help), icon toolbar (New, Open, Save, Test, Review &amp; build, Help), six pages in classic raised tabs — **Files → Wizard Texts → Window → Options → Uninstaller → Build** — and an etched status bar. The design uses no third-party artwork, icons, logos, or branding; the ClickTeam screens served purely as visual references. AppWrap identity throughout.
- **Basic mode hand-holding is now built into the pages.** The package page carries an inline 5-item checklist (name, version, description, publisher, validation) and the Files page a 3-item checklist (source folder scanned, output path, signing key), with live "n of N" counters and done-state icons. In Basic mode the **Files** and **Build** tabs stay locked until the package gate passes; Build additionally requires the review to be clear. Expert mode keeps every page available.
- **Window title** is now `AppWrap Install Creator`.
- **Workspace layout chooser** (Studio default, Wide Canvas, Two-Pane Split, Focus Mode) moved into the View menu; it is not removed.
- **Theme presentation renamed without touching stored settings.** Preferences now offers Classic, Porcelain, Graphite, and Mocha; previously stored values (`nord`, `dracula`, `catppuccin`, `light`) remain valid and map onto the same faces. AppWrap also honors the Windows high-contrast setting (`forced-colors`).
- **Accessibility and keyboard hardening.** Arrow-key/Home/End navigation with roving focus for the tab strip and the Files sub-tab strip; dialogs trap focus and restore it on close (the confirm dialog retains its trap instead of losing it after one keypress); menus open on hover, close on outside click and Escape.
- **Fixed a boot crash in `app.js`** (`$('mode-label')` — the element was removed with the old chrome but still written to), a pair of `[hidden]` vs `display` conflicts (installer and dialog views could paint), and contrast failures on Graphite/Mocha primary buttons (WCAG 2.1 AA gate).
- **Wizard Pages list** on the Wizard Texts page now explains the selected screen (Welcome, License, Components, Location, Ready, Progress, Finish), and a missing license page still hides itself at runtime as before.

## Verification

- `node --check` on the shipped frontend; the static accessibility gate and the WCAG 2.1 AA contrast gate (themed token blocks including the alias namespaces, plus a forced-colors block) pass in CI scope; screenshots were **not** re-measured on this branch — see below.
- A JSDOM smoke harness runs the real `index.html` + `studio.js` + `app.js`: first-run wizard → layout picker, Wizard Texts as the default page, Basic-mode tab/build locking, checklist counters following field input, menus, dialogs, theme switching, and the gated build path — ~44 assertions, no script errors.
- **Honest limits (unchanged in substance):** the redesigned layout has not yet had a real-Chromium/WebView2 pass on this branch (no browser is runnable in the build sandbox), interactive installer UI, lifecycle on clean Windows 10/11, elevation, rollback/update flows, PAF upgrade behavior, and Authenticode remain unqualified; the importer shipped in v1.11.0 is automation-verified only. See `docs/VERIFICATION.md` and `docs/ui-layout.md` for what was and was not exercised.

## Engineering safeguards

- All GitHub Actions remain pinned to immutable commit SHAs; the tag-guarded release workflow rebuilds all three assets, verifies the Setup and Sample overlays and the PAF structure/banner, uploads only the three allowed files, appends SHA-256 hashes to these notes at publish time.
- The release workflow fails before packaging unless `docs/DEVELOPMENT-NOTES.md` exists and mentions the release version, and after publishing it appends a dated release record to the same file (falling back to a `release-notes/v1.12.0` PR if the push is rejected).
- ZIP extraction remains on `zip` 9.0.5 (deflate only) with `enclosed_name()` + `safe_join` and the v1.6.0 caps (4096 entries, 256 MiB per file, 2 GiB total, 1000:1 ratio).
- v1.3.0 – v1.11.0 release assets are immutable and remain unsigned; v1.12.0 is likewise published **without** Authenticode (no certificate is available), and the Setup and Sample overlays use Ed25519. Distributions are automation-verified only.

## Verification history

v1.11.0 (importer, CrimsonInstall hardening) content is unchanged by this release; see the v1.11.0 release notes and `docs/VERIFICATION.md` for it.

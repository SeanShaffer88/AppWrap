# Verification status

## Unreleased successor: AppWrap 1.17.4

This source integrates the separately reviewed shortcut alias/recovery changes with the held 1.17.4 Studio comparison and source-review fixes. Earlier stage run 52756214241 belongs to its predecessor, not this source; actual native attempt was refused before product execution. New exact source checks, hosted stage, ordinary Windows 11 qualification and the independent TrayPad migration gates are required. Keep existing published releases and predecessor artifacts unchanged.

## Unreleased candidate: AppWrap 1.17.2

The candidate updates the locked curve25519-dalek dependency to 4.1.4 for RUSTSEC-2026-0620 and aligns the workspace and Studio patch version. Exact candidate CI, staging and native Windows 11 x64 qualification remain required before publication. Evidence for the dependency-only predecessor is not qualification of the versioned candidate or its installers.

## Current stable: AppWrap 1.17.1

[Published release and SHA-256 values](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.1).

## Historical prepublication assessment: AppWrap 1.17.1

Source includes the explicit optional-component and dependency-admission fixes and the Studio file-declaration preview and validation-snapshot fixes. Exact candidate staging and native Windows 11 qualification remain required before publication; the 1.17.0 record below is not candidate evidence.

## Prior stable: AppWrap 1.17.0 (2026-12-24)

[Published release and SHA-256 values](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.17.0). Exact staged source [5544d33](https://github.com/SeanShaffer88/AppWrap/commit/5544d33840987a9bf97cee55fd4ecc42129b1cb2), [CI 51567443253](https://github.com/SeanShaffer88/AppWrap/actions/runs/51567443253) and [CI 51567450932](https://github.com/SeanShaffer88/AppWrap/actions/runs/51567450932), [official stage 51569851883](https://github.com/SeanShaffer88/AppWrap/actions/runs/51569851883), and [published release verification 51618033669](https://github.com/SeanShaffer88/AppWrap/actions/runs/51618033669) passed. The three anonymous public downloads matched the tested stage SHA-256 values and lengths. Exact staged runtime SHA-256: `c2d5a2ea0464300db7ec7a86868e5e72c0b625c152e8a00a0af3b38ee78ce36c`.

- Native offline Windows 11 x64: exact current-user MSI clean install/removal, 1.16.4 upgrade, Windows Settings removal/reinstall and final cleanup passed, including 37 managed payload files, two shortcuts and retained synthetic data. Exact PAF predecessor upgrade, relocation, actual Studio launch/close, concurrent sessions and interrupted-session recovery passed. Exact Sample trust verification, dry-run, first-install/Finish, interactive cancel and confirmed removal passed.
- Actual native Studio and Sample windows at 125%, 150%, and 175% measured respectively 950 x 700, 1140 x 840, and 1330 x 980 physical client pixels (760 x 560 logical). A real 1920 x 1440 guest display and adequate monitor work areas were verified before the test. Studio keyboard folder selection and candidate-specific .NET framework hint passed, with unchanged source files and normal exit. Sample Welcome/license/components/location keyboard review passed; Cancel left no install registration or destination. The sole observed visible helper was the deliberately requested native folder dialog (source/screenshot and raw window evidence; direct process lineage independently verified at 175%). No other visible helper was observed in these bounded sessions. Prior actual 100% keyboard evidence is retained.
- The source-level `source-hints` report from [PR 149](https://github.com/SeanShaffer88/AppWrap/pull/149) is read-only candidate-local evidence, not a prerequisite solver or installer. Synthetic Unicode and browser DPR regression fixtures from [PR 148](https://github.com/SeanShaffer88/AppWrap/pull/148) are separate from native DPI results. Required native maximum is 175%; 200% is optional and was not claimed as native-tested. No Authenticode, Windows 10, physical mixed-DPI, Narrator or generalized elevated installation qualification is asserted.

## Prior stable: AppWrap 1.16.4 (2026-12-23)

[Published release, downloads, notes and SHA-256 values](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.16.4). Exact staged source [9d4df54](https://github.com/SeanShaffer88/AppWrap/commit/9d4df545e82bc948b334c6a2e93a2936c9efa709), [CI 51450078838](https://github.com/SeanShaffer88/AppWrap/actions/runs/51450078838), and [official stage 51450151963](https://github.com/SeanShaffer88/AppWrap/actions/runs/51450151963) passed. The three published packages matched the tested stage bytes. The stage runtime SHA-256 was `38922c81101aef1a8c2e3d1752d66e4cb154de71ba02a489d17281f9c475f716`.

- Native offline Windows 11 x64: signed actual prior TrayPad hidden-start, dismissed-hidden, visible and closed modes preserved synthetic notes and prior shortcut choices, with normal graceful shutdown/restart when appropriate and no launch when closed. An injected pre-write sharing failure reopened the exact previously installed hidden app without changing installation files or data.
- Generated installer prepared its actual compact progress view before revealing the window; the calibrated visible-console and framebuffer observations are bounded to the tested sessions. No force termination or unsaved-memory preservation is claimed.
- Exact AppWrap MSI clean install/removal and 1.16.3 upgrade, exact PortableApps upgrade/relocation/Studio launch and close, and signed Sample trust checks, dry run, actual installation and registered interactive cancel/removal passed. Refer to the release notes for exact scope and limitations.

## Prior stable: AppWrap 1.16.3 (2026-12-23)

[Published release, downloads and SHA-256 values](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.16.3). The unified Studio composer is released. AppWrap Studio's MSI, PortableApps package and generated Sample are separate assets; the generated runtime introduced upgrade continuity in 1.16.2 and corrected verified mixed-separator default-root recognition in 1.16.3.

### Exact release and native qualification

- Exact staged source: [1a829b4](https://github.com/SeanShaffer88/AppWrap/commit/1a829b4521e4b9b339dc95b167ed3cc642e5dfa1), [CI 51266880298](https://github.com/SeanShaffer88/AppWrap/actions/runs/51266880298) and [stage 51266871196](https://github.com/SeanShaffer88/AppWrap/actions/runs/51266871196) passed. The release uses the exact tested staged binaries, not rebuilt files. All three independently downloaded public assets matched staged SHA-256 hashes and sizes. The MSI payload readback matched all 36 managed files; generated Windows runtime SHA-256: `634a31e17249079c3ee61fc71246bff4140d78b9f142e90f5b9cf0b90101012a`.
- Native offline Windows 11 x64 (build 26200), unelevated, disposable VM: exact 1.16.2 predecessor reproduced registered uninstall refusal for a mixed-separator default path with final-component capitalization. Existing signed payload, receipt, journal and retained synthetic data remained unchanged. The exact 1.16.3 runtime upgraded the running app, retained the literal path, Desktop=false and Start at login=true, and restored app-owned persisted state. The newly registered uninstall command succeeded, removed owned payload/registration/shortcuts and preserved three retained synthetic data files byte-for-byte.
- Exact AppWrap MSI: clean install/removal, real 1.16.2→1.16.3 upgrade, 36 managed file checks, two shortcuts verified and removed, both test-data files retained. Exact PortableApps: upgrade, relocation, retained marker, logs under `Data`, unchanged Installed Apps registrations, visible Studio start/close and temporary-state cleanup. Exact Sample: wrong key refused, correct independent key trusted, four-file no-write simulation, actual install, case-only uninstall dry run unchanged, then actual managed removal.
- Focused native path checks passed for mixed separator spelling, unsafe aliases, junctions at leaf and ancestor, and explicit opt-in distinct case-sensitive siblings. Runtime Clippy passed.
- Calibrated desktop observer: deliberately visible cmd detected, hidden PowerShell not observed. Three actual mixed-path, MSI and PAF/Sample sessions had zero newly visible console windows or console show signals, with valid hooks and no callback failures. This bounded observation does not establish a universal guarantee against arbitrary third-party windows or unsupported window classes.

### Prior 1.16.2 release evidence (unchanged behavior)

[Release 1.16.2](https://github.com/SeanShaffer88/AppWrap/releases/tag/v1.16.2), [CI 51256704563](https://github.com/SeanShaffer88/AppWrap/actions/runs/51256704563), [stage 51256693403](https://github.com/SeanShaffer88/AppWrap/actions/runs/51256693403). Native exact generated-runtime tests passed independent prior shortcut preferences and explicit ownership-safe deselection; existing foreign same-name link unchanged; running app graceful exit/restart, unchanged closed-app state despite incoming launch default, same-named portable process exclusion, wrong signer/downgrade review with unchanged prior app, and safe pre-write failure recovery/reopen of the prior public runtime. The complete 500×281 progress-only status/bar was visible. Exact MSI, PAF and Sample native checks passed; Sample first-install wizard independently confirmed its publisher key. Five calibrated native observer sessions showed zero new visible console windows or show signals. The 1.16.3 path-only correction reran affected path and exact package gates; the unchanged first-install visual layout was not redundantly requalified.

**Scope and limits:** automatic progress-only behavior is restricted to a compatible strictly newer signed package matching a verified owned current-user install. It is not a general custom-root, machine-scope or complex-package upgrade feature; unsafe/uncertain paths require review or explicit rollback. Setup can request graceful close and reopen a verified entry point only if the app was running; the application itself must persist its state. No arbitrary unsaved memory, window or tray-state restoration. Already embedded prior runtimes are not modified by a Studio release. The separate retained-only reinstall observation remains more restrictive and is not qualified for mixed/case aliases. The guest already contained WebView2, so a missing-WebView bootstrapper install was not exercised; its console-free launch is backed by the shared helper/source change. No Windows 10, physical mixed-DPI, Narrator, generalized UAC, or every custom prerequisite/script/action qualification is asserted. Ed25519 verifies the exact signed overlay against an independent public key; it is not Authenticode or ongoing publisher identity. Exact public hashes cover MSI and PAF.

## Historical verification records

The following entries describe older versions and candidate assessments at their original scope and dates. They do not supersede current stable verification above.

### Historical v1.15.0 release-readiness assessment (unpublished at time of assessment)

The reviewed source is the merged 1.15.0 line. The release workflow stages exactly
three public assets: the standard MSI, PortableApps.com installer, and inert Sample
installer. No Authenticode certificate is required; embedded Ed25519 verification
and SHA-256 recording remain the integrity checks.

Observed locally on Windows 11: MSI upgrade from the prior AppWrap installation,
Basic/Expert mode switching, uninstall, application exit, and preservation of the
test marker all passed. The evidence is retained in the local qualification report
under `E:/DevWork/AppWrap/RibbonProof-20261215-b690f1/upgrade-115/attempt-5/`.

Not claimed by this release record: a fresh standalone install, rollback after a
failed install, Sandboxie runtime capture, Windows 10 execution, or Authenticode.
Those checks require separate execution qualification.

Last updated: 2026-12-09.

## Unreleased: static VC++ runtime, Windows 11 VM run (2026-12-13)

VirtualBox VM, Windows 11 Pro build 26200, x64, no network.

- Without the VC++ redistributable, the published 1.13.0 Setup did not start (`VCRUNTIME140_1.dll` not found) and the earlier candidate exited `0xC0000135`.
- With the redistributable 14.44.35211 installed, six upgrade scenarios passed on the 26ee9cb build: preview, 1.13.0 refusal reproduced, 1.12.0 upgrade keeping synthetic settings, failed-launch rollback, manual rollback, registered uninstall.
- Static-runtime build (86df66e), no redistributable: test Setup installed and the registered uninstall removed it.
- Not tested: interactive Setup, Windows Settings uninstall, all-users scope, app window launch, upgrade with the static build.

## Unreleased: 1.12.0 per-user upgrade candidate (2026-12-13)

Hosted Windows Server 2025 x64, not Windows 11. Published 1.12.0 and 1.13.0 Setups, test-only candidate key,
synthetic settings. `scripts/test-released-predecessor.ps1`, run 49141227666.

- Passed: clean preview; 1.13.0 refusal reproduced; candidate upgrade keeps settings; automatic rollback after a
  failed launch; manual `rollback to 1.12.0` followed by a second upgrade; registered uninstall (refuses while an
  unknown file is present, then removes the app).
- Not tested: Windows 11, interactive Setup, Windows Settings uninstall, all-users, app launch.

## v1.13.0 release (classic wizard, branch `arena/325b62c6-appwrap`)

Static verification of the v1.13.0 classic-wizard rework on the release branch;
the v1.12.0 and earlier sections below are historical records and are unchanged.
The publish evidence for v1.13.0 (asset SHA-256 digests, run, tag, commit) is recorded
automatically in docs/DEVELOPMENT-NOTES.md by the release workflow after publishing.

- `node --check ui/studio.js ui/app.js` — pass.
- `node scripts/test-ui-a11y.mjs` — pass (static accessibility gate).
- `node scripts/test-ui-contrast.mjs` — pass, re-baselined on the new **Classic Desktop**
  token block (text/muted on `--bg`, `--panel`, `--panel-2`, `--sunken`; white on
  `--amber`/`--amber-hover`; `#0067b8` accent on panel/sunken; `#107c10` success on
  panel/sunken; selected-row text; the two `--stage-active-*` pairs introduced by the
  craft pass; forced-colors block retained). 16 pairs total.
- Craft pass (same branch): panel header rules, always-on toolbar chrome, recessed
  input shadows, etched chrome-band highlights, soft Explorer-style selection for the
  stage list and file tree, raised classic button gradients, white hero preview card.
  Re-verified with the full static suite (a11y, contrast, JSDOM smoke, tree-check,
  packaging test, CSS parse check, base-layer cascade check). Tokens remain literal hex.
- `node /home/user/ui-smoke/smoke.mjs` — pass, ~60 assertions updated for the new
  shell (Project launch stage, wizard footer stage indicator and Back-disabled state,
  footer Next gated by Basic mode, File menu replacing the overflow menu, Shortcuts
  stage, `data-theme="classic"`). Still no script errors.
- `node /home/user/ui-smoke/tree-check.mjs` — pass, 20/20 (Tauri-stubbed harness;
  TOML-parsing `validate_manifest` stub; not shipped).
- `python3 scripts/test-portable-packaging.py` — pass.
- HTML structural check: all tags balanced (a parse of the whole document; the
  unclosed `.tab-pages` / `.wizard-body` / last tab panel from the redesign was fixed;
  duplicate-ID scan of `ui/index.html` + `ui/app.js` + `ui/studio.js` is clean).
- A cascade spot-check (sandbox-only harness): `body` computes 12px Segoe UI/Tahoma with
  `margin: 0`, `.app-shell` computes to `height: 100vh`, `#main-content` computes
  `flex-grow: 1`, `.tab-pages` computes `overflow-y: auto`, and `box-sizing: border-box`
  resolves through the base reset.

**Honest limits:** identical to v1.12.0 — no real-Chromium/WebView2 pass, no Windows
execution, no pixel verification of the classic caption bar, menu bar, stage list, or
footer. The menu/accelerator wiring and gating are exercised only through JSDOM event
dispatch; Tauri window-control commands are no-ops in that environment. All
user-visible behavior beyond the UI shell (build, signing, receipts, installer payload,
CLI/MCP) is unchanged and inherits the earlier verification status, which remains
automation-only.

## v1.12.0 release

- Workspace bumped to 1.12.0 (`Cargo.toml`, `Cargo.lock`, `src-tauri/tauri.conf.json`, `ui/index.html`). CI green on the release branch head was required before tagging (fmt, clippy, Linux tests, Windows workspace: MSVC build, CLI/MCP stdio, portable-launcher lifecycle).
- The desktop studio was rebuilt as an original dark interface (**AppWrap Dark**): frameless window chrome (logo, wordmark, project name, minimize/maximize/close), a flat toolbar (New, Open, Save, Preview, Test) with a "More actions" overflow menu (Basic/Expert mode, workspace layout, checks, preferences, about, exit), a text tab strip (Files, Wizard Texts, Appearance, Options, Uninstaller, PortableApps, Build) with an amber active indicator, and a full-width output dock (Setup / PAF / Both segmented selector — PAF and Both disabled — plus the Setup output path and an amber "Build installer" action). The Files page gained a real source tree from the local folder scan and a File options panel (destination root, file name, file role → `main_executable`, source folder, teal "File found."). No third-party assets, icons, or branding were used.
- The **PortableApps** tab is an explicitly labeled preview of the planned PortableApps Builder: the fields are inert placeholders, the wizard mock is illustrative, and the builder itself is not implemented in this release and builds nothing. The Setup path is the supported output.
- Built-in themes were reduced to the single **AppWrap Dark** look; the legacy built-in theme names (Classic/Porcelain/Graphite/Mocha as UI choices) were removed, stored legacy theme values still open the studio, and Theme JSON/CSS file loaders remain. Windows high-contrast (`forced-colors`) is honored.
- Static verification on this branch: `node --check` on the frontend; the static accessibility gate passes; the WCAG 2.1 AA contrast gate was re-baselined on the AppWrap Dark token block (text/muted on `--bg`, `--panel`, `--panel-2`, `--sunken`; amber `#e8a33d` family; teal `#3ecfba`; selected-row text) and passes; the JSDOM smoke harness (~60 assertions) runs the real `index.html` + `studio.js` + `app.js` — first-run chain, Wizard Texts default page, Basic-mode tab/build locking, checklist counters, overflow menu, dialogs, gated build, Files tree/File-found behavior, disabled PortableApps preview, output dock — with no script errors.
- **Honest limits:** the redesigned layout has not yet had a real-Chromium/WebView2 pass (no browser is runnable in the build sandbox); interactive installer UI, lifecycle on clean Windows 10/11, elevation, rollback/update flows, PAF upgrade behavior, and Authenticode remain unqualified; the importer shipped in v1.11.0 is automation-verified only. Assets are published **without** Authenticode (no certificate is available); the Setup and Sample overlays carry Ed25519 signatures. See `docs/ui-layout.md` for the redesign reference and what was and was not exercised.

## v1.11.0 release

- Workspace bumped to 1.11.0 (`Cargo.toml`, `Cargo.lock`, `src-tauri/tauri.conf.json`). CI green on the branch head was required before tagging (fmt, clippy, Linux tests, Windows workspace: MSVC build, CLI/MCP stdio, portable-launcher lifecycle).
- PR #65 (`arena/325b62c6-appwrap`) merged at `6c44ce0` — Migration Assistant (Inno Setup importer), CrimsonInstall→AppWrap adoption hardening, CI failure diagnostics, development-notes enforcement in the release workflow. PR #66 merged the release prep at `edf82d2`.
- Annotated tag `v1.11.0` pushed 2026-12-09 on the merge commit. Draft release pre-created before the tag-driven workflow reached its publish step (no repeat of the v1.10.0 missing-draft failure).
- `Publish v1.11.0 assets` run `48415602598` (windows-release) succeeded: tag-guard checks, development-notes gate (file mentions 1.11.0), embedded-frontend and Tauri capability asserts, MSVC release build, CLI/MCP stdio smoke, portable-launcher lifecycle, pinned PortableApps.com Installer 3.9.26, WebView2Loader.dll staged (Authenticode-valid, pinned NuGet 1.0.2903.40), `package_release.py --version 1.11.0` with in-pipeline overlay verification for Setup and Sample and PAF banner verification, exactly-three-assets publish, SHA-256 appended to the release notes, marked Latest.
- Assets (uploaded 2026-12-09; release published 2026-12-09T22:06:51Z):
  - `AppWrap-v1.11.0-x64-Setup.exe` (14,492,633 bytes) `a4485c4f8641cc4af3fc634f456c764355a02f28609e42fe16c2c6a6bf5a99b4`
  - `AppWrap-v1.11.0-x64-Portable.paf.exe` (3,444,664 bytes) `7c19d53181b505ecd7ae8de842c70752cd17414050b7b3197d5fd4be9c606435`
  - `AppWrap-v1.11.0-x64-Sample-Setup.exe` (10,710,459 bytes) `1f04c0d0b2be5cbf409e350c7b592a19b834aa2846616e245227ae071a5d93bd`
- Read-only `verify-release.yml` dispatch on main (run `48416698037`, 2026-12-09): **success** — exactly the three expected assets present, all three SHA-256 hashes match.
- Honest limits: unchanged from v1.10.0 — automation-verified only. No disposable Windows 10/11 end-to-end qualification yet (install/upgrade/rollback/uninstall lifecycle, Elevation, services/firewall, WebView2 rendering, PAF upgrade in the field). The v1.11.0 importer is an automation-verified preview; it is not a drop-in replacement for any installer compiler and unsupported behavior blocks rather than passes. Assets are published **unsigned** (no Authenticode certificate); the Setup and Sample overlays carry Ed25519 signatures.
- The workflow's post-publish notes step pushed its auto-generated release record to protected `main` as designed (`00a36bc`, "docs: record v1.11.0 release in development notes [skip ci]"). This VERIFICATION.md entry was added in the follow-up PR.

## v1.10.0 release

- Workspace bumped to 1.10.0 (`Cargo.toml`, `src-tauri/tauri.conf.json`,
  `Cargo.lock`). CI green on the branch head is required before tagging.
- The MCP server now advertises 32 tools: the original 10 plus
  `check_environment`, `inspect_installer`, `check_update`, `list_plugins`,
  `rollback_list`, `recommend_package`, `template_list`, `telemetry_status`
  (read-only), and `install_app`, `uninstall_app`, `apply_update`,
  `self_update`, `rollback_to`, `keygen`, `sign_authenticode`,
  `create_delta`, `apply_delta`, `save_receipt`, `template_export`,
  `template_import`, `telemetry_set`, `finish_action`. Every tool delegates
  to the same CLI boundary and preserves the stdout/JSON contract; GUI-only
  capabilities (file/folder dialogs, opening Explorer, Studio preferences)
  remain desktop-only by design and are documented in `AGENTS.md` and
  `docs/MCP.md`.
- `scripts/test-cli-mcp.ps1` now requires the complete tool-name set by name
  and additionally exercises `check_environment`, `inspect_installer`,
  `telemetry_status`, and a dry-run `install_app` over stdio.
- New inert sample demonstration installer (`packaging/sample/`): four text
  files (Sample.txt, README.txt, LICENSE.txt, Extras.txt), MIT license page
  with required acceptance, required `core` and optional `extras`
  components, finish actions (open folder, project URL). Built, Ed25519-
  signed, and verified by `scripts/package_release.py` exactly like the
  Setup; a packaging failure aborts the release. Asset:
  `AppWrap-v1.10.0-x64-Sample-Setup.exe`.
- Release contract is now exactly three assets. Updated consistently:
  `release-v1.10.0.yml` (publishes three, pins unchanged, verifies the
  sample inspection JSON), `verify-release.yml` and
  `scripts/verify-release-assets.ps1` (optional `expected_sample_sha256`;
  two-asset mode retained for v1.9.0 and earlier),
  `scripts/test-portable-packaging.py` (three-asset assertions, sample
  manifest/packager checks), `packaging/RELEASE-NOTES.md`,
  `packaging/README.md`, `docs/RELEASE-SIGNING.md`, README.
- Publication status: **published** 2026-12-09T18:30:43Z (Latest). PR #64
  (`arena/325b62c6-appwrap`, merge commit `2b214f8`) merged the MCP tool
  coverage, CLI polish, sample installer, and three of the CI fixes
  (`safe_join` missing-root fallback, `Error::Io` path display, non-fatal
  install logging). CI green: format, linux-core, windows-workspace
  (windows-workspace needed the smoke-step `$LASTEXITCODE` fix to report
  correctly). Explicit confirmation was given before tagging.
- Tag `v1.10.0` (annotated, at `2b214f8`) pushed 2026-12-09. The
  `Publish v1.10.0 assets` workflow (run 48370974179) first failed at
  "Publish exactly three assets" because no draft release existed; the
  draft was created and the failed job re-run — build, CLI/MCP, portable
  lifecycle, PAF packaging, all in-pipeline overlay verifications,
  exactly-three-asset upload, notes-hash append, and un-draft all passed.
- Release assets (immutable; published unsigned — no Authenticode
  certificate is available):
  - `AppWrap-v1.10.0-x64-Setup.exe` (13,833,001 bytes)
    SHA-256 `c3f4442961195bb878e9126626e78d9741523ed3970429bf7472fd2c820960c5`
  - `AppWrap-v1.10.0-x64-Portable.paf.exe` (3,309,353 bytes)
    SHA-256 `42bc640b867278d224cccabc75ffd4d647780a073701bdaf1e4bfd3d3b84d39e`
  - `AppWrap-v1.10.0-x64-Sample-Setup.exe` (10,245,014 bytes)
    SHA-256 `12127382b04387dc295447756c18d9174deddfdf9ded8de8d5efc97fa0f97053`
- Read-only `verify-release.yml` dispatch of the published v1.10.0 release
  passed (run 48374871592): exactly the three expected asset names, all
  three SHA-256 digests match the release notes.
- Note for future release cycles: the publish step requires a pre-created
  draft release (`gh release view vX.Y.Z` hard-fails otherwise). Create the
  draft before pushing the tag, or teach the workflow to create it when
  missing. See docs/DEVELOPMENT-NOTES.md §5.1.

## v1.9.0 release

- PR #61 (`arena/325b62c6-appwrap`, merge commit `62cdb85`) merged the UI
  follow-ups to the v1.8.0 layout system: the Focus Mode scrollbar stays at
  the window edge with the view centered inside it (`#main-content` remains
  the full-width scroll container; Expert IDE keeps its edge-to-edge
  layout), layout-gallery radios enlarged to 17px, and a new header
  **Layout** button (columns icon, next to the Basic/Expert toggle;
  icon-only under 900px) reopens the workspace layout chooser at any time
  after the initial choice. CI green on the head: format, linux-core,
  windows-workspace (7m48s).
- PR #62 (merge commit `da57c4a`) bumped the workspace, tauri.conf.json and
  Cargo.lock to 1.9.0, added the tag-guarded `release-v1.9.0.yml`
  (exactly two assets, immutable pins; v1.8.0 workflow retained unchanged),
  repointed the packaging tests at the v1.9.0 workflow, rewrote the release
  notes, and landed this file's v1.8.0 note. CI green on the head: format,
  linux-core, windows-workspace (6m12s).
- Tag `v1.9.0` (annotated, at `da57c4a`) pushed 2026-12-09; the
  `Publish v1.9.0 assets` workflow (run 48247603307) rebuilt the MSVC release,
  ran CLI/MCP and the portable-launcher lifecycle, packaged the PAF with the
  pinned PortableApps.com Installer, verified the embedded custom banner,
  uploaded exactly two assets, appended their SHA-256 digests to the release
  notes, and un-drafted the release (published 2026-12-09T07:04:04Z, Latest).
- Release assets (immutable; published unsigned — no Authenticode certificate
  is available):
  - `AppWrap-v1.9.0-x64-Setup.exe` (13,682,597 bytes)
    SHA-256 `efeb20b354b7d664793a0d476ba95e54c781d67a90adb2f4ff290385c66cbdf1`
  - `AppWrap-v1.9.0-x64-Portable.paf.exe` (3,288,391 bytes)
    SHA-256 `c8c7b609def1b39626c5e79de50f5856bb408a54b2ba5c0b6435a71e72a250e6`
- v1.3.0, v1.3.1, v1.4.0, v1.5.0, v1.6.0, v1.7.0 and v1.8.0 assets were not
  modified.
- Read-only `verify-release.yml` dispatch of the published v1.9.0 release
  passed (run 48248889125): exactly the two expected asset names, and both
  SHA-256 digests match the release notes.
- UI verification remains linkedom-harness + a11y/contrast-gate based; the
  Chromium desktop suites cannot run in this sandbox, and no interactive
  Windows/WebView2 pass was performed. Windows execution, Authenticode, and
  platform integration still require qualification on Windows 10/11.

## v1.8.0 release

- PR #60 (`arena/325b62c6-appwrap`, merge commit `f40a096`) merged the
  dry-run execution mode (single side-effect boundary `InstallerExecutor`,
  `SystemExecutor`/`DryRunExecutor`, structured `PlannedAction` trace,
  `--dry-run`/`--simulate` across install/uninstall/update/self-update/
  rollback/finish CLIs, Studio summary with the "Simulation Mode — No Host
  Changes" banner), the launch workspace layout gallery (Studio default,
  Wide Canvas, Two-Pane Split, Focus Mode; live preview; per-computer
  `appwrap.layout` persistence; pure CSS over `body[data-layout]`), the
  Expert inspector density + validation-banner copy fix, the CLI dry-run
  logger E0308 fix, and the v1.8.0 release prep (workspace/tauri.conf.json/
  Cargo.lock bump, tag-guarded `release-v1.8.0.yml`, rewritten notes).
- PR #60 CI green on the final head: format, linux-core, windows-workspace.
- PR #61 merged the v1.8.x UI follow-ups (Focus Mode scrollbar at the window
  edge with centered content, 17px layout-gallery radios, header Layout
  button; merge commit `62cdb85`); format, linux-core and windows-workspace
  green.
- Tag `v1.8.0` (annotated, at `f40a096`) pushed 2026-12-09; the
  `Publish v1.8.0 assets` workflow (run 48242373668) rebuilt the MSVC release,
  ran CLI/MCP and the portable-launcher lifecycle, packaged the PAF with the
  pinned PortableApps.com Installer, verified the embedded custom banner,
  uploaded exactly two assets, appended their SHA-256 digests to the release
  notes, and un-drafted the release (published 2026-12-09T06:22:35Z, Latest).
- Release assets (immutable; published unsigned — no Authenticode certificate
  is available):
  - `AppWrap-v1.8.0-x64-Setup.exe` (13,681,223 bytes)
    SHA-256 `696a668c5c2ce91fc391560c37d2e837f2284bc774723310d52bd63a47799d7b`
  - `AppWrap-v1.8.0-x64-Portable.paf.exe` (3,286,889 bytes)
    SHA-256 `19d8243d24fe348a859afa32b4898d283291b90e805b4989ea47a498a03d2a33`
- v1.3.0, v1.3.1, v1.4.0, v1.5.0, v1.6.0 and v1.7.0 assets were not modified.
- Read-only `verify-release.yml` dispatch of the published v1.8.0 release
  passed (run 48243314363): exactly the two expected asset names, and both
  SHA-256 digests match the release notes.
- UI verification remains linkedom-harness + a11y/contrast-gate based; the
  Chromium desktop suites cannot run in this sandbox, and no interactive
  Windows/WebView2 pass was performed. Windows execution, Authenticode, and
  platform integration still require qualification on Windows 10/11.

## v1.7.0 release

- PR #57 (`arena/325b62c6-appwrap`, merge commit `24441c2`) merged the
  desktop-studio design overhaul toward the dark enterprise-dashboard
  reference (deep-navy Slate tokens, gradient primary buttons with soft
  glow, sidebar identity card with WORKFLOW section label, filled-disc
  status checks, solid active navigation pill, inspector issue-card reflow,
  nowrap filesystem summary, panel headings wrap gracefully) and the
  portable package fix: the PAF now installs to `AppWrapPortable/`
  (AppID was `AppWrapPortable-SeanShaffer88`). Side-by-side install caveat
  recorded; no automatic migration of existing installs.
- PR #58 (merge commit `8bb58dc`) bumped the workspace, tauri.conf.json and
  Cargo.lock to 1.7.0, added the tag-guarded `release-v1.7.0.yml` workflow
  (exactly two assets, immutable action pins; v1.6.0 workflow retained
  unchanged), repointed the packaging tests, and rewrote the release notes.
- CI run 48223813092 (PR #58 head) green: windows-workspace (format, tests,
  clippy, MSVC build, CLI/MCP, portable lifecycle, a11y and contrast gates,
  packaging test suite) and linux-core.
- Tag `v1.7.0` (annotated, at `8bb58dc`) pushed 2026-12-09; the
  `Publish v1.7.0 assets` workflow (run 48224895120) rebuilt the MSVC release,
  ran CLI/MCP and the portable-launcher lifecycle, packaged the PAF with the
  pinned PortableApps.com Installer, verified the embedded custom banner
  byte-for-byte, uploaded exactly two assets, appended their SHA-256 digests to
  the release notes, and un-drafted the release (published 2026-12-09T04:07:14Z).
- Release assets (immutable; published unsigned — no Authenticode certificate
  is available):
  - `AppWrap-v1.7.0-x64-Setup.exe` (13,610,188 bytes)
    SHA-256 `f67c5654676cb9cf35510cbc703e8967f44afad7e73e35132827a7fd668debc2`
  - `AppWrap-v1.7.0-x64-Portable.paf.exe` (3,265,337 bytes)
    SHA-256 `483c5484288aede5fa67bc1417defea0a5064cc52d84bb599121e92c4805f309`
- v1.3.0, v1.3.1, v1.4.0, v1.5.0 and v1.6.0 assets were not modified.
- Read-only `verify-release.yml` dispatch of the published v1.7.0 release
  passed (run 48226068609): exactly the two expected asset names, and both
  SHA-256 digests match the release notes.
- UI verification remains linkedom-harness + a11y/contrast-gate based; the
  Chromium desktop suites cannot run in this sandbox, and no interactive
  Windows/WebView2 pass was performed. Windows execution, Authenticode, and
  platform integration still require qualification on Windows 10/11.

## v1.6.0 release

- PR #54 (`arena/325b62c6-appwrap`, merge commit `9f6b383`) merged the
  desktop-studio authoring-experience overhaul: readable type scale
  (root 15px, line-height 1.52, all sub-`.8rem` sizes raised), larger touch
  targets, an honest header build action (Build installer until a receipt
  exists, Build again only after a completed build; rebuilds at the Basic
  build step), validation-banner wording scoped to structure checks, a
  denser Receipt empty state, plain rendering of Windows verbatim paths,
  pluralized counts, and the zip 2.6.1 → 9.0.5 bump (PR #41).
- PR #55 (merge commit `083adcd`) bumped the workspace, tauri.conf.json and
  Cargo.lock to 1.6.0, added the tag-guarded `release-v1.6.0.yml` workflow
  (exactly two assets, immutable action pins; v1.5.0 workflow retained
  unchanged), repointed the packaging tests, and rewrote the release notes.
- CI run 48215114990 (PR #55 head) green: windows-workspace and linux-core
  (format, tests, clippy, MSVC build, CLI/MCP, portable lifecycle, a11y and
  contrast gates, packaging test suite).
- Tag `v1.6.0` (annotated, at `083adcd`) pushed 2026-12-09; the
  `Publish v1.6.0 assets` workflow (run 48216422509) rebuilt the MSVC release,
  ran CLI/MCP and the portable-launcher lifecycle, packaged the PAF with the
  pinned PortableApps.com Installer, verified the embedded custom banner
  byte-for-byte, uploaded exactly two assets, appended their SHA-256 digests to
  the release notes, and un-drafted the release (published 2026-12-09T03:00:28Z).
- Release assets (immutable; published unsigned — no Authenticode certificate
  is available):
  - `AppWrap-v1.6.0-x64-Setup.exe` (13,608,165 bytes)
    SHA-256 `da59cdfa63ca85f25f7e724ce99355238f3419be40bc193eb8a7e8a8fe4d00cc`
  - `AppWrap-v1.6.0-x64-Portable.paf.exe` (3,265,020 bytes)
    SHA-256 `258771355ce98a9029a81330ed1b1be6748993c24b4d277894cc4d2bc223c0fe`
- v1.3.0, v1.3.1, v1.4.0 and v1.5.0 assets were not modified.
- Read-only `verify-release.yml` dispatch of the published v1.6.0 release
  passed (run 48217573807): exactly the two expected asset names, and both
  SHA-256 digests match the release notes.
- The tag push also triggered the main `Rust checks` workflow
  (run 48216422578): linux-core and windows-workspace both completed with
  success.
- UI verification for this release was again done with linkedom harnesses
  (real `studio.js`/`app.js`/`index.html`) plus the a11y and WCAG AA contrast
  gates; the Chromium desktop suites cannot run in this sandbox, and no
  interactive Windows/WebView2 pass was performed. Windows execution,
  Authenticode, and platform integration still require qualification on
  Windows 10/11.

## v1.5.0 release

- PR #51 (`arena/325b62c6-appwrap`, merge commit `0e9ee33`) merged the
  Basic-mode guided wizard (per-step checklists, live counters, hard gating),
  the Basic/Expert studio switch (header toggle, persisted choice), the
  maximized default window, and the Expert IDE workspace (docked package
  explorer with live metadata + virtual filesystem, tabbed documents —
  Manifest / Build settings / Receipt, Properties & Diagnostics inspector with
  `analyze_package` issues, Output/Receipts console, persisted splitters, pane
  collapse and active tab, Ctrl+B/Ctrl+J/Ctrl+Alt+B, Ctrl+1/2/3 tabs, Ctrl+Shift+B
  build, sidebar steps mapped onto IDE documents).
- PR #52 (merge commit `3d420c8`) bumped the workspace, tauri.conf.json and
  Cargo.lock to 1.5.0, added the tag-guarded `release-v1.5.0.yml` workflow
  (exactly two assets, immutable action pins; v1.4.0 workflow retained
  unchanged), repointed the packaging tests, and rewrote the release notes.
- CI run 48202892656 (PR #52 head) green: windows-workspace and linux-core
  (format, tests, clippy, MSVC build, CLI/MCP, portable lifecycle, a11y and
  contrast gates, packaging test suite).
- Tag `v1.5.0` (annotated, at `3d420c8`) pushed 2026-12-09; the
  `Publish v1.5.0 assets` workflow (run 48204388450) rebuilt the MSVC release,
  ran CLI/MCP and the portable-launcher lifecycle, packaged the PAF with the
  pinned PortableApps.com Installer, verified the embedded custom banner
  byte-for-byte, uploaded exactly two assets, appended their SHA-256 digests to
  the release notes, and un-drafted the release (published 2026-12-09T01:31:46Z).
- Release assets (immutable; published unsigned — no Authenticode certificate
  is available):
  - `AppWrap-v1.5.0-x64-Setup.exe` (13,538,185 bytes)
    SHA-256 `b230c812a7eb872db7db2599e6e64e970a9c52f524bf21285f7062b0e4d5eefd`
  - `AppWrap-v1.5.0-x64-Portable.paf.exe` (3,245,767 bytes)
    SHA-256 `982c0639d94c744b5cdcc08998847e767387a9d1f924a9ad4ae81284cad3504f`
- v1.3.0, v1.3.1 and v1.4.0 assets were not modified.
- Read-only `verify-release.yml` dispatch of the published v1.5.0 release
  passed (run 48205672860): exactly the two expected asset names, and both
  SHA-256 digests match the release notes.
- UI verification for the wizard/IDE was done with linkedom harnesses only
  (real `studio.js`/`app.js`/`index.html`; basic-wizard and ide-shell suites,
  including panel relocation round-trip and build gating). The Chromium
  desktop suites could not run in this sandbox (missing system libraries), and
  no interactive Windows/WebView2 pass was performed; Windows execution,
  Authenticode, and platform integration still require qualification on
  Windows 10/11.

## v1.4.0 release

- PR #48 (`arena/325b62c6-appwrap`, merge commit `95e138c`) merged the LED
  dot-matrix progress-bar fill, the v1.4.0 version bump (Cargo workspace,
  tauri.conf.json, Cargo.lock), the new tag-guarded `release-v1.4.0.yml`
  workflow, the rewritten v1.4.0 release notes, and updated packaging/docs.
- CI run 48186976726 (branch, pre-merge) green: windows-workspace and
  linux-core (format, tests, clippy, MSVC build, CLI/MCP, portable lifecycle,
  a11y and contrast gates, packaging test suite).
- Tag `v1.4.0` (annotated, at `95e138c`) pushed 2026-12-08; the
  `Publish v1.4.0 assets` workflow (run 48188688449) rebuilt the MSVC release,
  ran CLI/MCP and the portable-launcher lifecycle, packaged the PAF with the
  pinned PortableApps.com Installer 3.9.26, verified the embedded custom
  banner byte-for-byte, uploaded exactly two assets, appended their SHA-256
  digests to the release notes, and un-drafted the release, which is marked
  Latest (published 2026-12-08T23:47:07Z).
- Release assets (immutable; published unsigned — no Authenticode certificate
  is available):
  - `AppWrap-v1.4.0-x64-Setup.exe` (13,518,628 bytes)
    SHA-256 `4549e33d928590db253f0c4bd53694392cd831386c2ffbaa8d86f63594629149`
  - `AppWrap-v1.4.0-x64-Portable.paf.exe` (3,234,676 bytes)
    SHA-256 `a7eb798987696abedb4a75a4144231e9bb0a272aa9a36fe98922ae30bf180b40`
- v1.3.0 and v1.3.1 assets were not modified.
- Note: the read-only `verify-release.yml` dispatch exposed a defect in
  `scripts/verify-release-assets.ps1` (asset names were built by stripping the
  tag's leading `v`, but published asset names retain it). The script is
  fixed to use the tag verbatim (PR #49). After the fix, the read-only
  verification of the published v1.4.0 release passed
  (run 48191607488): exactly the two expected asset names, and both SHA-256
  digests match the release notes.

## Round 4 post-release hardening (unreleased)

Implemented on `arena/325b62c6-appwrap` after the v1.3.1 audit. **Status:
verified by CI run 48180545394 (Linux and Windows jobs both green, including
MSVC build, library tests with the DPAPI roundtrip, clippy, CLI/MCP smoke, and
the portable-launcher lifecycle smoke test) plus local static checks. Unverified
remains everything interactive or host-dependent; see “Still open” below.**

- Centralized authorization policy (`crates/runtime/src/policy.rs`): one
  `load_validated_receipt`/`locate_installation`/`require_pinned_signer`
  layer shared by install, finish actions, updates, and rollback. Receipts are
  bound to the package id and expected version; ambiguous per-user/per-machine
  installations and corrupt receipts fail closed. Unit tests cover valid,
  missing, foreign, version-mismatched, ambiguous, and corrupt receipts.
- License acceptance is enforced in the runtime (`require_acceptance` gate with
  `--accept-license` / UI confirmation), persisted in receipts as
  `license_accepted`, and surfaced across CLI, UI, GUI, and MCP paths. The UI
  carries a single canonical field (`licenseAccepted`); short licenses that fit
  on screen enable the acceptance button without requiring a scroll, but the
  explicit “Accept & continue” click is still required. Updates carry the
  installed receipt's license acceptance forward; finish actions require the
  pinned-signer check or explicit `--allow-untrusted`.
- Finish actions are validated at manifest-compile time: token-rooted paths
  (`{app}`, `{localappdata}`, `{programdata}`, `{programfiles}`), relative
  paths only, no absolute/UNC/traversal/drive-letter targets; URLs restricted
  to credential-free http(s); unit tests cover the matrix.
- Launch/open helpers use argument vectors against explicitly resolved system
  executables (System32 `rundll32`/`explorer`, no shell interpolation).
- Child-process handling: piped output is drained by capped reader threads
  (1 MiB ceiling, no temp files), timeouts terminate the whole process tree
  via System32 `taskkill /T /F` with `Child::kill` fallback. A Windows-only
  timeout test is included (marked for CI; not run locally).
- ZIP extraction limits: entry count, per-entry/total size, compression ratio,
  and post-write byte accounting.
- Generated .NET build output (`bin/`, `obj/`, `.format-diagnostics/`) is no
  longer tracked; `.gitignore` updated.
- Actions are pinned to immutable commits in every workflow; release signing
  is gated behind secrets via a reusable workflow (`sign-release.yml`) with
  subject enforcement, timestamped SHA-256 signatures, and post-sign
  verification. v1.3.1 assets were NOT re-signed and remain as published.
- `scripts/test-ui-contrast.mjs` asserts WCAG AA contrast for all shipped
  themes (passes locally, wired into CI). `scripts/test-ui-a11y.mjs` performs
  static accessibility-structure checks (lang/title, skip link, alt text,
  accessible names for controls/buttons/progress, resolvable id references,
  no positive tabindex) and runs in CI alongside the contrast gate.
  `scripts/verify-release-assets.ps1` re-verifies published assets by name set
  and SHA-256; the read-only `verify-release.yml` dispatch workflow runs the
  same checks on a hosted Windows runner.
- Temporary-file hygiene: all JSON/text outputs go through shared atomic
  writers with uniquely named `create_new` temporaries that are removed on
  failure (no stranded `.tmp` files, no same-path collisions). Payload copies
  use a per-process unique temporary and clean up on failure; a failed
  install's staging directory is removed during rollback (staging persists
  after success by design so custom finish actions can reach package scripts;
  uninstall removes it).
- `keygen` protects generated Ed25519 signing keys with Windows DPAPI
  (current-user scope, no UI prompts) plus an owner-only `icacls` ACL; older
  plain-hex keys remain readable. A Windows-gated roundtrip test covers the
  protect-and-read path.
- Install roots now expand `{localappdata}`/`{programfiles}`/`{programdata}`/
  `{app.id}`/`{version}` in `install.default_dir` and user-supplied `--dir`
  values (`expand_install_root` in `crates/core/src/paths.rs`); unknown tokens
  are rejected instead of creating a literal `{...}` folder. This fixes a
  latent v1.3.1 defect where generated installers defaulted the directory
  field to an unexpanded token.
- Windows CI status (run 48180545394, branch `arena/325b62c6-appwrap`): Linux
  core/compiler/launcher tests, UI contrast, a11y structure, and UI syntax
  pass; the Windows job passes formatting, portable-packaging inputs, Tauri
  custom-protocol/capability checks, all library tests, clippy, the MSVC
  release build, the CLI/MCP stdio smoke test, and the portable-launcher
  lifecycle smoke test including descendant-process cleanup. The Windows-only
  timeout test (`run_process_times_out_and_reaps_child`) runs in the
  library-test stage; the lifecycle fixture additionally proves
  descendant-process cleanup.
- Still open (Windows hardware/qualification required): Studio/GUI behavior on
  clean Windows 10/11, services/firewall integration under elevation, PAF
  upgrade behavior, field update/rollback flows, and WebView2 rendering. No
  Authenticode certificate is available, so no signing claim is made for
  v1.3.1 assets.

## Completed in this workspace

### Tests and static checks

- Linux library tests: **18 core, 2 compiler, 1 plugin-API, and 1 portable-launcher passed**; runtime and CLI are Windows-gated and contributed no Linux tests.
- Full root `cargo check --offline --workspace --all-targets --target x86_64-pc-windows-gnu` passed for v1.1.0, including both release-tooling examples.
- Windows-GNU debug and optimized release cross-builds of `appwrap` passed; the optimized v1.1.0 build also produced `AppWrapPortable.exe`.
- JavaScript syntax check: `node --check ui/app.js`.
- Windows CI verifies that Tauri's `custom-protocol` feature is enabled so release builds embed the frontend instead of navigating to the development server.
- Windows CI verifies the main-window capability grants event listen/unlisten and window close permissions required by the UI.
- UI JSON and shipped/example TOML parsing passed.
- Standalone `rustfmt --edition 2021 --check` passed for all Rust sources. The `cargo fmt` subcommand is not installed in this sandbox.

The Windows-GNU checks and builds used Rust 1.88.0 with local Zig-based compiler, linker, resource, and archive wrappers. They validate Rust type/config integration and PE production in this environment; they do **not** validate MSVC linking, GNU binutils behavior, or Windows runtime behavior.

### v1.2.0 and v1.2.1 publication

- Both versions completed the Windows MSVC release workflow and Rust checks successfully.
- Both public releases contain exactly `AppWrap-v<version>-x64-Setup.exe` and `AppWrap-v<version>-x64-Portable.zip`; final SHA-256 values are recorded in the corresponding release bodies.
- v1.2.0 release run: `47968957091`; Rust checks: `47968957057`.
- v1.2.1 release run: `47971001719`; Rust checks: `47971001625` and `47970998527`.
- After the v1.2.1 Studio IPC fixes, the browser suites passed Standard first-run build, Expert changes, actionable failure recovery, preview, quality, dry-run sandbox, receipts, compact layout, and generated-installer controls.
- These results qualify build/package/UI orchestration only, not the real Windows installer lifecycle.

### v1.3.0 automation checks

- New headless services, CLI command parity, redacted run.log, structured errors, and embedded MCP stdio transport are implemented in commit `4df0cde`.
- The Windows Rust-checks workflow now tests `appwrap-service` and `appwrap-cli` and runs `scripts/test-cli-mcp.ps1` against the release binary. The smoke test covers initialization, tool discovery, source scan, structured failure, key generation, MCP compilation, embedded-signer verification, receipt verification, and EOF shutdown.
- MCP is implemented directly as a small JSON-RPC stdio adapter with no SDK or network dependency. It reuses the public CLI for every command rather than duplicating compiler/runtime behavior.
- The UI suites were rerun after adding **Open local run.log…** and passed. Native Windows execution of MCP and the desktop crash hook remains a CI/release-qualification item.

### v1.3.0 portable packaging checks

- The portable release asset is `AppWrap-v<version>-x64-Portable.paf.exe`; the ZIP is retained only as local inspection evidence.
- `scripts/prepare_paf_installer.ps1` verifies official PortableApps.com Installer 3.9.26 against SHA-256 `819cf1edd6203255804125849ef2444e431624c42d9d44daff2cb135ba3f26aa` and extracts it inertly with 7-Zip.
- `scripts/package_release.py` builds the PAF with the official installer, then verifies its PE/product identity, required PortableApps.com layout, unique AppID, 16/32/75/128/256 icons, launcher/runtime/loader hashes, source/license files, and embedded custom banner.
- The custom welcome/finish left-pane image is 328×628 and must match `$PLUGINSDIR/modern-wizard.bmp` in the generated PAF byte-for-byte.
- `scripts/test-portable-launcher.ps1` is configured to execute the Windows launcher and verify package-local logging, stale-session recovery, temporary cleanup, descendant termination after parent exit, and MCP stdio forwarding.
- The tagged v1.3.0 Windows release run `48011837936` passed all build, CLI/MCP, portable-lifecycle, installer-preparation, packaging, banner-verification, and exactly-two-asset publication steps. The generated PAF wizard itself is not executed by the packaging script.

### v1.3.1 startup checks

- Startup mode detection now reads only the overlay trailer magic instead of hashing and authenticating the entire executable before the window is created.
- Environment detection (`rustc --version`), system appearance queries, installer package loading, and asset reads run on Tauri's blocking pool rather than the UI thread.
- Generated installers load the verified manifest plus icon and banner in one archive-reader pass, avoiding repeated overlay verification during first paint.
- The installer renders its first step before optional branding completes, and Studio defers optional appearance and initial validation work without blocking first paint.
- Asset responses use camelCase `dataBase64` serialization to match the frontend contract.
- The v1.3.1 Windows release workflow repeats the full Rust build, CLI/MCP, portable-lifecycle, PAF packaging, compiled-banner, and exactly-two-asset checks.

### Pre-release v1.1.0 Windows-GNU candidate artifacts

The following hashes record the earlier Linux cross-build candidate. The published v1.1.0 assets are rebuilt by the Windows release workflow; their final SHA-256 values are recorded in the GitHub release body.

- Optimized `appwrap.exe`: 5,918,208 bytes, PE32+ x86-64, Windows GUI subsystem 6.0.
- Release executable SHA-256: `eb3b16b110ac2e4524d32bdbc7e521a4c8f78dd6563daae910189481d3e99bf5`.
- `AppWrapPortable.exe`: 344,064 bytes, PE32+ x86-64, Windows GUI subsystem 6.0; SHA-256 `7ca314580fd69ad3e430a7495598daaf93e3d4d18c08822888f28ec06feee526`.
- Expected imports are present, including `WebView2Loader.dll` in the application.
- `appwrap_lib.dll` exports exactly `aw_plugin_abi_version`, `aw_plugin_execute`, and `aw_plugin_free`.
- Final release files are under the ignored `artifacts/release/v1.1.0/` directory.

The earlier sample-installer hashes below remain historical evidence for the pre-1.1.0 runtime and are not the v1.1.0 release assets.

### Signed sample installer

A sample installer was compiled on Linux with `appwrap-compiler`, using the optimized Windows-GNU `appwrap.exe` as its runtime template.

- Sample installer: 5,920,856 bytes; SHA-256 `1699c42a5d1e9a122c77acc2b669dc807eda32f3365e6c2c17aceb86248c7b4e`.
- The runtime prefix is byte-identical to the release template.
- Embedded Ed25519 overlay signature verified against the embedded public key.
- Archive hash, manifest hash, payload chunk hashes, and extracted file hashes verified.
- Two payload files totaling 22 bytes were extracted and compared with their sources.
- `objdump` confirms the sample remains a PE32+ x86-64 Windows CUI executable.
- Local files are under the ignored `artifacts/sample-installer/` directory.

The sample has **not** been executed on Windows and has **not** received an Authenticode signature. Its Ed25519 overlay signature is separate from Authenticode.

### v1.1.0 release packaging

`scripts/package_release.py` builds the installer from the optimized runtime and a reviewed manifest, then builds the PortableApps.com-format ZIP. The Windows release workflow runs the same script and publishes exactly the installer and portable ZIP.

- Installer overlay signature verified against the separately supplied release public key.
- Runtime hash `eb3b16b110ac2e4524d32bdbc7e521a4c8f78dd6563daae910189481d3e99bf5` matches both the reviewed runtime and the archived `payload/app/AppWrap.exe`.
- Archive hash, manifest hash, all 21 archive chunks representing 16 files, and the six-chunk application payload verified.
- Portable ZIP integrity, metadata, layout, and all 29 package checksum entries verified.
- Final published asset hashes are recorded in the GitHub release body; the ignored `artifacts/release/v1.1.0/SHA256SUMS-v1.1.0.txt` evidence file remains a local packaging record.
- Portable metadata declares `PortableApps.comFormat` 3.9, AppID `AppWrapPortable`, package version `1.1.0.0`, and display version `1.1.0`.
- Portable layout includes `AppWrapPortable.exe`, `AppInfo/appinfo.ini`, `AppInfo/appicon.ico`, `App/`, `Data/`, `Other/Help/`, and `Other/Source/`.
- Portable preferences, recommendation feedback, telemetry, logs, temporary files, and WebView2 state resolve below `Data` through the launcher's `LOCALAPPDATA` redirect.
- All 29 entries in the portable package checksum manifest verified.
- The local combined release ZIP is a packaging convenience only; the GitHub release is limited to the installer and portable ZIP.

### Offline source-cache audit

- 492 cached package directories; 491 are selected by the current root `Cargo.lock`, with one historical unused directory retained.
- 33,743 files are covered by cache checksum maps; every lock-selected package checksum field matches `Cargo.lock`, and every mapped file hash matched.
- All 492 directories have provenance records.
- The 11 formerly version-adjusted entries were replaced with exact upstream tag/commit sources for their declared versions.
- The 121 directories that lacked provenance records were reconciled from crate-vendor VCS metadata and package manifests. GitHub commit existence was confirmed for 120 of them; the remaining `libredox` record points to GitLab and was not independently checked because that host is outside the sandbox allowlist.

This cache remains an environment-only offline mirror. Matching local file maps and lockfile checksum fields is not a substitute for downloading and verifying the published `.crate` archives. See [the source-cache audit](SOURCE-CACHE-AUDIT.md) for the exact replacement refs and provenance details.

## Required before release

Run on clean Windows 10 and Windows 11 x64 hosts with MSVC:

1. `cargo test --workspace`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. Build a signed release runtime and sample installer with the production toolchain.
4. Verify overlay signature, Authenticode signature, and build record.
5. Per-user install, launch, shortcut creation, uninstall, and reinstall.
6. Per-machine UAC elevation, machine shortcuts, service/firewall/registry/environment actions.
7. Failure injection during extraction and integration; confirm complete rollback.
8. Resume after interruption, upgrade, local update, and rollback.
9. WebView2 missing/bundled/fixed-runtime paths.
10. Plugin approval, ABI mismatch, hash mismatch, and panic isolation.
11. Long paths, Unicode paths, locked files, antivirus interference, and low-disk conditions.
12. Accessibility, localization, themes, and browser/Tauri UI smoke tests.
13. Install the generated `.paf.exe` through its wizard, confirm the custom left-pane banner, launch/exit the portable app, upgrade over an existing package with `Data` preserved, relocate the folder, and uninstall it.
14. Run two portable launchers concurrently and interrupt one; confirm the surviving session is not cleaned up and the interrupted session is recovered on the next launch.

## Known limitations

- No Windows execution, elevation, WebView2, service, firewall, plugin-loading, hardware-binding, rollback, update, or installer-lifecycle behavior has been qualified on real Windows.
- MSVC release builds and packaging passed for v1.2.0/v1.2.1/v1.3.0; v1.3.1 repeats the same native automation and packaging checks.
- No Authenticode signing or verification has been performed.
- Native Linux Tauri checking remains blocked by missing `pkg-config` and GLib/GTK/WebKit development packages.
- Linux/macOS runtime stubs intentionally return unsupported errors.
- The local source cache is not a substitute for published-crate checksum verification.

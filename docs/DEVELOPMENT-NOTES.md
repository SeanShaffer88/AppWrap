# Development Notes — Lessons Learned

## Unreleased — previous-install choices and progress-only update pilot

- Distinct Desktop, Start Menu and Startup shortcuts are keyed by location plus name. Completed receipts store the effective selection; older receipts remain readable. A previously unselected option is not reset to a publisher's new default; new shortcut entries on an admitted upgrade remain opt-in.
- The ordinary generated Setup window may skip questions only for a strictly newer, verified current-user installation: matching existing receipt, completed journal, registered signed predecessor and same signing key, incoming signed runtime/archive/manifest identity pinned across review and transaction, signed owned inventory, compatible component/retention/license selections and validated shortcut links. Same-key continuity is not a certificate or independent publisher identity. A case-only default folder is accepted only with the existing Windows directory identity proof.
- Legacy receipt choices are recovered by inspecting the actual old shortcut target and arguments; a changed or ambiguous choice is not silently rewritten. Custom destinations, multiple scopes, unknown data, signer changes, changed licenses, removed managed files and unsupported integration or action packages require review. A downgrade requires the explicit rollback path. This pilot deliberately does not automate legacy migration or machine-wide updates.
- Progress-only updates close only the exact installed app image in the current Windows user/session, gracefully, before backup. No force termination or command-line/RAM-state copying. After a successful transaction only a previously running app is relaunched using its signed installed entry point; the app is responsible for restoring its own persisted state. Restart failure is reported without falsely claiming installation rollback. If preparation fails before payload writes, the prior app is reopened only after repeating its exact receipt, registered package, completed journal and owned inventory proof. Uncertain recovery does not relaunch it. Manually reviewed upgrades require the user to save and close the program first; automated restart is not promised on that path.
- An actual checkbox interaction, not a prefilled default, may override a remembered choice during a reviewed desktop upgrade. If a foreign link makes one choice ambiguous, retain the independent observed or remembered choices; unknown legacy choices remain opt-in. An explicitly unchecked shortcut during a manually reviewed current-user upgrade is removed only if the signed registered predecessor declared it and any remembered prior choice was not false. Verify the exact previous target, arguments, working directory and icon using canonical local paths (including Windows Shell 8.3 aliases). Bind removal to the original single-link regular file's Windows volume/file identity and SHA-256 while denying writes and replacement. Snapshot the verified bytes before deletion; rollback must never overwrite a foreign replacement. A missing or customized link is left alone; a same-name link is not proof of ownership. Machine-scope and CLI paths retain their prior contract.
- Relaunch deliberately uses the signed new app entry point with no copied arguments. It does not restore arbitrary window positions, focus, hidden/tray-only startup mode or unsaved RAM. An application with a special tray command such as `--tray` needs an explicit, app-provided restart contract before that mode can be promised; copying arbitrary previous arguments is not that contract.
- Background command and PowerShell helpers use Windows CREATE_NO_WINDOW; stdout/stderr, timeout and process-tree cleanup remain captured. The pre-UI silent WebView2 bootstrapper uses the same console-free process constructor. Genuine app launches, Explorer/browser UI and elevation consent remain visible. The explicit CLI and first-install wizard still have their own flows. Native VM validation of the full update path is required before this draft is released.

Everything the maintainers and agents working on AppWrap learned the hard way,
collected across the v1.9.0, v1.10.0 and v1.11.0 cycles (December 2026). Purpose: so
nobody else has to rediscover these. Facts that are verifiable in-tree cite
file paths; process lessons cite the runs/PRs where they happened.

Companion reading: `AGENTS.md` (how to use AppWrap), `docs/VERIFICATION.md`
(release evidence per version), `docs/RELEASE-SIGNING.md`, `docs/MCP.md`,
`docs/DRY-RUN.md`, `packaging/README.md`.

## Optional ribbon window for the Studio MSI

Keep the [standard MSI](../packaging/STANDARD-MSI.md) available separately.
On Windows 11 x64, open `AppWrap-v<version>-x64-Ribbon-Setup.exe` as the
current user with WebView2 installed. Close Studio, review the desktop shortcut
choice and select **Install**. Setup checks its embedded MSI before handing it
to Windows Installer. It never starts Studio automatically. To remove that
exact installation, open the same EXE again and select **Uninstall**. The bow
travels in reverse. Removal keeps projects, preferences and recovery data.
Windows Settings still uses Windows Installer directly, without the ribbon.
Use the standard MSI for unattended deployment. The wrapper accepts no arguments.

Cancel before confirmation closes the window. During a change, cancellation
asks Windows Installer to stop. Wait for its final result. Exit code 1602
means cancelled, 0 means success, 3010 requires a restart and 1641 indicates
that Windows Installer initiated one. Setup stages its own MSI in a unique
folder under `%LOCALAPPDATA%\Temp` and reports cleanup problems.

### Build offline

Use Python 3.11+, the locked Rust MSVC toolchain and cached dependencies.
Supply the full reviewed MSI source commit, the verified MSI and WiX executable
digests, and a new output folder outside the checkout. The MSI directory must
contain the matching `build-receipt.json`. For an abbreviated staging receipt
also supply the matching `stage-receipt.json` in that directory.

~~~powershell
python scripts/build_ribbon_setup.py --msi-dir $msiDir --msi-sha256 $msiSha `
  --source $msiCommit --wix $wix --wix-sha256 $wixSha --out-dir $newOutput
~~~

The script verifies MSI tables, product identity and payload hashes, then
builds the wrapper with Cargo offline. Add `--profile dev` for local checks
or `--target-dir $cache` to select the Cargo output directory.
`ribbon-receipt.json` records the source revision, worktree state, tool and
package identities, profile and wrapper hash. Review that hash separately.
The builder does not sign, install, publish or qualify the executable.

### Prepare the next download

On a reviewed, unpublished commit, the manual staging workflow has an optional
`ribbon_preview` check. It builds a separate qualification artifact from the
exact staged MSI. It does not add the EXE to the published file list.

List the verified Ribbon Setup first for interactive installation. Keep the
plain MSI as a separate download for unattended installation. Use the same
unchanged MSI inside and outside the launcher. Keep the PortableApps and
Sample downloads separate.

Before publication, record both SHA-256 values. Test the exact wrapper and
MSI in a disposable Windows 11 x64 guest. Keep any untested case open.
Do not add files to an existing tagged release to make this change.
Run `node --test scripts/test-ribbon-setup.mjs` for UI contracts and use a
disposable Windows account to verify real install, cancellation and removal.

## Draft: Classic Desktop House Style

- Studio, Setup, and Uninstall use the same surface and control tokens in `ui/house-theme.css`. Raised buttons have visible edges. Fields have a recessed edge. The built-in style follows the Windows light or dark setting. Setup also accepts an explicit light or dark mode from the package manifest.
- Studio can still read local JSON themes and local CSS. JSON preferences stay in Studio. CSS lasts for the current session. Neither can change a generated Setup or Uninstall window. A Windows accent can add a decorative line. It does not set action text, trust text, or focus colors.
- Run `node scripts/test-installer-layout-browser.mjs` to exercise the generated wizard at normal and reduced logical viewport sizes. It checks stable panel and action geometry, real pointer hit targets, keyboard focus, scrollable package options, informational and required licenses, and safe Exit behavior. Set `APPWRAP_CHROMIUM` and `APPWRAP_PLAYWRIGHT` if needed. A browser fixture is not a native WebView2 install test.
- Before distributing a generated Setup, open the exact EXE in Windows at a normal and constrained viewport, then complete the GUI flow using a disposable profile. A CLI install or manifest validation does not cover layout, navigation, or the visibility of launch and startup options.
- Run `node scripts/test-house-theme-browser.mjs` with Chromium and Playwright Core. If they are not on their usual paths, set `APPWRAP_CHROMIUM` to the browser executable and `APPWRAP_PLAYWRIGHT` to the Playwright Core package. Set `APPWRAP_THEME_EVIDENCE` to a new folder to save screenshots. The test opens only the shipped UI files and uses test responses, not a real package.
- Browser checks cover light, dark, forced colors, focus, the native progress fallback, and custom themes. Before release, also check the actual Windows 11 WebView2 windows at normal and increased display scale. Test a Windows contrast theme, keyboard navigation, and assistive technology. Browser screenshots do not prove those native checks.

## Draft: Interactive Uninstall Window

- Both Windows Settings entries still use the silent uninstall command. The opt-in `--uninstall-ui` mode accepts only the exact registered, signed uninstaller for the default per-user installation. It does not install WebView2 or request elevation.
- The window has a separate command handler. It displays the target, but cannot choose an app, path, or scope. The existing uninstall controller checks ownership again after the user confirms. Cancel before confirmation does not start a removal. Close is blocked while removal runs.
- Progress is indeterminate until the runtime verifies the file list. The reverse ribbon uses the count of files removed from that list. It stops before the end while Windows cleanup runs. Only a successful uninstall result can show completion. The progress channel sends no file paths and does not change the silent command's output.
- Qualify the window on Windows 11 with a signed disposable installation. Check cancel, success, refusal, and the window close button during removal. Check that uninstall from Settings and the quiet command still open no AppWrap window. Test the missing WebView2 fallback and the refusal of copied, stale, or mismatched uninstallers. Synthetic tests do not replace these checks.

## Draft: Studio save and build recovery

- The original #73 branch cleared the dirty flag when a save completed, even if the author typed after the save started. Another blank project could also inherit the previous project's output and signing paths. The headless UI tests use controlled command completion to verify the earlier save and later draft separately.
- Recovery IDs belong to editing sessions, not paths. Do not clear all drafts for a project on Save. In particular, two Studio windows can make independent edits from the same saved version. A moved project is a conflict, not a silent recreation.
- On Windows, Save keeps the file displaced during replacement until AppWrap checks both files. If a check fails, keep the draft and the file in its unique `.appwrap-recovery-*` folder beside the project. Show the path in Studio. After an interruption, check this folder manually; the recovery screen does not list these copies. Do not restore a file over the project path because another file can be there. This is not compare-and-swap.
- Before release, use the desktop app to repeat the save on Windows 11. Check restart after an interrupted save, a full disk, and a drive that disconnects. Check that redirected or removable project folders either keep the original and the draft or fail without changing a file outside the selected project path. A synthetic process exit does not prove these conditions.
- Treat a journal from another process as an unknown outcome, not proof of a crash. Do not delete files based on a process ID and a filename prefix. The launch report is read-only.
- The compiler previously replaced its EXE before it tried to publish the matching record. A blocked record path could report a failed build after changing the EXE. Now it prepares and backs up the record first, serializes the commit per output, and restores the earlier record if the EXE cannot be replaced. Do not clear the publication lock on an incomplete restore. Verification of interrupted builds on a real Windows guest, including full disk, disconnected drive, and sudden power loss, is still required.

- The compiler test `interrupted_publication_retains_evidence_and_refuses_to_guess_on_retry` stops a child after the old record backup, after the new record replacement, and after the new installer replacement. It uses only generated, signed fixtures and stops without Rust cleanup. The live pair is old and valid at the first stop, mismatched at the second, and new and valid at the third. Untouched backups and staged files explain each state; a retry must preserve them and refuse to publish while the lock remains. Never use a live record as proof without comparing its installer hash. This is compiler process-exit evidence, not Studio UI recovery, full-disk, drive removal, or power-loss evidence.

## Unreleased: read-only install-record check

- `installed-status` reports completed version and scope only when the expected receipt and journal agree. Report dual scope separately. A missing, invalid, interrupted, mismatched or linked record must not become a confirmed install. Never open the app path or absolute filenames found inside a record.
- This branch does not verify signatures, files, Windows registration, permissions, update eligibility, or completeness of the installer cache. Do not make it accept uninstalls or hand it to the MCP command handler.
- Keep the command ahead of the normal logger: check-only must not create a local diagnostics folder, start an app, or require elevation. Native subprocess tests redirect both AppWrap state roots into their own synthetic folders and compare the output and unchanged files.

## Unreleased: PortableApps folder review

- The PortableApps command reads only the selected folder's bounded AppInfo declaration and uses file metadata for launcher and project-file presence. Do not open launcher or installer settings to guess how custom scripts work. Never read the Data tree during this check. Supported encodings here are UTF-8 and UTF-16 LE with BOM; duplicate reviewed keys block interpretation.
- Compare the four numeric package-version fields, not the display version. A different app ID may install alongside the old copy; a case-only change also needs review. Command success means a report exists. It does not verify a launcher binary, embedded icon, compatible upgrade, or installed data.

## Unreleased: NSIS script review

- [PR #75](https://github.com/SeanShaffer88/AppWrap/pull/75) adds a bounded static reader in `crates/importer/src/nsis.rs` and a new optional `nsis_review` field in the version-1 import report. Normal NSIS preview exits with 6 (manual work). If the script uses unsupported behavior, it exits with 7 (blocked) and still returns the review. Neither state produces a manifest. Do not treat either as a shell failure without reading the report.
- Read only the source text the developer selects. Do not compile it, open file references, expand variables, read includes, or interpret macros. `preceding_out_path` is a script declaration, not a resolved destination. Clear it on unknown instructions, since a jump or function call may change the effective folder. Reports omit command arguments and bound file size, line length, nesting, and inventory size.
- Keep `docs/MIGRATION-ASSISTANT.md` aligned with the CLI. The command line supplies JSON. At the initial NSIS merge the generic MCP command did not allow `import`; #78 now returns read-only import reviews. Do not advertise Studio import or a full conversion.
- Verification: 104 local Windows library tests, strict Clippy for both changed crates, format, and both GitHub Linux and Windows Rust check runs passed for `d9e6e9b`. The Windows command reviewed two unchanged [NSIS examples](https://github.com/NSIS-Dev/nsis/tree/a96303eae3115221471bb127fa916a13d8bf9ecd/Examples) as text. Both identified one direct file reference, blocked automatic conversion, and left the original SHA-256 unchanged. No installer or script was run in these tests. This does not qualify installed-app migration, the native Windows lifecycle, or the PortableApps builder.

## Unreleased: WiX, MCP, and source-folder scans

- [#77](https://github.com/SeanShaffer88/AppWrap/pull/77) adds review of one UTF-8 WiX source file with the v4 XML namespace. Directory IDs are declarations, not resolved install paths. Do not link fragments, expand variables, load extensions, or run installer actions in the reader. Omit the inventory when conditional branches would mix alternatives. The pinned WiX UI sample exposed two directories, one feature, and one direct file reference without changing its bytes.
- [#78](https://github.com/SeanShaffer88/AppWrap/pull/78) returns the JSON report through MCP for outcomes 0, 6, and 7. On this route accept only the selected source and optional `--from` and `--root`. Do not discard valid findings on a nonzero review exit. Keep writing reports or drafts an explicit separate CLI action. A native Windows stdio check passed, including the blocked report and refusal to save a file through MCP.
- [#79](https://github.com/SeanShaffer88/AppWrap/pull/79) counts each entry and stops rather than returning a partial result at the file, entry, or depth limit. Windows reparse entries are not visited. The launch file is a suggestion only. A disposable NTFS test confirmed the junction count, unchanged input bytes, and no automatic choice with two launch candidates.
- All four GitHub checks for each of #77, #78, and #79 passed on the reviewed trees. The merged trees match those trees. This is not qualification for an installed-app upgrade, rollback, or general-purpose PortableApps build.
- Do not merge [#80](https://github.com/SeanShaffer88/AppWrap/pull/80) until uninstall protects files that are not part of the package. The fresh signed fixture does not cover user files inside the install folder. A successful fresh test must not override this hold. Exact ownership evidence and conservative cleanup are needed for current and older installations. Keep AppWrap's native all-users and published-predecessor checks separate.

## Unreleased: Setup review and install controls

- In a Windows 11 test without the separate C++ runtime, the signed Setup opened and reached Ready to install. Install did not change the fixture. The same UI read controls from the Location screen after it had removed them. Simulate on Welcome failed for the same reason.
- Save the location and launch choice before leaving Location, and collect review approvals only where the controls exist. Check that Ready displays the same location sent to Rust. Retain an explicit custom location on scope change; recompute an untouched default. Simulate uses defaults and does not carry over approvals.
- The JavaScript test checks what reaches the desktop command. It does not verify a native lifecycle or make the exact public 1.13.0 package safe to upgrade.

## 1. Repository & workflow basics

- The session/development branch is fixed for the session
  (`arena/<id>-appwrap`); it is recreated from `main` each cycle and merged
  via PRs. Do not switch branches, do not rename it, do not push anywhere
  else. PR #63 merged v1.9.0 work, PR #64 merged v1.10.0 work.
- Merge strategy is `--merge` (merge commits), and the release tag is always
  created on the merge commit, never on the branch head.
- When committing, `git add` explicit paths. Never commit
  `devtools-portableapps-appwrap-lessons.patch` (local scratch). Never
  `git add -A`.
- `.gitattributes` forces `*.ps1`/`.cmd`/`.bat` to CRLF and everything else to
  LF. Git will print "CRLF will be replaced by LF" warnings — they are
  expected and harmless.
- Version bumps touch **all three**: `Cargo.toml` (workspace version),
  `Cargo.lock`, `src-tauri/tauri.conf.json`. Release workflows hardcode the
  version (tag filter, artifact paths, `--version` args, asset names), so
  every new release needs its own `release-vX.Y.Z.yml` derived from the
  previous one — bump *every* occurrence (`grep -n <old-version>` on the
  workflow before pushing) and check `.github/workflows/sign-release.yml`
  comments that enumerate unsigned versions.

## 2. CI: GitHub Actions traps (Windows runner)

### 2.1 Reading results

- `gh pr checks` can report "no checks reported on the branch" even while
  checks exist. Use `gh run list --branch <branch>` + `gh run view <id>` +
  `gh api repos/<repo>/actions/runs/<id>/jobs` for the truth.
- `gh run watch <id> --exit-status` exits 0 even when jobs fail — do not
  trust its exit code; always read per-job `conclusion` from the jobs API.
- `gh run view --log-failed` and `gh api .../actions/runs/<id>/jobs/<job>/logs`
  die with EOF in this sandbox, and `gh run download <id>` for artifacts dies
  the same way (the artifact blobs are unreachable too). The only reliable
  failure signal is `check-runs/<job-id>/annotations`.
- Each `::error::<line>` in a step becomes one annotation. Multi-line
  messages get split into one annotation per line; annotations truncate long
  lines. Percent-encode `%` (`%25`) and newlines (`%0D%0A`) manually like the
  existing "Upload Windows diagnostics" steps do.
- **Every failable workflow step should dump its output tail as `::error::`
  lines.** The `Portable launcher lifecycle` step is the template. The smoke
  step was fixed to do this in PR #64; without it, a failure was an invisible
  exit 1.

### 2.2 PowerShell in workflow steps

- `$LASTEXITCODE` is set **only by native commands**. Invoking a `.ps1` with
  `&` never sets it; at fresh session start it is empty, and
  `$null -ne 0` is true — so `$smokeExit = $LASTEXITCODE` made the smoke step
  fail *deterministically with an empty diagnostics file, even when the
  script passed*. Check script success with `$?` after capturing output
  (`$out = & ./script.ps1 ... 2>&1; if (-not $?) { throw ... }`), exactly like
  the portable-launcher lifecycle step.
- Unhandled exceptions inside the called `.ps1` propagate to the step's
  `catch`; `try/finally` in the script still runs. Use `$_ | Out-String` in
  the catch and `Set-Content` the combined output, then `Write-Host` it —
  information-stream (`Write-Host`) lines are *not* captured by `2>&1`.

### 2.3 Run approval and ordering

- PR-triggered runs can arrive as `action_required` and refuse to start.
  Approve explicitly:
  `gh api -X POST repos/<repo>/actions/runs/<id>/approve`
  (both v1.9.0 and v1.10.0 PRs needed this).
- The `Format workspace` bot (`format-workspace.yml`, `contents: write`)
  auto-commits and pushes `cargo fmt` fixes to the branch as soon as a
  non-conforming commit lands. Always `git pull` (fast-forward) after CI
  starts if a format job ran, otherwise the next push is rejected.
- **A literal `[skip ci]` anywhere in a commit message — even in prose —
  skips every workflow for that push** (and for PR runs of the same commit).
  Do not write the token itself, even to describe it; GitHub does not care
  about context. (Cost: the v1.10.0 notes/docs push triggered zero runs;
  spotted because `gh api .../commits/<sha>/check-runs` showed `total: 0`.)
- `linux-core` cannot compile the Windows platform adapter
  (`crates/runtime/src/platform/windows.rs`); only the `windows-workspace`
  job can. Windows-only breakage hides behind green Linux for hours.
- Node 20 deprecation annotations on all actions are benign (runner forces
  Node 24).

### 2.4 What the Windows jobs actually run

`rust-checks.yml` windows-workspace: fmt/clippy/tests, MSVC build of
`appwrap` + `appwrap-portable-launcher`, CLI/MCP stdio smoke
(`scripts/test-cli-mcp.ps1`, ids 1–12), portable launcher lifecycle smoke
(`scripts/test-portable-launcher.ps1` + compiled job fixture), a11y/contrast
gates, `scripts/test-portable-packaging.py`. `linux-core`: fmt, clippy,
tests. The release workflow re-runs the CLI/MCP and launcher lifecycle
checks against the *tagged* source before building anything.

## 3. Bugs found in the v1.10.0 cycle (root causes and fixes)

### 3.1 `safe_join` required the root to exist (the big one)

Symptom: `install_app` dry-run over MCP failed on CI with
`I/O error: The system cannot find the path specified. (os error 3)`
(exit 1) on a *fresh* Windows runner.

Root cause: `archive::safe_join` (crates/core/src/archive.rs) called
`root.canonicalize()` unconditionally. `canonicalize` fails with
ERROR_PATH_NOT_FOUND when the path does not exist. In a dry-run,
`DryRunExecutor` never creates `%LOCALAPPDATA%\AppWrap\State\<app>\Staging`
(or the destination root), so every dry-run install crashed before printing
its summary. On developer machines it passed because a real install had
created those directories long ago.

Fix: when the root does not exist, fall back to **lexical normalization**
(`.`/`..` folded textually, no filesystem) for the containment prefix check.
When the root exists (live installs), behavior is byte-for-byte identical
to before. `validate_archive_path` already rejects `..`, absolute paths,
backslashes, and colons, so the lexical check is equally sound. Added
`safe_join_accepts_missing_root` unit test. (commit 3d93023)

**Rule: any `canonicalize`/`metadata`/open in a code path that may receive a
not-yet-existing directory is a dry-run landmine. `.exists()` guards, lexical
fallbacks, or dry-run-safe executors only.**

### 3.2 Smoke step always reported failure (empty diagnostics)

Symptom: after 3.1 was fixed, the same step failed with
`Process completed with exit code 1.` and zero `::error::` annotations.

Root cause: `$smokeExit = $LASTEXITCODE` after `& ...ps1` — `$LASTEXITCODE`
is null for script invocations; `$null -ne 0` → forced failure with an empty
file. Fixed the step to capture output and check `$?`, mirroring the
lifecycle step; on failure it now logs and dumps tail-30 as `::error::`.
(commit 843e82c)

### 3.3 `Error::Io` did not carry its path

Symptom: `I/O error: The system cannot find the path specified. (os error 3)`
with no location — cost several hours of guessing.

Fix: `#[error("I/O error: {source} (path: {})", path.display())]` on
`Error::Io`. This is how the `Staging` path was finally named. Keep `.context(path)?`
in place everywhere; an empty path now prints as `(path: )`. (commit 65b13bd)

### 3.4 Install dispatch propagated a log-write failure

`logger.write("info", ...)?` in the `install` dispatch meant a `run.log`
write failure aborted installs. Logging is now best-effort there
(`let _ =`). (commit 65b13bd)

### 3.5 MCP `install_app` did not forward the signing key

The compiled test installer has `require_payload_signature = true`
(core/manifest.rs default). `scripts/test-cli-mcp.ps1` passed `trusted_key`
for verify/inspect but not for install; fixed in ps1. Separately confirmed
`crates/cli/src/mcp.rs` forwards `trusted_key` → `--trusted-key` for
`install_app` (it does). Note: `load_installer` merges
`manifest.security.trusted_public_keys` into the caller-provided key set, so
manifest-pinned keys work without flags.

### 3.6 Annotations fragment multi-line messages

When surfacing PowerShell exception text with embedded JSON newlines, the
annotation API returns one annotation per line, each capped. Read them in
order and reassemble mentally; the message text ends at `(os error 3)` /
`(os error 3) (path:` etc. Partial JSON fragments are expected.

## 4. Codebase traps (Windows runtime)

- Install path io-surf: everything must be dry-run tolerant because
  `DryRunExecutor` performs **zero** disk writes (it only records
  `PlannedAction`s; pacing via `PACING_PER_ACTION`; evidence is
  `InstallSummary.planned_actions`). Today the remaining real fs touches are:
  `installer.is_file()`, overlay/reader open of the installer file,
  `.exists()` guards (journal, receipt, root), `fs::metadata(current_exe)`,
  `safe_join` (now fallback-safe), and the run log (best-effort).
- Operation order in `install()` (crates/runtime/src/installer.rs):
  validate → `ExecutionMode::for_request` (dry-run if `--dry-run`/`simulate`)
  → load/verify installer → trust check → resolve paths → acquire named
  mutex (`Global\`/`Local\AppWrap.<id>.Install`) → journal load-or-new →
  **write journal** → integration snapshot → extract → integrate → custom
  actions → receipt → ARP → telemetry (**live only**). Dry-run short-circuits
  all writes through the executor.
- `InstallJournal::load` and `load_validated_receipt` are
  `.exists()`-guarded — fresh machines are fine.
- `TelemetryStore::new` is skipped only when `dry_run`; `Enabled` means
  `opt_in && local_only` (core/telemetry.rs). The CLI `telemetry status` JSON
  hardcodes `local_only: true` and derives `enabled` from
  `matches!(action, "enable")`, so status always reports
  `enabled: false` — a known wart; don't trust the field without checking
  the source.
- `default_install_root(PerUser)` = `%LOCALAPPDATA%\Programs\<app-id>`;
  state = `...\AppWrap\State\<app-id>\` (journal, receipt, logs, Staging,
  Versions, ShortcutBackup). Receipts bind `install_root`; mismatch or
  existing unreceipted folder aborts (by design).
- `CreateMutexW` per app id — running a second installer for the same app id
  fails with "already running", not a crash.
- PerMachine scope without elevation fails closed with `elevation_required`
  (exit code 5 headless; `APPWRAP_HEADLESS=1` suppresses UAC relaunch).
- Registry: dry-run probes return `Ok(None)` by design; live probes use
  winreg. Snapshot restore is only wired for the live path.
- Shortcut paths are resolved lexically (never created eagerly) —
  `USERPROFILE\Desktop`, `%APPDATA%`/`ProgramData` StartMenu/Startup.
- `ensure_uninstaller` copies `current_exe` → dry-run only does
  `fs::metadata`, safe.
- `preview(...)` errors are swallowed with `.ok()` — intentional.
- CLI→MCP contract: `appwrap.exe --cli <cmd> --json ...`; errors print
  pretty JSON `{"error":{"code","message","exitCode"}}` on **stderr**;
  non-zero exit is re-wrapped by the MCP layer into
  `{code,message,data:{command,exitCode,stderr}}`; `redact_diagnostic`
  replaces exact secret **values** (never patterns) — never paste secrets
  into arguments.
- MCP stdio: newline-delimited JSON-RPC 2.0; `initialize` →
  `notifications/initialized` → `tools/list` / `tools/call`;
  `appwrap_command` is an allowlisted escape hatch over COMMANDS;
  every tool schema has `additionalProperties: false`; tools call out
  through `execute_cli` with 1800s timeouts for mutating ops (60s otherwise),
  capped stdout/stderr readers, and `taskkill.exe /T /F` on timeout.
- **The MCP tool list, the dispatch arms, and the required-tool list in
  `scripts/test-cli-mcp.ps1` must stay in sync** (32 tools each today).
  Audit with a regex over `fn tool_definitions()` + the ps1 required list.
- `--help` output is user-facing documentation; keep `sandbox` listed as the
  alias of `preview` (it is).

## 5. Release pipeline end-to-end

1. Bump `Cargo.toml`, `Cargo.lock`, `src-tauri/tauri.conf.json`.
2. Add `release-vX.Y.Z.yml` (copy the previous one; update `on.push.tags`,
   every `--version`, artifact paths, asset names, verification references).
   Repoint the packaging tests at the new workflow; update
   `packaging/RELEASE-NOTES.md`, `packaging/README.md`, README,
   `docs/RELEASE-SIGNING.md` unsigned-version comment,
   `.github/workflows/sign-release.yml` comment.
3. Open PR; CI must be green (format, linux-core, windows-workspace).
   Explicit user confirmation is required before tagging/publishing —
   always, even after green CI.
4. Merge with `--merge`; note the **merge commit SHA**.
5. `git fetch origin main`; create annotated tag **on the merge commit**:
   `git tag -a vX.Y.Z -m "..." <merge-sha>`; `git push origin vX.Y.Z`.
   The workflow hard-fails a tag that doesn't match the checked-out commit.
6. **Pre-create the draft release** (see 5.1) — the workflow's first `gh`
   call is `gh release view vX.Y.Z` and dies with
   "release not found" otherwise, surfacing only as
   "Process completed with exit code 1." with no artifact and no detail.
   `gh release create vX.Y.Z --draft --title "AppWrap vX.Y.Z" --notes "..."`.
7. The tag push runs the tag-guarded workflow: verify tagged source → Tauri
   capability/feature asserts (`custom-protocol`, capability permissions) →
   MSVC build → CLI/MCP smoke → portable launcher lifecycle → pinned
   PortableApps.com Installer (SHA-256 checked) → WebView2Loader.dll staged
   (Authenticode-valid, pinned NuGet version) → `package_release.py
   --version X.Y.Z` builds Setup + Portable + Sample, verifies all overlay
   signatures in-pipeline (any failure aborts) → exactly-three-assets
   publish (unexpected assets are deleted) → SHA-256 appended to the notes →
   `--draft=false --latest`.
8. Run the read-only verifier: `gh workflow run verify-release.yml -f
   release_tag=vX.Y.Z -f expected_setup_sha256=... -f
   expected_portable_sha256=... -f expected_sample_sha256=...`.
9. Record the hashes in `docs/VERIFICATION.md` (append a section for the
   version; the v1.9.0 section is the template).

### 5.1 The draft-release trap

The publish step assumes a draft release `vX.Y.Z` already exists. v1.10.0's
first tag run failed at
"Publish exactly three assets" with only the bare annotation — no draft had
been created. Creating the draft and re-running the failed job
(`gh run rerun <id> --failed`) completed the release with zero other changes.
Fix for future releases: create the draft **before** pushing the tag (or have
the workflow create it — see §7).

### 5.2 Signing model

- Overlay payloads are Ed25519-signed with the release key (DPAPI-protected
  key file referenced via `--signing-key`); verification is embedded in
  `package_release.py` and `verify_release_installer`.
- Authenticode: **none** — deliberately not available; all release assets
  ship unsigned and this is documented everywhere it matters. Do not
  "fix" this by fabricating signatures.
- `verify-release.yml` accepts `require_authenticode` only for future use;
  leave it `false`.

### 5.3 Asset contract (v1.10.0+)

Exactly three assets: `AppWrap-vX.Y.Z-x64-Setup.exe`,
`AppWrap-vX.Y.Z-x64-Portable.paf.exe`,
`AppWrap-vX.Y.Z-x64-Sample-Setup.exe`. The publish step deletes any
unexpected asset and fails if the set doesn't match; the release notes must
list all three hashes; `verify-release-assets.ps1` and `verify-release.yml`
verify all three. The sample is the inert `packaging/sample/`
demonstration (MIT license, required `core` + optional `extras`, four small
text files, finish actions = open folder + project URL, id `appwrap-sample`).

### 5.4 Development notes are enforced by the workflow

- Before packaging, the release workflow fails unless
  `docs/DEVELOPMENT-NOTES.md` exists and mentions the release version
  (`Verify development notes cover this release`). No notes, no publish.
- After publishing, `Record release in development notes` appends a dated
  release record (run URL, tag, commit, the three asset SHA-256 digests) to
  the same file and pushes it to `main` with `[skip ci]`. If the push is
  rejected (branch protection), it opens a `release-notes/vX.Y.Z` PR instead;
  the release is never failed over notes bookkeeping.
- Every release PR must therefore carry its notes section **before merge** —
  the gate enforces it at tag time. When preparing a release, update this
  file in the same PR as the version bump.

## 6. Testing & verification inventory

- `python scripts/test-portable-packaging.py` — 12 packaging tests
  (two-asset pre-v1.10.0 mode retained for old workflows).
- `scripts/test-cli-mcp.ps1` — MCP stdio end-to-end: initialize, tool
  discovery (all 32 names), scan, structured error, keygen, compile
  (ui/examples/minimal.toml + keygen'd trusted key), signer/receipt
  verification, check_environment, inspect_installer, telemetry_status,
  **dry-run install_app**, EOF shutdown.
- `scripts/test-portable-launcher.ps1` — launcher lifecycle incl. job
  objects (compiled fixture `scripts/fixtures/portable-job-fixture.rs`).
- UI suites: linkedom harness + a11y/contrast gates; cannot run
  Chromium/WebView2 here.
- No local Rust toolchain in this sandbox — all compilation is via CI.
  Batch related changes into single commits and re-read diffs before pushing.

## 7. Sandbox-specific limitations (and workarounds)

- Log/artifact downloads die with EOF; diagnostics must travel via
  `::error::` annotations (see §2.1) or a re-run with more logging.
- Artifact paths/hashes are not visible from here; trust the workflow's
  own verification steps instead of re-checking downloads.
- `gh` works for git/PRs/releases/dispatches; the git-over-https remote is
  pushable but never reachable for raw downloads.
- Outbound network is allowlisted: github.com, codeload.github.com,
  api.github.com, registry.npmjs.org, pypi.org, files.pythonhosted.org.
  NuGet/PortableApps downloads happen in CI, not here.
- Bash tool timeout ≤ 1800s; `gh run watch` a ~10-minute release is fine,
  but re-check conclusions via the API afterwards.

## 8. Standing decisions & user rules

- Release flow: explicit user confirmation **before** tag and before
  publish — every release, no exceptions, even with green CI.
- "The Drop here overlay is a different program — ignore it": never design
  around the dashed drop-target overlay badge; toasts stay bottom-right.
- GUI-only capabilities (file/folder dialogs, Explorer, Studio preferences)
  are desktop-only and intentionally absent from MCP; keep it that way.
- The sample demonstration installer is inert by design; it must never
  contain fake actions or hidden payloads.
- Never commit `devtools-portableapps-appwrap-lessons.patch`.
- Keep `AGENTS.md` and `docs/MCP.md` truthful after any tool/CLI surface
  change — agents integrate against them verbatim.

## 9. Open items / follow-ups

- Pre-create draft releases before tag pushes (or teach the publish step to
  create the draft when missing) — removes the v1.10.0 failure mode.
- `telemetry status` JSON hardcodes `local_only: true` and reports
  `enabled` from `matches!(action, "enable")`; reconcile with
  `TelemetryStore::new` semantics.
- `Error::Io` now prints the path; callers that *don't* want paths in
  output should wrap or map — reviewed sites are fine.
- The publish workflow could create the missing draft itself (one `gh`
  call) instead of failing opaquely.
- No Windows 10/11 qualification beyond CI (real lifecycle: install,
  uninstall, upgrade, rollback, per-machine elevation). Treat all releases
  as automation-verified only.
- `docs/VERIFICATION.md` v1.10.0 section records the final hashes; keep it
  current per release.

## 10. The v1.11.0 cycle — the importer meets CI reality (December 2026)

AppWrap v1.11.0 adds the read-only Inno Setup importer (Migration Assistant) and hardens CrimsonInstall adoption. The cycle was dominated by CI failures that only surfaced *after* the code compiled, and every one was visible only through annotations — the failure-dump plumbing was the real fix.

- **The report must re-surface every computed finding.** `finalize()` built the `ImportReport` from preprocessor/parse findings only; converter findings (unknown `[Setup]` keys, registry hives, `[Run]`/`[Icons]`/`[Files]` handling) were computed and silently dropped. Every symptom was "ready" with findings that never reached the user. Fix: merge converter findings; assert in `unsupported_fields_are_never_silently_dropped` (PR #65). Rule: audit any summary/report type for *all* its writers.
- **`-eo pipefail` hides rust-test failures on Linux.** GitHub's bash runs `bash --noprofile --norc -eo pipefail`; a failing `cargo test … | tee log` kills the script at the pipeline, so the `if [ $? -ne 0 ]` dump never ran — Linux jobs failed with exit 101 and *zero* annotations for hours. Capture pipeline exit inside an `if` condition (exempt from `-e`) and dump the cleaned tail as `::error::` lines. Windows (pwsh, no `-e`) had the sibling bug: its block regex matched literal `^error` but rustc output is ANSI-colored; strip ANSI (`CARGO_TERM_COLOR=never` helps too) before matching.
- **Stable-vs-unstable boundary check is not optional:** `str::as_str` is unstable (`str_as_str`, rust-lang/rust#130366) — `Text.trim_matches(...).trim_end_matches(...).as_str()` compiled in no one’s head; `strip_prefix/starts_with` on `String` receivers hit `string_pattern` the same way. Grep every `Pattern`-taking call with a non-literal receiver.
- **Tuple arity drift:** pushing `(active, parent, condition, else_seen)` into a stack typed for 3-tuples then reading `frame.3` produced E0308/E0609 — one writer, one reader, two authors. Update both together; the type checker catches only the push side when inference picks the wrong arity.
- **Windows canonical paths are verbatim.** `fs::canonicalize` returns `\\?\C:\…` on Windows; a canonical root and a lexically-joined project directory never share a `Prefix` component, so every payload source was reported as escaping the root. Canonicalize *both* sides before component-wise comparison (or normalize away the verbatim prefix on both).
- **Log strings lie less than exit codes:** always cross-check the failed step name and the failing crate/test from the check-runs jobs API — exit codes repeat across causes; step names do not.
- **A one-character typo blocks real-world projects.** The `[Setup]` arm `ArchitecturesInstallIn64BitMode` was misspelled (`…installlin…`), so every real fixture was flagged unknown. Compare fixture-derived key strings bytewise, not by eye.
- Release mechanics for v1.11.0: version bump across `Cargo.toml`, `Cargo.lock`, `src-tauri/tauri.conf.json`; new `release-v1.11.0.yml` derived from `release-v1.10.0.yml` (every occurrence rewritten, packaging tests repointed); `packaging/RELEASE-NOTES.md` rewritten; notes updated in the same PR; PR #65 merged at `6c44ce0`; release follows the §5 pipeline (tag on the merge commit, draft pre-created, publish, verify-release.yml, VERIFICATION.md hash record).

Release record: see the bottom of this file — the v1.11.0 release workflow appended `## v1.11.0 release record (auto-generated by the release workflow)` after publishing.

## v1.11.0 release record (auto-generated by the release workflow)

- Published 2026-12-09; run https://github.com/SeanShaffer88/AppWrap/actions/runs/48415602598; tag v1.11.0; commit edf82d2bbb36bdbc056a0e024716a56d9c1cd6c1.
- Assets: AppWrap-v1.11.0-x64-Setup.exe a4485c4f8641cc4af3fc634f456c764355a02f28609e42fe16c2c6a6bf5a99b4
- Assets: AppWrap-v1.11.0-x64-Portable.paf.exe 7c19d53181b505ecd7ae8de842c70752cd17414050b7b3197d5fd4be9c606435
- Assets: AppWrap-v1.11.0-x64-Sample-Setup.exe 1f04c0d0b2be5cbf409e350c7b592a19b834aa2846616e245227ae071a5d93bd
- Full evidence: docs/VERIFICATION.md (v1.11.0), packaging/RELEASE-NOTES.md.

## 11. The classic-chrome redesign cycle (December 2026, unreleased on this branch)

The studio shell was redesigned as an original, bespoke implementation in the
classic Install Creator property-sheet idiom — menu bar (File/View/Tools/Help),
icons toolbar, six tabs (Files, Wizard Texts, Window, Options, Uninstaller,
Build), and a status bar — after explicit direction to make AppWrap’s design
"look near-identical" to that GUI class while staying bespoke. No ClickTeam
code, icons, logos, or branding were copied; the reference screens were visual
references only. Practical lessons, so the next cycle does not rediscover them:

- **Backwards-compatible theme namespaces beat renames.** Preferences already
  stored `nord|dracula|catppuccin|light|custom` per computer. The redesign
  presents the same faces under themed names (Classic/Porcelain/Graphite/
  Mocha) via CSS alias selectors (`:root[data-theme="light"],:root[data-theme="porcelain"]`)
  instead of renaming anything, and `setTheme()` treats legacy values as valid
  aliases. The contrast gate parses the named token block by first matching
  the bare selector OR its alias list — when you add an alias, extend the
  regex, not the test’s expectations, or every aliased theme fails with
  "token block missing".
- **`display` on components defeats the `hidden` attribute.** Any component
  class that sets `display: flex/grid/block` overrides the UA `[hidden]`
  rule. `.installer-view` was fully visible (empty but present) in headless
  runs because of this; add a final guard block (`.installer-view[hidden],
  .ide-view[hidden], .dialog-backdrop[hidden], .tab-page[hidden],
  .subpanel[hidden], .ide-doc[hidden], .menu-popup[hidden] { display: none })`
  after every other rule.
- **New UI gates need the same plumbing as the old ones.** The inline Basic
  checklists work only because the markup's `data-req` ids are exactly the
  ids `requirementDefs` publishes (`app-name`, `version`, …) — the gate in
  `refreshGuide()` matches them by dataset and flips `[data-req]` /
  `[data-guide-count]` / `[data-guide-blocked]`. Markup-for-JS coupling by
  convention is fragile: verify by filling the fields in the real page and
  watching the counter move (the JSDOM smoke does this), not by eyeballing
  the HTML.
- **Headless Chromium was unavailable.** The Playwright CDN and the Electron
  release mirror both fail from this network (ECONNRESET / TLS reset), and
  `apt` cannot reach deb.debian.org; the Sparticuz chromium package is
  missing system libraries (libnss3/libnspr4). The JSDOM-based smoke
  harness (real `index.html` + both scripts, stubbed only for browser APIs
  jsdom lacks) is the interim verification for behavior and event wiring.
  Layout, reflow, 760 × 560 zero-overflow, and the installer view still
  need a real-Chromium/human pass before release; the docs are honest about
  that (docs/ui-layout.md).
- **JSDOM evaluates one `eval` for scripts that assume a shared global
  scope** — eval `studio.js` and `app.js` together (`studio.js;\napp.js`),
  not separately, or `app.js` boots without the globals `studio.js`
  defines (`$`, toast) and fails silently part-way. Also stub
  `Element.prototype.scrollIntoView` and `checkVisibility` before parsing.
- **Contrast gate compares against the *first* `:root{` block.** Adding a
  `forced-colors` block does not affect it; changing `--accent-text` for
  Graphite/Mocha to `#ffffff` was required to clear 4.5:1 on dark amber/blue
  fills. The high-contrast/forced-colors media block is required by the
  same gate.
- **Stale-id sweep is mechanical but mandatory.** Removed chrome left
  behind `$('mode-label')` in app.js (crashed on boot: null textContent),
  `install-scope`, `sidebar-toggle`, etc. The method: enumerate every
  `$('id')`/`getElementById('id')` in shipped JS, subtract static ids from
  index.html, subtract ids JS creates dynamically (installer steps, IDE
  receipts, first-run wizard), and explain or eliminate the residue — never
  delete on suspicion.

## 12. The v1.12.0 cycle — cutting a release for the classic redesign (December 2026)

The classic-chrome redesign (section 11) ships as v1.12.0. Process notes for
the release itself, beyond the v1.11.0 mechanics recorded in section 10:

- **Merges can silently drop changes that were supposed to be kept.** The
  `pull-requests: write` permission added to `release-v1.11.0.yml` in 526a203
  did not survive the merge `0fe9df4`: the file on main afterwards held the
  pre-526a203 blob (verified blob-by-blob with `git ls-tree`). Merge-clean
  does not mean content-preserved; after every release merge, verify the
  expected blobs on `origin/main`, not just that the tree builds. The new
  `release-v1.12.0.yml` carries the permission explicitly, and it is a new
  file, so the v1.11.0 tagged workflow remains untouched.
- **"No notes, no publish" is enforced by the workflow, and the failure mode
  is loud but late.** The verify step reads `docs/DEVELOPMENT-NOTES.md` and
  requires the string `1.12.0`; this file therefore documents 1.12.0 here.
  Keeping one section per release in the notes is not courtesy — it is a
  release gate.
- **Verification honesty is part of the artifact.** v1.12.0 ships the
  redesign with static gates (node --check, a11y, WCAG contrast including
  aliased theme namespaces, forced-colors block) and a JSDOM smoke harness
  (~44 assertions: first-run → layout picker, default tab, Basic-mode
  locking of Files/Build, checklist counters, menus, dialogs, theme
  switching, gated build). There is no real-Chromium layout measurement on
  this branch (the sandbox cannot download a browser) and no Windows pass;
  `docs/ui-layout.md` records exactly that, and the release notes repeat it.
  A release record without that statement would be claiming verification
  that never happened.
- **Release notes must describe this delta, not accumulate history.** The
  v1.11.0 notes were rewritten for v1.12.0 rather than extended; the
  importer content from v1.11.0 ships unchanged and is referenced, not
  re-announced.
- **The version bump is mechanical but complete:** workspace `Cargo.toml`
  (`workspace.package.version`), all nine `Cargo.lock` workspace entries,
  `src-tauri/tauri.conf.json` (`version` — plus `window title` set to
  `AppWrap Install Creator`), the About dialog in `ui/index.html`, and every
  `release-v1.11.0.yml`-era reference moved to `release-v1.12.0.yml` /
  asset names / `-ReleaseTag v1.12.0` in packaging tests, packaging/README,
  verify-release-assets.ps1, verify-release.yml, sign-release.yml (unsigned
  enumeration), AGENTS.md, docs/MCP.md and docs/RELEASE-SIGNING.md.
  VERIFICATION.md and prior release-notes sections stay untouched as
  historical record.

## 13. AppWrap Dark: the mockup replaces the classic chrome (unreleased redesign, same branch)

After section 12 was written, the user supplied two mockup screens (Files
page and PortableApps page for a project called "Northstar Notes") with the
instruction that the studio "should look like this" and that the
PortableApps Builder will be added later. The classic property-sheet chrome
described in section 12 was therefore replaced, not restyled:

- **Design language.** AppWrap Dark: near-black navy shell, lighter panel
  surfaces, hairline borders, rounded corners, amber `#e8a33d` accents,
  teal `#3ecfba` success. Bespoke; no third-party icons or branding.
- **Frameless window.** `tauri.conf.json` sets `decorations: false`; the
  title bar is DOM (`.window-chrome`) with the AppWrap cube logo, wordmark,
  project name (`#chrome-project`, synced from the manifest `name`), and
  minimize/maximize/close buttons. Window permissions
  (`allow-minimize`, `allow-toggle-maximize`, `allow-unminimize`,
  `allow-start-dragging`) were added to `src-tauri/capabilities/appwrap.json`.
  Drag region covers the header; buttons carry their own hit areas.
- **Files page.** The scan renders a collapsible tree; selecting a file
  fills the File options panel (destination token, file name, role →
  `main_executable`, source folder, teal "File found."). Destination edits
  rewrite the `[[files]]` destinations in the definition itself, so the
  TOML/JSON editor stays the single source of truth.
- **PortableApps.** Tab is present but inert: fields are disabled
  placeholders, the wizard mock is an inline SVG illustration, and the
  builder is not implemented. PAF/Both segmented buttons are disabled in
  the output dock. Shipping a preview would have meant shipping a liar.
- **Builtin themes collapsed to one.** Classic/Porcelain/Graphite/Mocha
  were removed as built-in choices; stored legacy values still open the
  studio; Theme JSON/CSS loaders remain for per-user restyling. The
  contrast gate was re-baselined on the dark tokens.
- **Verification.** Same honest envelope as section 12: node --check,
  a11y gate, AA contrast gate (re-baselined), forced-colors block, JSDOM
  smoke (~60 assertions). Still no real-Chromium pass; still no Windows
  pass; `docs/ui-layout.md` records exactly that.
- **PR #68** was opened against the classic-chrome design and retargeted
  in place; its title and body were updated to describe AppWrap Dark. The
  release must not ship from `e1a642e`.

## v1.12.0 release record (auto-generated by the release workflow)

- Published 2026-12-10; run https://github.com/SeanShaffer88/AppWrap/actions/runs/48438163703; tag v1.12.0; commit a2660a84d55d8f367fe8529394bc48ca0135c202.
- Assets: AppWrap-v1.12.0-x64-Setup.exe 2ffb9731d23a7ef0f4dd508d19e2c589ad875befda46b0d3182c3a0a80263d62
- Assets: AppWrap-v1.12.0-x64-Portable.paf.exe 6dffa3387789b80604c752579cef2b15f183b9bf46ca770f37555b9ddd4b3f5b
- Assets: AppWrap-v1.12.0-x64-Sample-Setup.exe f0107851220aa1e9cc1dee94e3067288a2ed5728ae41055945a262c08d97be12
- Full evidence: docs/VERIFICATION.md (v1.12.0), packaging/RELEASE-NOTES.md.

## v1.13.0 release — classic wizard rework ships

- v1.13.0 publishes the Classic Desktop wizard redesign (§14 and §13-era
  history retained): caption bar + classic menu bar (File/View/Tools/Help) +
  compact toolbar; left "Setup stages" navigation (Project, Files,
  Installation Options, Appearance, Welcome & Text Pages, Shortcuts,
  Uninstaller, Build & Test, inert PortableApps preview); right work area;
  bottom strip with the wizard footer (Back/Next/Cancel — "Build installer"
  replaces Next on Build & Test), the output dock, and the recessed status bar.
- Payload semantics unchanged relative to v1.12.0; v1.13.0 is a design
  release and is published without Authenticode (no certificate is available);
  the Setup and Sample overlays use Ed25519. Release notes:
  packaging/RELEASE-NOTES.md (v1.13.0). Mechanics: cut from tag v1.13.0 by
  .github/workflows/release-v1.13.0.yml (Windows MSVC build, CLI/MCP smoke,
  portable-launcher lifecycle, overlay inspection, three-asset publish, then
  this file receives the auto-generated record with SHA-256 digests);
  verify-release.yml is dispatched with the published hashes afterwards.
- Verification remains static-only for the redesigned chrome (no Chromium /
  WebView2 / Windows pixel pass): see packaging/RELEASE-NOTES.md,
  docs/VERIFICATION.md (v1.13.0 section), docs/ui-layout.md.

## 14. Classic Desktop: the wizard-based studio (unreleased, same branch)

After v1.12.0 shipped (AppWrap Dark), the December 10, 2026 instruction asked
for the studio to be redesigned as an **original, classic Windows desktop
setup-compiler application**: keep every feature and function, reorganize the
interface around a step-by-step workflow, and use a restrained classic-desktop
aesthetic. No ClickTeam or Install Creator names, logos, screenshots,
distinctive artwork, or pixel-for-pixel recreation; make only the changes
needed. Nothing in this section is released — no release, tag, or publish is
authorized for this work.

What changed:

- **Window shell.** The frameless 40px chrome is now a 30px classic caption
  bar (AppWrap cube logo, "AppWrap Install Creator" + project name,
  minimize/maximize/close; close hover is the Windows `#e81123` convention).
  The window stays frameless in `tauri.conf.json`; the drag region and the
  `allow-minimize` / `allow-toggle-maximize` / `allow-start-dragging`
  capabilities are unchanged.
- **Menu bar.** A flat classic menu bar sits under the caption:
  **File** (New package Ctrl+N, Open… Ctrl+O, Save, Exit),
  **View** (Basic mode / Expert mode, Workspace layout…),
  **Tools** (Run checks, Test rehearsal, Safety & accessibility checks,
  Open local run.log…), **Help** (Preferences…, About…). Menu pickers are
  real menus (`.menu[data-menu]`) driven by the existing `initMenuBar()`.
- **Toolbar.** New / Open / Save | Preview / Test | Build | (right) Help.
  Restrained classic icons (dark strokes on light fills), 30px buttons.
  Build invokes the same gated build path as the output dock
  (`AppWrapStudio.requestBuild()`); Help opens About.
- **Stage navigation.** The text tab strip is gone; the left side of the
  workspace is a "Setup stages" list with nine numbered stages and
  per-stage one-line descriptions:
  1 Project · 2 Files · 3 Installation Options · 4 Appearance ·
  5 Welcome & Text Pages · 6 Shortcuts · 7 Uninstaller ·
  8 Build & Test · 9 PortableApps (inert preview, unchanged).
  Basic-mode locking is unchanged: Files and Build & Test stay locked until
  the Project/Files gates pass (same checklists, same toasts).
- **Stage split.** The old "Wizard Texts" page was split:
  - **Project** — the package definition (Visual / Code editors,
    the "start with a description" card and starter templates — moved
    intact), package gate checklist.
  - **Welcome & Text Pages** — the welcome-page preview, the Pages list and
    page-usage notes, and the License editor (moved out of the definition
    panel with its IDs and wiring unchanged).
  - The old Files-page **Shortcuts** sub-tab is removed; shortcuts now have
    their own stage (below).
- **New Shortcuts stage.** Reads the *actual* definition in the editor and
  lists declared `[[install.shortcuts]]` entries (name, location, target,
  `default_enabled`) with the same TOML-light/JSON parse used by the visual
  editor, plus a read-only "Default locations" reference and the Code-view
  shortcut. Per-file shortcut wiring remains unshipped (schema-incomplete),
  exactly as before.
- **Wizard footer.** Status text ("Stage N of 9 — <stage>") on the left;
  Back / Next / Cancel on the right — Back and Next are disabled/hidden at
  the ends; on Build & Test, Next is replaced by a "Build installer" button
  wired to the same gated build path. Cancel exits like File ▸ Exit.
  Footer navigation goes through the gated `requestTab()`, so Basic-mode
  locking applies.
- **Output dock & status bar.** Same components, restyled classic: recessed
  full-width strip (Setup / PAF / Both, PAF and Both still disabled), an
  accent "Build installer" action, and a recessed status bar
  (Ready / Offline / Windows x64).
- **Palette.** New `:root` tokens: `--bg #f0f0f0`, white group panels,
  `#d6d6d6`/`#a0a0a0` borders, `#0067b8` accent (chosen so white-on-accent
  and accent-on-white both clear 4.5:1; hover `#0f5c8f`, active `#004e85`),
  `#107c10` success, `#d13438` danger, Tahoma-ish system typography, 2–3px
  radii. `data-theme` is now `classic`; the preferences dialog names the
  built-in look Classic Desktop. Custom JSON/CSS theme loaders are
  unchanged (colorScheme default flipped to light).
- **Build phases.** Pre-existing latent mismatch fixed: the engine toggles
  `.complete`/`.active` on `#build-phases li` but only `.done`/`.running`
  were styled; both are now styled (green done, blue running).
- **Theme/contrast gate.** `scripts/test-ui-contrast.mjs` re-baselined on
  the classic token block (still ≥ 4.5:1 on every pair; the borderline
  accent pairs forced the `#0067b8` retune).
- **Keyboard.** Ctrl+N / Ctrl+O now bound globally (skipped while focus is
  in a text field); F7 triggers the gated build; both are documented as
  tooltips/menu hints. The pre-existing in-editor Ctrl+S → buildInstaller
  binding is left untouched (it is odd but it is existing behavior), and
  the File menu shows no Ctrl+S hint for that reason.
- **Smoke harness** updated: Project is the launch stage, stage-1-of-9
  footer state, footer Next gated in Basic mode, File menu replaces the
  overflow menu assertions, Shortcuts stage assertions, theme is
  `classic`. Still no script errors.

Layout-critical fixes found after the redesign pass:

- The previous stylesheet had **no base reset at all**: no `box-sizing`,
  no `html, body { margin: 0; height: 100% }`, no `body` font — the app
  rendered in the browser's default serif face with an 8px body margin, and
  `#main-content` (a flex child of `.app-shell` with no `flex-grow`) never
  filled the window, so the `.app-shell { height: 100vh; overflow: hidden }`
  clipped the layout instead of containing it. A base layer was added
  (`box-sizing: border-box`, zeroed margins, Segoe UI/Tahoma 12px system
  font, `#main-content { flex: 1 1 auto; min-height: 0; display: flex;
  flex-direction: column; overflow: hidden; }`, default margins reset on
  headings/paragraphs/lists/pre/fieldset).
- The wizard footer had been placed **outside** `.wizard-body` (between the
  compiler view and the IDE view), and a structural edit left three tags
  unclosed (`.tab-pages`, `.wizard-body`, the PortableApps tab panel), so the
  footer — and the tab pages — could not render as intended. The footer now
  lives inside `.wizard-body` below `.tab-pages`, the tag structure is
  balanced (verified by a parse of the whole document), and duplicate-ID and
  class-coverage audits are clean apart from parser artifacts.
- Leftover pre-redesign accent colors (a stray `#3ecfba` trusted-border and
  rgba `120, 215` tints) were mapped onto the classic palette.
- `.ide-splitter.dragging` / `.validation-banner.invalid` (classes the JS
  toggles) now exist; `.build-phases li.active/.complete` (likewise) are
  styled.

Craft pass (same branch, after the user chose "keep the classic layout,
raised to the mockups' finish" over restoring the dark mockup look): the whole
chrome was pushed toward the reference screens' fit-and-finish without changing
the classic brief or structure — panel headers now carry a rule under the
group-box label, toolbar buttons have subtle always-on chrome, inputs get a
faint recessed shadow, chrome bands (menubar/toolbar/output dock/status bar)
open with an etched top highlight, active stage and tab items use a soft blue
selection with an inset accent edge (Explorer NavView style, AA-checked tokens
`--stage-active-*`), tree selection is a soft Explorer-style pill instead of a
solid fill, primary/dock buttons use a raised classic gradient, and the
installer preview card reads as a white hero card with a soft shadow. The AA
gate gained the two new `--stage-active-*` pairs (16 checks total). All static
gates still pass; pixels remain unverified from this sandbox.

Verification envelope (unchanged honesty rules): `node --check` on
`ui/studio.js`/`ui/app.js`; static a11y gate; AA contrast gate; JSDOM smoke
(~60 assertions) and the Tauri-stubbed tree-check harness (20/20); Python
packaging test. **No** Chromium/WebView2 pass; **no** Windows pass; every
pixel-level claim is limited to static/structural verification.

Unchanged on purpose: all Rust/Tauri/CLI/MCP behavior, manifest schema,
build pipeline, signing, receipts, installer payload, layout persistence,
first-run wizard, Basic/Expert gating semantics, inert PortableApps preview,
IDE view (re-themed light, logic untouched), the generated-installer preview.

## v1.13.0 release record (auto-generated by the release workflow)

- Published 2026-12-10; run https://github.com/SeanShaffer88/AppWrap/actions/runs/48460068583; tag v1.13.0; commit 57d9cb3641e4b01c5fbd58a5e19c1cdb56ef38c4.
- Assets: AppWrap-v1.13.0-x64-Setup.exe c97405e34229e6402504354c7c4330a3a615e272c92281d7181ad4b78cc41102
- Assets: AppWrap-v1.13.0-x64-Portable.paf.exe 95e218705c41b620a127e747dd803c3fa93c64cb55c1a0f60ac7c785d3d8d3d5
- Assets: AppWrap-v1.13.0-x64-Sample-Setup.exe 06b038d7f8e4ef0c096ccfe019e617c27f5c9cd3279be86ce3216eea195d940c
- Full evidence: docs/VERIFICATION.md (v1.13.0), packaging/RELEASE-NOTES.md.


## InstallForge 2.0 project review

- A current XML project is not an installer or an AppWrap manifest. Use the
  source format version, not the InstallForge product version, to select the
  reader. The inspected 1.5.0 and 1.6.1 samples both declare format 2.0.
  The file list can include a trailing backslash and a [Folder] type. Display
  these entries and InstallForge variables as written rather than treating
  them as resolved paths or copying project payloads.
- The CLI writes reports and any Inno draft by exclusive creation. The report
  is written first so a failed second write cannot erase it. An Inno draft
  may still be present with exit 7, so check the result before building.
- Reference links and commands are in [Migration Assistant](MIGRATION-ASSISTANT.md).
  The Windows CLI read three entries from each public sample without changing
  either source or writing a manifest. The 1.5.0 sample returned manual work;
  the 1.6.1 sample flagged an enabled license and returned blocked. These are
  project review checks, not upgrade tests.

## Windows installer state safeguards

- Reconciled #70 with main without dropping the archive containment check or the current path separator handling. Treat only an absent path as absent. Refuse a path that Windows cannot inspect.
- The exact checked source was 882f44fefee2ed154851d2ed82c61ef42794571a. The merge 3706f8e50d1c67c05751b59e7807b8568509dc93 has the same tree. The Windows core and runtime tests passed locally (71 tests), and both Windows and both Linux GitHub checks passed on the refreshed candidate.
- The tests check app-owned staging, installed state, and safe archive paths. They do not replace an elevated installer upgrade, rollback, or uninstall in a disposable Windows guest. No release was made.

## Default Studio workspace policy

**Every feature must justify its presence in the default interface.**

Keep the ordinary path in one window: choose the source, review app name and
version, select the package type and destination, then build. Put specialized
settings in contextual Advanced Options, preferences, existing presets, or the
CLI. Keep the Zinc theme. Do not add a startup wizard, permanent sidebar,
duplicate workflow, decorative control, or a dialog for a task an existing
panel can handle. Use a dialog when a system chooser or a separate safety
decision requires one.

A visibility rule must not discard settings or grant permission. Validate
backend capabilities before performing work, even when the associated control
is hidden. Prefer safe suggestions that identify their source; do not replace
an explicit user setting. Check keyboard reachability, focus return, and
scaled layout on every change to this workspace.

Use [the supplemental release checklist](APPWRAP-SUPPLEMENTAL-VERIFICATION.md)
to track proof. Passing a browser test with mocked commands does not establish
that Windows accepted the actual desktop request.

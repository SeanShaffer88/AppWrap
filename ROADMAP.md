# AppWrap roadmap

This roadmap describes where AppWrap Studio is going. Planned items are not included in a release unless its release notes say so. The checked-in code and [verification notes](docs/VERIFICATION.md) are the source of truth for what is implemented and qualified.

Current development: [advanced installation and self-validation](#post-116-roadmap-advanced-installation-and-self-validation).

## Guiding principles

1. **First successful build first.** Basic mode uses plain language, working templates, local file discovery, safe defaults, and explicit next steps.
2. **Local by default.** Package files, manifests, diagnostics, and build receipts stay on the build machine unless the author explicitly shares them.
3. **No mystery changes.** Review shows build-machine input/output paths separately from installed-app paths, planned changes, signing state, and recovery behavior.
4. **Actionable errors.** Every diagnostic identifies a setting or file, explains the problem, and offers a relevant fix. Blocking errors and non-blocking warnings are visually distinct.
5. **Expert access remains.** Basic guidance never removes TOML/JSON control, detailed logs, or advanced configuration from Expert mode.
6. **Qualify on Windows.** Browser tests can verify layout and orchestration; they do not replace native Windows installer, elevation, WebView2, Authenticode, service, firewall, plugin, rollback, and update testing.

## Implemented in the guided studio

| Area | Current behavior |
| --- | --- |
| Studio workspace | One workspace for Windows Setup, PortableApps, or Both, with output and build controls in context |
| Advanced settings | Collapsed, optional disclosures in Studio; direct TOML/JSON editing remains available |
| Package authoring | Visual form, complete TOML/JSON toggle, plain-language generation, and four working starter templates |
| Defaults | Per-user install, x64 desktop template, offline update defaults, examples, and inline explanations |
| Local file discovery | Native folder picker, recursive scan, and an explicit “Include all files” action that generates editable file entries |
| Signing | Local key creation/browse, key ID, hardware-binding checks, and secret-shaped content warnings that never print matched values |
| Pre-build review | Input, output, signing, missing requirements, architecture/OS forecast, and blocking/warning counts |
| Install planning | Planned filesystem changes, excluded components, uninstall steps, and previous-version rollback expectations |
| Setup preview | Interactive Welcome, Components, Location, Review, Progress, and Finish screen preview, including conditional-step explanations |
| Build transparency | Real coarse progress phases emitted by the Rust compiler, detailed log, grouped diagnostics, success result, and Open output folder |
| Receipts | Schema-versioned JSON receipt with manifest/input/output hashes, package/configuration, tool versions, and no private key; backend output-hash verification |
| Build diff | Compare two receipt JSON files and highlight package, setting, signing, requirement, toolchain, file, and output changes |
| Safety checks | Local accessibility label/name checks, keyboard-order checks, clipped-text and translation-expansion heuristics, and credential scanning |
| Offline indicator | Build operations are local; network-sensitive update/prerequisite settings are called out in review |
| Layout | Measured 760 × 560 CSS-pixel minimum with scrolling/reflow; verification recorded in [docs/ui-layout.md](docs/ui-layout.md) |
| Icon | Supplied AppWrap mark used for the window, preview, and generated-installer branding |
| Automation | Complete CLI plus embedded MCP stdio mode in `AppWrap.exe`, sharing the same compiler/runtime and Studio services |
| Error boundaries | Stable core error categories, redacted CLI envelopes, structured MCP failures, and no hidden elevation in headless mode |
| Diagnostics | Timestamped redacted `run.log`, bounded tail reads, Studio log opening, and crash-only desktop auto-open |

## Current limitations

- The visual form covers routine package, install, component, and file fields. TOML comments, multiline strings, and some advanced JSON/TOML constructs are preserved in Code view but may round-trip imperfectly when the visual form saves. Expert authors should keep the complete definition in Code view for complex manifests.
- Compatibility checks inspect the build machine and manifest; they are a forecast, not a guarantee on every target PC. Custom prerequisites and target-specific integrations still require native testing.
- The signing key flow uses AppWrap's Ed25519 installer signature. It does not perform Windows Authenticode signing or establish Microsoft SmartScreen reputation.
- Saved templates are local JSON files. There is no organization-wide import policy, approval service, or cloud template library yet.

## In progress / next

### Modular tools: historical design notes and follow-up ideas

Keep the familiar left-hand steps and **Back**, **Next**, and **Build** controls. Keep AppWrap’s own design and artwork. A simple project should never need the Workflow Library or an extra settings page.

- **Basic stays predictable.** Keep the steps in the same order. Show optional settings only when they apply. A skipped option should not leave an empty step. If something blocks the build, show one plain-language message with a link to the field that needs attention.
- **Expert can show more.** Put tools such as PortableApps, migration, and the Workflow Library in **Tools** or in panels users can pin or hide. Reuse the existing layouts and offer a reset to the default. Do not add a new step for every feature.
- **One project behind both modes.** Basic and Expert use the same settings, checks, and build output. Switching views or hiding a panel never changes what gets packaged. Add optional tools as AppWrap modules; defer an external plug-in system until a real workflow needs it.

#### Studio design quality

Give AppWrap a premium, precise Windows interface that feels calm and quick. Keep the recognizable classic wizard in Basic and use one visual system across Studio and the AppWrap-generated Setup screens. This is a design target, not a claim that the current release meets it.

- **Polished by design.** Use a shared type scale, spacing grid, aligned form rows, and consistent icons and control sizes. Give each screen one clear primary action. Use plain, consistent labels for the same action and pair status colors with words and symbols. Test empty, loading, warning, error, and success states as carefully as the default view.
- **Adaptive without surprises.** Basic keeps the first-build path and shows details on request. Expert adds panels that users can pin, resize, or hide. Both modes use the same project, checks, and build settings. Switching a mode or layout preserves edits and does not change what gets built. Preserve focus and safe window placement when panes change or a display is disconnected.
- **Fast feedback, not fake progress.** Keep navigation responsive during scans, comparisons, and builds. Target visible input feedback within 100 ms for routine controls on the documented Windows test machine; measure before claiming it. For longer work, show the current step, real progress where measurable, and Cancel where cancellation is safe. Use short transitions only when they clarify a change. Respect Windows reduced-motion settings; motion must never delay an action.
- **Readable and reachable.** Check the existing [760 × 560 minimum](docs/ui-layout.md) and wider layouts at 100%, 125%, 150%, and 200% Windows scaling. Keep Back, Next, Build, and blocking errors reachable without horizontal scrolling at the supported minimum when the display has room for that viewport. Stack optional panels before shrinking text. Check long labels, larger text, all supported themes, Windows high contrast, keyboard-only use, and Narrator. Preserve a visible focus indicator and return focus after closing a dialog.
- **Check the real experience before shipping it.** Review project-specific mockups before visual implementation. Verify the first build, upgrade review, narrow-window reflow, mode switching, focus, and safe recovery in the real Windows WebView2 app. Compare reference screenshots for alignment and clipping; separately record keyboard, Narrator, and mixed-DPI results. A mockup, automated contrast check, or browser preview is not native verification. Test the Basic first-build path with someone who has not used AppWrap; it must still be clear without opening Expert or searching for instructions.

#### First build and next release

- Add **Start from a folder** to the existing starter flow. Suggest the app name and launch file when there is a clear match. Ask when there are several candidates. Show the destination and shortcut choices before building.
- Add **Build the next release** from an existing project and its last reviewed build record. Suggest the next version without changing the app ID. Show added, changed, or missing files and changes to install scope, shortcuts, and data handling. Ask before replacing an output file.
- Make the final **Review** show the install result that matters to the user: where the app goes, what starts or changes, and what stays on upgrade or uninstall. Label **Built**, **Tested**, and **Signed** separately. A build or preview must not report a Windows lifecycle test as passed.

#### Switch from an existing compiler

Make it easy to switch from any installer compiler, even when AppWrap cannot open its project files. See the [migration source map](docs/MIGRATION-SOURCES.md) for planned paths and limits. Keep one migration review with two ways to start:

- **Import a supported project.** Build on the current importer. Show what came across, what needs a decision, and the original setting or line that caused the warning. In development builds, the command line can review InstallForge XML, NSIS, WiX, and Advanced Installer project declarations without running them. These reviews do not make a project. Qualify same-app CrimsonInstall upgrades separately, and expand direct conversion only where fixtures support it.
- **Start with what you have.** If AppWrap cannot import the project, guide the developer from their app folder, build output, or file list. If they have only the old installer, show what AppWrap can inspect without running it. Say what it cannot recover, and ask the developer to supply anything essential. Never run imported scripts or guess missing settings.
- **Clickteam Install Creator and Pro.** Start with the [guided rebuild](docs/MIGRATION-CLICKTEAM.md). It reuses the source folder and shows which settings to check. Add a direct project reader only after real files from both editions prove what it can recover.

Before building, compare the old and new install location, app identity, shortcuts, settings to keep, and silent install commands. Call out anything that will work differently, including actions that need to be rebuilt by hand. Before recommending a switch, test an upgrade from the exact previously shipped installer on disposable Windows. Verify that settings survive, there is one valid Installed Apps entry, and uninstall works. If that test has not passed, label the migration unverified.

First check: someone new to AppWrap can build the sample installer from a folder with the keyboard and never enter Expert. Then have a returning author build an update, understand the changes, and verify the same output in either view.

### Signature Review tools

Put these planned tools in the existing **Review** and **Build & Test** flow, not in four new wizard pages. Begin by reusing the install plan, build receipts, and disposable Windows checks. Keep **Planned**, **Not tested**, **Passed**, **Failed**, and **Unknown** distinct. An observed result applies only to the exact build and Windows scenario tested. None of these tools is a substitute for the existing install, upgrade, uninstall, or recovery gates.

#### Protect This

In Review, select a file, shortcut, or Installed Apps entry and choose a promise such as **Keep this file unchanged**, **This shortcut opens the app**, or **Keep one Installed Apps entry**. Add a keyboard-accessible action beside the selected item. Save the promise as part of the project so it survives the next build and is available in expert automation. Of these added promises, only ones the author marks required can block a release handoff. The built-in release gates stay in force. Show the affected item and the condition that failed.

- **First slice:** With an inert fixture on disposable Windows, seed one synthetic settings file, then upgrade the exact previous per-user build. A good update passes. An update that replaces the file must fail the promise and identify the file without requiring the author to read a log.
- **Next:** Match results to the package hash and scenario, including scope and predecessor. When the promise, package, or scenario changes, or the real test cannot run, show **Not tested**. Never read or send real personal file contents to prove a preservation promise. Add shortcut and registration promises after the file case is reliable.

#### Follow This File

Select a file in Review and follow it from the source rule to the component and installed path, then to its upgrade and removal behavior. Show why it was included, excluded, retained, replaced, or removed. Link each known step to the relevant project setting. Keep imported or custom script effects **Unknown** when AppWrap cannot interpret them; do not run a script to explain a preview.

- **First slice:** Trace a file matched by an inclusion rule and then excluded or replaced by another rule. The trace identifies the deciding rule and the destination, and it changes when the author edits that rule. Keep planned behavior separate from any observation from a disposable test.

#### Change One Thing

In Review, compare two copies of the same plan with exactly one author choice changed: for example **Just me → All users**. Dim unchanged rows and explain what moves, what needs permission, and what happens to settings. At narrow widths, use a stacked change list instead of shrinking the two previews. A comparison does not change the project until the author chooses a result.

- **First slice:** Compare per-user and all-users plans for the same payload while holding everything else fixed. Show changed folders and shortcuts and an unchanged file list. Label both sides as plans. Add Setup versus PAF once both outputs can be planned comparably; do not imply an ordinary install and a portable launch act identically.

#### Failure Postcard

Add **Copy what went wrong** to AppWrap-generated Setup errors. Let users inspect a small, read-only report before sharing it. Include the exact build identifier, last recorded step, and known result codes. Do not include personal paths, account names, file contents, or keys. Open it in Studio against its matching build record and jump to the relevant step. Never execute or replay an imported report, and say when the build record is missing.

- **First slice:** Use a synthetic Setup failure between the Install click and file copy. The postcard shows that Setup received the click but did not record a copy start. Verify the exported data contains no private fields and that corrupt or mismatched reports cannot produce a false result.

### PortableApps Builder

AppWrap uses the official compiler to package AppWrap itself. Studio now has a generic pinned-tool PAF compiler and a shared Setup+PAF path. See the [current packaging notes](packaging/README.md).

Current implementation status: PAF/Both configuration, artwork/Launcher.ini validation, complete offline tool-closure inspection, real PAL/Installer compilation, and identity-bound paired publication are present. Installation, upgrade, relocation, and runtime portability qualification remain separate gates.

1. **Import and review existing projects.** A development build can [review a folder and compare two declared versions](docs/CLI.md#review-a-portableapps-folder) without running an installer. Studio import, full file review, proposed fixes, and artwork preview remain open. Preserve custom settings and code that the editor cannot interpret. Do not run imported code during inspection.
2. **Preview upgrades before building.** Compare with the previous package. Show what will be added, replaced, removed, or kept. Preserve user settings and files in `Data` by default. Warn when an app ID change would create a separate install instead of upgrading the old one.
3. **Test portability with the real packages.** Use a disposable Windows environment and sample data. Check a fresh install, an upgrade over the published predecessor, and a move to another drive letter. Check for leftover files or settings after normal exit and an interruption. Save a report that distinguishes what passed, what failed, and what was not tested.
4. **Build PAF on its own or alongside Setup.** Accept an existing PortableApps folder without making the user set up a normal installer project. In a shared project, build **Setup**, **PAF**, or **Both** from the same file list and version. Preview what differs. Use the official PAF compiler and share checks between Studio and the command line.

First pilot: preview an upgrade for CalcDex, then verify that the two published PortableApps packages preserve settings and history in a disposable install. Keep inspection and a real test as separate results.

### Workflow Library

Add **Tools → Workflow Library** as the home for reusable build tools and files. One search covers **Bundled**, **My Tools**, and **Project Tools**. Each item tells users what it needs, what it produces, and whether it can run or is just a reference. Keep the library out of the required installer steps.

#### Script Library

Start with PowerShell. Ship a small, read-only catalog of examples for checking files, making checksums, and verifying packages. Let users copy an example, duplicate it to edit, or save their own script. Later, support Windows batch and Python through a shell or interpreter the user has selected. Do not install an interpreter silently.

Show the exact script, command, arguments, and working folder before **Run**. Run outside Studio under the user's current permissions. Keep output local, show failures and cancellation, and do not save secret inputs. Imported helpers never run on import, project open, or build. Keep helpers out of installer payloads unless the author separately configures an installer action. Do not expose a general script runner to AI tools.

#### Other tools and files

- **Starter files:** Save and reuse package settings, installer page layouts, artwork, and release note templates. Start with the template system already in Studio.
- **Checks and test cases:** Store a clean-install checklist, sample files, expected results, and a known older package for upgrade tests. Keep sample files separate from what will ship.
- **Command shortcuts:** Save a named action for an existing tool, with its working folder, required options, and expected outputs. Show the tool's source and version. Review the command before it runs.

#### Workflow Builder and Tool Maker (later)

- **Workflow Builder:** Chain reviewed actions such as check files, build Setup and PAF, verify the packages, and write checksums. Save the sequence as a recipe that can be reviewed and repeated. Preview each step, stop on failure, and ask separately before publishing or making privileged changes.
- **Tool Maker:** Let users create small tools from forms and recipes without starting from a blank script. For example, make a release-folder checker that reports missing files, wrong versions, and unmatched checksums. Test it with sample files and save it back to the library. Offer an external editor for more advanced work.

Start with scripts, the existing templates, and reusable checklists. Add recipes after the individual actions work reliably. Keep the first tools focused on packaging and release work; use existing editors and developer tools rather than building a full development environment inside AppWrap.

### Recover work in Studio

Protect the author’s work separately from installer rollback. A power outage must not corrupt the last saved project or replace an installer that already passed its checks.

- **Make Save dependable first.** Ctrl+S, File → Save, and the toolbar Save button must save the project in both modes. Only an explicit Build action can start a build. Confirm a save only after AppWrap writes the file. Until then, keep the edits marked as unsaved.
- **Save a recovery draft as work happens.** Include unnamed projects, incomplete edits that cannot build yet, file selections, settings, and edits to project scripts and recipes as those features arrive. Save after a short pause and at regular checkpoints during long edits. Keep drafts separate from the project the user saved. Reuse the same save path in Basic and Expert.
- **Keep the last good copy.** Write and check a new save before replacing the previous one. Keep a small set of known-good copies. Show the last successful save time. If the disk is full, read-only, or disconnected, say whether the latest changes were saved and keep any earlier copies.
- **Offer recovery on the next launch.** Show the recovered draft and the last saved version. Let the user review changes, reopen the draft, or save it as a copy. Never overwrite a newer project file without asking. Do not copy private signing keys or secret inputs into drafts.
- **Keep unfinished builds separate.** Build in a temporary location and replace an output only after its checks pass. Keep the last verified package and its build record. When a build was interrupted, show the failed step and offer a safe retry. Never automatically rerun scripts, sign artifacts, or publish.

**Status (draft):** The current change separates Save from Build. Save checks the bytes before it reports success. Edits made during Save stay unsaved and get a separate recovery copy. Each Studio window keeps its own copy. Save does not replace a project that moved or changed on disk unless the author confirms it.

The compiler checks the installer before it publishes it. If it cannot save the new build record, it leaves the previous installer in place. If it cannot replace the installer, it tries to put back the previous record. If that does not work, it keeps the backup and stops another build from using the same output. Studio reports a build with an unknown result without changing its files.

Studio compares a draft with the saved version before recovery. It protects unsaved edits, asks before discarding a draft and offers a review of interrupted builds. Discovery leaves the installer and its build record untouched. Native Windows qualification for interrupted publication, power loss, a full disk and drive disconnection remains open.

**Release check:** Confirm that Ctrl+S saves from both the code editor and a normal field without starting a build. Then stop Studio during an edit, a save, and a build. Start it again and confirm the last good project and installer are intact, the latest completed draft can be recovered, and no unfinished work is shown as saved or published. Repeat with a full disk or disconnected project drive.

### Fail-safe installs and upgrades

A failed upgrade must leave the previous app and its settings usable. Reuse AppWrap’s existing change records and recovery logic. Keep the common path simple: check first, make the change, then show the actual result.

- **Stop before touching a working install if recovery is not possible.** Check the app identity, install location, permissions, and free space. Back up the files and settings the upgrade will replace. If that backup cannot be made and checked, leave the current install alone.
- **Protect user files by default.** Keep settings and personal files on upgrade and normal uninstall. Show what will change before removing data. If the installed app must close, check that it is the copy being upgraded, not another copy with the same file name.
- **Make interruption recoverable.** Save progress before replacing files. After a crash, reboot, or disconnected portable drive, offer to continue or restore only after checking that the recovery files and target still match. Leave unexpected or changed files alone and explain why.
- **Report what actually happened.** If AppWrap cannot restore every required file or setting, say **Recovery incomplete**. Show what was restored, what still needs attention, and where the backup is. Do not say **Installed**, **Updated**, or **Restored** until the corresponding checks pass.

**Release check:** In disposable Windows, install the exact published predecessor and add sample settings. Interrupt an upgrade after at least one file is replaced. Verify that the prior app starts, its settings are unchanged, and there is one working uninstall entry. Also check a locked file, a full disk, and a failed restore. Make this a release requirement for changes to the update and recovery paths; a successful build is not enough.

### Disposable test sandbox

The current **Test sandbox** is an honest dry-run rehearsal: it checks screen reachability, file-plan coverage, component choices, and the cleanup plan without executing installers or changing Windows. It does not claim that uninstall restored a machine.

Next iteration:

- Add a Windows Sandbox / Hyper-V isolated VM runner (with an explicit fallback when virtualization is unavailable).
- Build and copy only the installer and test fixtures into the VM.
- Snapshot the VM, run install, capture files/registry/shortcuts/services, run uninstall, and compare against the snapshot.
- Produce a signed sandbox report with before/after inventories and restoration status.
- Never run untrusted payload scripts in the studio process.
- Keep privileged actions, services, firewall, plugins, and elevation as separate opt-in test suites.

### Reproducible-build hardening

- Pin and record compiler, Rust, MSVC, and runtime-template versions in every receipt.
- Add deterministic archive metadata controls for byte-for-byte rebuild comparisons.
- Verify every receipt input hash before publishing from external release automation.
- Support remote receipt attestation without uploading package contents.

### Team-ready templates

Local versioned templates, required-field metadata, defaults, validation rules, JSON import, and JSON export are checked in under `ui/examples/templates.json`. Next:

- Organizational template collections with trusted policy files and approval workflows beyond the local schema-validated import/export.
- Required-field and allowed-value policies supplied by an organization.
- Local shared-template libraries with content hashes and review/approval history.
- Optional authenticated team synchronization; no cloud account is required for local use.

### Diagnostics and localization

- Expand stable error categories beyond the current core/compiler/runtime boundaries into every Studio and OS-adapter failure.
- Add suggested fixes that can update the relevant setting with one click.
- Complete community-reviewed translations for the studio, diagnostics, and generated installer.
- Add pseudo-localization and automated long-string tests for every supported locale.
- Add screen-reader qualification on Windows with Narrator and keyboard-only end-to-end tests.

### Packaging and deployment gaps

Keep these under **Expert** or **Tools**. A standard first build should still work with one output and no extra setup. Finish the install and recovery checks above before adding more package formats.

- **Build profiles.** Extend the shared Setup and PAF project with named variants, such as x64 and Arm64 or standard and offline. Show the effective files, exclusions, and requirements for each. Keep one version source and separate output folders. Warn when profiles would overwrite each other or install side by side by mistake. Reference: [Advanced Installer build configurations](https://docs.advancedinstaller.com/tutorial-multiple-builds.html).
- **Prerequisites that explain themselves.** Extend the WebView2 checks to a small list of requested runtimes, starting with Visual C++ and .NET. Tell the user what is already installed, what must be bundled or downloaded, and whether a restart or administrator approval is needed. Verify the publisher and expected hash before running a dependency. Support a fully offline build and report separately if a shared runtime was changed and cannot be rolled back. Reference: [WiX Burn install and repair flow](https://docs.firegiant.com/wix/tools/burn/wixstdba/) and [Advanced Installer prerequisite sources](https://docs.advancedinstaller.com/prerequisites-setup-files.html).
- **Verify, repair, or change an installed app.** Reuse the install record to show missing or changed program files. Repair from the matching verified package. When adding or removing an optional component, preview the affected files and settings. Leave personal files and other copies alone. Reference: [Windows Installer repair](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/msiexec#repair-options).
- **Reliable unattended installs.** Keep the existing quiet switches. Add a read-only check that reports the installed version and scope. Give deployment tools a documented final result for success, failure, cancellation, restart needed, or incomplete recovery. Starting an elevated installer is a handoff, not a finished install. Preserve existing automation when rolling out the new result format. Reference: [Inno Setup command-line behavior](https://jrsoftware.org/inno-setup/documentation/topic_setupcmdline.htm) and [Intune detection and return codes](https://learn.microsoft.com/en-us/intune/app-management/deployment/add-win32).
- **A release handoff you can review.** Bring the existing Windows signing command into the release workflow. Check the publisher and signature before calculating final hashes. Export locally validated WinGet package details for the exact release files, plus the commands and detection rules needed for managed deployment. No account or automatic submission. Reference: [WinGet manifest validation](https://learn.microsoft.com/en-us/windows/package-manager/winget/validate) and [WinGet Create updates](https://github.com/microsoft/winget-create/blob/main/doc/update.md).

**Later, when a real project needs it:** Try MSI through WiX for managed installs, or MSIX through Microsoft’s tools for apps that fit its restrictions. Explain which settings cannot carry over. Do not label an EXE wrapper as equivalent to a native MSI. Check the package structure and test install, upgrade, and removal before calling a new format supported. References: [MSI consistency checks](https://docs.masterpackager.com/master-packager-suite/master-packager/table-editor/ice-validation) and [MSIX compatibility](https://learn.microsoft.com/en-us/windows/msix/desktop/desktop-to-uwp-prepare).

First pilot: use the existing Setup format to demonstrate that a quiet install reports the actual finished result and that a repair restores a missing program file without touching sample user settings. Keep these as optional review and maintenance actions, not wizard steps.

### Native qualification matrix

- Windows 10 and Windows 11 on x64, x86 where supported, and Windows on ARM.
- WebView2 present, absent, bootstrapped offline, and fixed-runtime modes.
- Per-user and elevated per-machine installs.
- Clean install, repair/update, interrupted install, resume, uninstall, and rollback.
- Authenticode signing and publisher display.
- Services, firewall, registry, environment variables, associations, plugins, and custom actions.
- PortableApps launcher state isolation and upgrade behavior.
- Offline update feeds and signed delta updates.

## Explicit non-goals for the current local studio

- Uploading payloads or manifests to a hosted build service.
- Executing payload code inside the studio process.
- Claiming a dry-run plan is a real uninstall test.
- Requiring an account, cloud service, MSBuild, Inno Setup, or a .NET SDK to build an AppWrap Setup package. The PortableApps builder uses the official PAF toolchain.
- Hiding the TOML/JSON definition or raw logs from experienced users.

## Release policy

- The existing `v1.1.0` tag and its two release assets are historical release artifacts. Do not move or recreate that tag for incremental studio work.
- Native installer claims must be updated only after the corresponding Windows qualification passes.
- Keep `README.md`, `docs/MANIFEST.md`, `docs/CLI.md`, `docs/MCP.md`, and this roadmap aligned with the supported version.

## Post-1.16 roadmap: advanced installation and self-validation

The Rust runtime, approved Zinc workspace, and offline standard build stay. Inspect, Logic, Rehearsal, Insight, Diagnose, and Composer are capabilities inside AppWrap, not separate products or mandatory screens. Work starts in a development branch; none of the additions below are part of 1.16.0.

| Batch | Work and acceptance gate |
| --- | --- |
| A. Shared foundation and audit | Start from the v1 manifest, runtime planner, build plan, receipts and journals already in the repository. Add typed, versioned operation/evidence/diagnostic contracts and explicit support/rollback metadata. First slice: a read-only, redacted declaration summary shared by project planning and existing analysis; no host mutations. Next: reconcile preview/runtime operations, add ownership coverage, and measure a baseline before claiming resource gains. |
| B. Inspect and common integration | Extend bounded PE/import and delay-load inspection, manifests and .NET/Java/Python metadata. Construct an evidence graph, compare bundled/external files and architecture, and keep unknown dependencies visible. Add versioned offline recipes for VC++, .NET (Desktop, Runtime, Framework), WebView2, Windows App Runtime, DirectX, Java, Python, optional Windows features, MSI and EXE. Verify version bounds, architecture, source/publisher, timeout/reboot, post-checks and redistribution rights. Add safe registry views/value ownership, user/machine environment and PATH merge, TTF/OTF/TTC ownership, and shell registrations without forcing default apps. |
| C. Logic and system integration | Validate ordering, dependencies, privilege, conditions, failure paths and incompatible deployment profiles (Portable, Standard, System-integrated). Improve SCM service lifecycle, scheduled tasks, firewall, COM/registration-free COM and ACLs with explicit approval, protected user choices and conservative removal. Keep optional natural-language input downstream of typed validation. |
| D. Rehearsal and recovery | Extend deterministic no-write simulation and fault injection around reserved operations, ownership conflicts and journal boundaries. Qualify install, upgrade, repair, uninstall, interruption, rollback and resource retention in disposable Windows VMs. Add signed driver staging, reboot/resume and authorized custom-action hardening only after recovery and elevation gates. Label partial or unavailable rollback. |
| E. Insight, Diagnose, Composer | Compare plans, manifests, installers and receipts by behavior and provenance; report regression severity/confidence and policy gates. Correlate bounded local logs/receipts/Windows errors and recommend safe recovery. Recommend package composition, preserve reviewer choices, surface suspected secrets, and never silently drop uncertain dependencies. |
| F. Integration and release | Add optional contextual Studio controls for inspect, review, plan, rehearse, compare and diagnose; no new mandatory pages. Verify Studio/CLI/MCP parity and accessibility. Use DevWorkbench for evidence and GroundControl for approved VM qualification; publish generic validators and synthetic fixtures separately. Qualify Unicode, long paths, signatures, offline behavior, ACLs, locking, cancellation, reboot, upgrades, shared resources and exact installer bytes before shipping. |

**Non-negotiable:** No prerequisite auto-downloads, plaintext credentials, automatic reboots, protected-default changes, credential uploads, or removal of independently owned/shared resources. Advanced and opaque effects are not Portability or rollback claims. Essential workflows do not depend on AI or a background daemon.

See the [capability audit and first slice](docs/INSTALLATION-INTELLIGENCE-FOUNDATION.md).

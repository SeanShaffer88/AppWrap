# Start-page workflow contract

Status: READ AND APPROVED by controller, 2026-11-28; the final clarification below controls fresh Setup portable readiness. Scope is the newly requested intent-based native WPF navigation delta only. Preserve completed backend work and evidence; no new executable verification starts until all delta implementation is complete. This document specifies no product implementation.

## User-visible start page

Fresh launch displays **What do you want to do?** with three keyboard-focusable native actions, in this order:

1. **Package a program into a setup**. Supporting text: Create a Windows installer for a program folder.
2. **Turn a program into a portable app**. Supporting text: Choose which settings travel with the app and how existing computer data is restored.
3. **Create a PortableApps.com installer**. Supporting text: Package a program that is already portable; keep its current behavior.

No top-right format switch or Both link remains. Three choices describe intent, not Standard/Advanced complexity or a portability guarantee. Open Project remains available; templates/audit remain reachable through existing project tools. Home has no meaningless Next/default action: activate a card by Enter/Space, or click. Appearance stays beside Cancel/Exit. Initial home never creates a project or runs anything.

## Minimal state and interface boundary

Introduce one GUI WorkflowIntent enum: Setup, MakePortable, PackageAlreadyPortable; one navigation page flag Home versus Guided/IDE. Do not make hidden RadioButton.IsChecked authoritative. The canonical ProjectAuthoring owns selected intent and setup's optional combined choice. To avoid a migration for this UI-only delta, store versioned keys in existing RawFields: Workflow.Intent=Setup|MakePortable|PackageAlreadyPortable, Workflow.AlsoPortableInstaller=true|false, Workflow.Step=<stable step id>. Absent keys are legacy, not invalid projects. A later typed migration may promote these without changing semantics.

One controller method SelectWorkflowIntent(intent, applyFreshDefaults) updates intent, commits current profile/output views, derives applicable targets, invalidates reviewed plan and resets guided position by stable id. One derived target function serves rendering, CommitOutputChoices, RestoreSessionViews and planner snapshot creation. Existing BuildSelection/Both helpers may remain internal compatibility adapters, but derive from canonical intent/targets; no independent radio-button source of truth.

Choosing a card for a genuinely new/no-session project sets pending intent. Source acceptance must carry that pending choice into a newly inferred session after RestoreSessionViews; otherwise the default Standard project would overwrite the selected portable intent. Do not overwrite an explicitly opened saved project's restored choices.

## Targets, portability and defaults

| Intent | Fresh target defaults | Fresh portable behavior | User-facing result |
|---|---|---|---|
| Setup | Standard | No active portable profile for Standard target | Windows setup executable |
| Setup with optional checkbox | Standard + PortableApps | PackagingOnly unless user explicitly chooses configuration; retain prior saved profile drafts | Windows setup plus PortableApps.com installer from one captured snapshot |
| MakePortable | PafPackage | PAL/configure on | Ready portable app folder with launcher/configuration; separately test before claiming portability |
| PackageAlreadyPortable | PortableApps | PackagingOnly/configure off | PortableApps.com installer preserving supplied application's current behavior |

On the first Setup application/source page show the unchecked fresh-default checkbox **Also create a PortableApps.com installer**. Explain beside it: Only choose this if the app already keeps its settings portable, or configure its portable settings in the next steps. Checking adds the compiled portable target and the portable behavior step; unchecking removes only that active target and leaves its profile/images/output path/drafts intact. Rechecking restores them. This option is visible only in Setup workflow, never a global Both shortcut. Both capability and shared source capture remain unchanged.

MakePortable opens the existing portable settings workspace, with Standard-friendly categories/presets and Advanced raw documents/source access. Do not guess app-specific host data roots or claim conversion is automatic. Presets for native portable-data argument, AppData folder, settings file and exact registry key are editable starting points. Require actual executable/path/key choices and existing-data handling; empty configuration cannot be presented as successful conversion. PackagingOnly remains an explicit alternative described as **Use existing portable behavior** and does not erase drafts. Warn that it skips configured redirection; it does not make a nonportable app portable.

PackageAlreadyPortable preserves the supplied behavior by default. A clearly optional **Configure portable settings and cleanup** action may activate existing PAL/profile workspace for users who need it, with all changes explicit. Existing PAF roots stay canonical through current source-kind model; raw folders keep raw wrapping semantics. No automatic audit/runtime execution from either intent. Testing is a separate explicit action.

MakePortable's PafPackage target already builds a root launcher (PortableBuild.BuildPafPackageAsync); label its result **Portable app folder**, with a brief explanation that development files and offline package recipe are included. Do not say a compiler still must create its root launcher if AppWrap already compiled it. Advanced output/export capabilities remain accessible in project tools without restoring the removed home format chooser.

## Steps and navigation

Use one ordered list of stable step ids for active target applicability, rather than the current fixed integer formulas in MainWindow.xaml.cs. Suggested order: Application, Details, Launch, PortableSettings if any portable target, Shortcuts if Standard application target, FinishOptions if Standard target, Branding, OutputReview. Branding already handles artwork; do not add a redundant old SidebarImage step. Display actual step count/list index. Data-only/profile-defined launch and plugin kinds keep their existing validation and applicable pages; never force an .exe on those projects merely because a home intent changed.

Home is outside guided step count. Back from Application returns Home and retains the complete session/drafts/output choices; Back from another step goes to preceding applicable step. An explicit Home action in project navigation does the same. Going Home is not reset/discard and causes no save prompt. Selecting a different intent within the same session changes only active intent/targets/fresh-mode selection by explicit action, retaining inactive fields/profiles/output paths. Never implicitly replace or delete documents.

Save/Discard/Cancel remains required for New Project, choosing a different source, opening a different project, Package another app/reset or close when dirty. Prompt precedes replacement; Cancel keeps current page/session. Save errors leave session/page intact. Package another app starts a fresh Home only after that existing guard succeeds. Cancel/Exit retains existing active-operation cancellation behavior; no navigation during scan/plan/build/test/audit.

## Existing and legacy projects

Open Project restores exact saved intent, complexity, targets, portable execution kind, valid/invalid drafts and custom output choices, then opens its saved applicable guided step or Application. It does not apply fresh MakePortable/PackagingOnly defaults. A saved project opened while Home has a selected pending intent wins over the pending intent; display its actual workflow without silent conversion.

For legacy projects without intent: Standard or Standard+PortableApps => Setup, checkbox reflects PortableApps membership; PafPackage => MakePortable for navigation only (do NOT change its stored execution kind); PortableApps => PackageAlreadyPortable for navigation only (do NOT change a saved PAL profile). Existing uncommon target combinations remain stored and effective until an explicit target/intention edit; show their actual output summary and preserve Advanced access. Do not reduce saved targets merely by Render/RestoreSessionViews/Save. Source-folder selection that discovers an existing appwrap project restores that project; if selected card conflicts, explain it and offer explicit Use this workflow, preserving documents, rather than silently overwriting.

## Outputs and persistence

Setup alone uses existing single executable save path and custom filename behavior. Combined Setup uses existing shared destination folder and two actual filename previews, retaining per-target explicit OutputPaths. Do not overwrite custom file paths by generating combined filenames during mere render/save; generate only when no explicit path exists or it still matches previous suggestion. If existing combined UI needs one destination folder, allow explicit folder edit to deliberately relocate generated-default outputs while naming custom paths in the review; do not imply a single folder if retained explicit targets differ.

MakePortable chooses a destination folder and previews final portable folder name; PackageAlreadyPortable chooses .paf.exe save path. Existing PackageNaming and WizardPaths.ReconcileSuggestion remain canonical. All modes persist inactive OutputPaths and invalid drafts. Setup checkbox and selected intent persist through Save/Open/Save As and complexity switches. Planner remains final authority for actual target conflicts/portability profile requirements and overwrite review.

## Presentation constraints and ownership

Native WPF only. Root supplies mockup before GUI edits. Body 18 DIP default, absolute minimum16 DIP including supporting labels. No application-owned scrollbars; use existing pagination/owned editor patterns as needed. Preserve maximized startup, horizontal resizing/restored geometry rules, all themes/high contrast and Appearance beside Cancel. Three start actions must fit minimum supported layout without header duplication or clipped descriptions; use bounded wrapping and clear focus/automation names.

GUI owner files: MainWindow.xaml + MainWindow.xaml.cs navigation, MainWindow.Output.cs derived selection, MainWindow.Project.cs restore/commit, MainWindow.Reset.cs, MainWindow.PortableProfile.cs default/copy only, and a cohesive MainWindow.Home.cs if useful. Core source kind/output enums and build interfaces need no change for basic delta. If introducing typed persisted intent instead of RawFields, coordinate with Core owner; do not duplicate project state. Root handles mockup and final integration; this architect owns this specification only.

## Acceptance after implementation is complete

- Fresh launch shows exactly three requested intent choices and no Both/header format chooser; every choice keyboard usable.
- New Setup checkbox off/on/off/on produces Standard versus Standard+PortableApps correctly; inactive profile/output drafts survive; shared snapshot and filename previews remain correct.
- MakePortable new session activates PAL settings and outputs a ready portable folder; already-portable new session defaults configure off and compiled PortableApps installer. No automatic portability guarantee/audit/execution.
- Selecting source after intent does not reset the new-session intent; explicitly opened existing projects restore saved settings and never receive fresh defaults.
- Back/Home preserve all valid/invalid/raw/source drafts; replacement/reset/close uses Save/Discard/Cancel and Cancel causes no loss. Save As/open restore intent/checkbox/step/outputs/complexity.
- Step list/count accurately reflects current targets without duplicate sidebar or irrelevant shortcut/finish pages; existing data-only/plugin/profile-defined launch remains reachable.
- Existing custom output filenames and per-target paths survive checkbox/mode/complexity/open/save transitions unless explicitly edited; review shows actual outputs.
- Layout/fonts/focus/no-owned-scrollbars/maximized-horizontal-restore/footer constraints pass actual later WPF inspection. Backend evidence only reused where inputs/behavior remain unchanged; changed GUI/session paths require affected checks afterward.

Source basis: MainWindow.xaml current header Formats with four radios; MainWindow.Output.cs:13-18 selection derives radio states; MainWindow.Project.cs:24-46 restore and :68-86 output persistence; MainWindow.PortableProfile.cs:31-37 behavior selector; MainWindow.xaml.cs:40-44 fixed step formulas and :299 Back; ProjectAuthoring.cs:20-36 already stores Targets/OutputPaths/PortableExecutionKind/RawFields. Inspected source only; no execution was used to establish this contract.

## Controller clarification: exact targets override restored navigation hints

On load, Authoring.Targets is authoritative for effective outputs. Saved Workflow.Intent and checkbox RawFields are presentation hints only; stale/inconsistent/unknown values never rewrite targets. Preserve unknown raw values for round-trip, show a clear **Saved target selection differs from this guided workflow** note and actual effective-target summary. Infer an applicable navigation intent without mutating saved choices. In particular Standard+PafPackage and all-three projects must visibly list every active output; an unchecked Also PortableApps checkbox means no compiled PortableApps target, not that Standard is the only active target.

The checkbox reflects actual Targets.Contains(PortableApps) and toggles only that target, retaining Standard and any saved PafPackage target. It does not silently collapse Advanced combinations. Show **Additional saved output: Portable app folder** when applicable, with Advanced target editing retained. By contrast an explicit home card selection is a deliberate guided workflow change and may select that card's guided targets while keeping every inactive option/path/document value. Explain changed effective outputs immediately. Render/open/save/complexity changes never count as deliberate target edits.

For new Setup when checkbox is checked, show nested portable-behavior choices **Already portable — keep current behavior** (safe fresh default) and **Configure portable settings and cleanup**. Apply only this explicit selection to the portable target, never Standard behavior. Existing saved PAL state restores Configure without resetting or creating rules. Unchecking hides these controls but retains their state. Choosing Configure inserts PortableSettings into the derived step list; Already portable may show a short confirmation/review step rather than an empty expert workspace. Both presentations must preserve exact underlying profile drafts and actual target summary.

## Final controller approval and mockup

Mockup shown before implementation: %USERPROFILE%/Documents/Codex/2026-11-21/c/outputs/AppWrap-Start-Page-Mockup-2026-11-28.html. Use the three intent cards and native dense source/application first page, with the optional combined checkbox visible immediately after choosing Setup. Keep every current backend capability; do not add a separate Both header shortcut.

Fresh Setup portable-readiness clarification supersedes the suggested Already-portable default above: when the user first checks the optional PortableApps.com installer box for a new application, require an explicit Already portable versus Configure portable settings choice. Neither is silently asserted for an unknown program. This can be a nullable, versioned RawFields presentation choice. Existing saved projects restore their exact known execution behavior without an extra question; choosing MakePortable or PackageAlreadyPortable is already an explicit intent decision. Uncheck/recheck preserves that choice and all drafts. The guided Next action explains the required choice if still unanswered. This prevents the combined checkbox from implying automatic portability.

Do not broaden the change into a new packaging engine or schema migration. Existing guided settings/presets and separate testing remain canonical; building a portable folder means a launchable development folder, not verified portability. All new product code and regression source must complete before any verification resumes. Independent static review can proceed; retain already completed unchanged-backend evidence.

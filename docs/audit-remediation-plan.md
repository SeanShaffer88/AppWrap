# AppWrap audit remediation architecture

Status: full plan and initial Core interfaces READ/APPROVED by controller, 2026-11-28. Implementation worktree %USERPROFILE%/Repo/AppWrap-remediation-20261128, branch feat/audit-remediation-20261128; source baseline main 0855202. Implementation and verification are not claimed complete. This is the canonical specification; tasks/plan.md links here rather than duplicating it.

## Scope and operating rules

Implement every R1-R11 correction and capability/branding improvement in the November 28 re-audit at %USERPROFILE%/Documents/Codex/2026-11-21/c/outputs/AppWrap-Reaudit-2026-11-28.md. Keep native WPF, Core, Build, Generators, Imaging and CLI modules; no new framework/cloud/account/certificate requirement. Authoring and builds remain offline. Generated installers may perform explicitly authored runtime downloads. Application dependency installation and Sandboxie driver/service installation are separate explicit operations, never implicit in editing/building/testing. No new RAM-disk driver: optional scratch may point at an existing local/RAM volume.

ALL product/source implementation completes before ANY build, test, probe, GUI execution, fixture execution or installer execution. Static source review may proceed during implementation. Test code may be authored but not executed. Controller supplies UI mockup before GUI changes. Later verification is comprehensive and must retain unrun/blocked results. Do not publish an alpha build. Preserve existing unrelated CommandRouter help, CliChecks and CLI.md changes.

Activated design guidance: planning-and-task-breakdown/SKILL.md requires ordered tasks with acceptance/dependencies; api-and-interface-design/SKILL.md requires explicit contracts and validation at boundaries; security-and-hardening/SKILL.md requires trust-boundary mapping and input validation; portableapps-packager/SKILL.md requires original icon embedding and truthful evidence levels. User authorizes implementation and eventual GitHub workflow; user instructions override skill publication/dependency restrictions. Skills' early execution/checkpoint instructions are deferred by the user's implementation-before-tests rule.

## Dependencies and ownership

Controller owns approved contracts, integration, GUI mockups and GUI/CLI wiring, final reconciliation and final verification orchestration. Architect owns this specification only. Reliability worker owns Build/TestHarness.cs, Build/Audit/RuntimeAuditor.cs, WindowsRegistrySnapshotProvider.cs, Build/Pipeline/SandboxieProvider.cs, Build/FolderArtifactPublisher.cs and additive Core/TestHarness and Core/Pipeline/Sandboxie contracts. Branding worker owns Imaging conversion/preview helpers and new Build/BrandingAssets.cs; changes to PortableBuild branding sections and BatchBuild capture extraction require explicit coordination with build-plan owner. Core/build implementer owns Projects, new BuildPlanning contracts, canonical session, source-layout staging, generators and plan execution. Split larger tasks along these module boundaries; do not allow concurrent whole-file rewrites of PortableBuild, BuildService or CommandRouter. CLI fallback change is a narrow hunk coordinated with controller. Auditor independently reviews stable final diff and final verification evidence.

Dependency order: reliability and branding implementation can start on approved independent contracts; canonical persisted model -> session -> immutable snapshot/plan -> stage/generators -> GUI/CLI -> feature families/batch/policies -> static integration audit -> implementation-complete gate -> all executable verification -> fixes and affected reruns -> final independent sign-off.

## Canonical Core contracts

Keep PafProject as durable backwards-compatible root; migrate schema 3 to schema 4 additively and retain unknown JSON properties. Existing public calls remain adapters until all consumers migrate. Suggested new files Core/Projects/ProjectSession.cs and ProjectAuthoring.cs; Core/BuildPlanning/BuildPlan.cs and BuildDiagnostic.cs. Exact implementation syntax may follow existing records, but semantics below are mandatory.

- SourceKind = RawApplicationFolder | ExistingPafProject. Infer existing PAF only from validated structural appinfo/layout evidence, expose choice, persist it. Blank PAF template chooses ExistingPafProject explicitly. Template origin remains separate historical metadata.
- ComplexityMode = Standard | Advanced, separate from output mode and portable execution kind. Both modes share one session; switching changes presentation only.
- ProjectAuthoring contains app version, main executable, requested targets/output paths/naming, shortcuts, standard completion choices, StandardSetupProfile, PortableProfile documents/assets, image roles, scratch choice, policy reference and all document drafts. Preserve inactive target choices and invalid raw text on save/reopen.
- ProjectDocumentState contains stable unique id, path, language/kind, exact draft text, last saved text/hash and dirty state. Custom NSH, standard ISS/Pascal, PAF INIs and profile views share this model. UI rerender never rereads a draft from disk. Save/Discard/Cancel applies to every dirty document; Reload is explicit. Approved simplification: one atomic project JSON stores all drafts, avoiding a multi-file project-save transaction. Save Project must truthfully describe that storage; source export/write is a distinct explicit operation, and builds consume the exact saved/unsaved snapshot. Project save location can be separate from a linked read-only SourceFolder; choosing/building a raw program folder must not silently write metadata into it.
- ProjectSession.Open/CreateSnapshot/Save owns canonical state. ProjectSnapshot is immutable revision plus complete resolved choices/documents and requested target set. Image picker/project editor/CLI update the same image properties; prebuild must not overwrite from stale UI copies. Apply inferred icons even when project file is newly inferred.
- TrustApproval is session-only exact relative path + SHA256 + purpose + RuntimeSource execution scope. Imported projects/profiles/source changes clear approvals. Do not serialize a trusted=true grant. Runtime macros/Pascal are compiled only through a closed captured-source policy. Trust never permits arbitrary compile-time execution, network access or host file reads. Unrestricted NSIS/ISPP remains preserved authoring/export-only unless genuine OS isolation is separately designed; no new driver/framework is assumed.
- BuildDiagnostic has stable code, severity, document/path/line/column, message, remediation and effect (Used, Overridden, UnsupportedForTarget, ReviewRequired). Mandatory guard overrides are visible, never silent.

## Plan/preflight/execution boundary (R4,R5,R11)

BuildPlanningService.CreatePlanAsync(ProjectSnapshot, BuildEnvironment, CancellationToken) returns BuildPlanResult(BuildPlan?, diagnostics). Reads/hash checks only: no filesystem writes, compiler execution, downloads, application execution or installs. GUI review, CLI dry-run and actual builds call this same interface. BuildEnvironment is explicit paths and declared pinned backend identities, not ambient command discovery.

BuildPlan includes plan/schema id, immutable snapshot revision, source kind, bounded source inventory/hash, exact target list/paths, effective per-target documents, image input hashes, required backend pins, destructive/overwrite operations with current output identities, scratch root, custom-code artifacts/trust scopes, policy decisions and full diagnostics. Errors prevent execution. A review-required operation does not become approved because a project was loaded. Preflight must include all present validation branches: owned-path boundaries, source limits/reparse paths, mode conflicts, INI/catalog families, source custom code, tool availability/provenance, image limits, source/destination collision, guard ownership and trust. Cancellation returns a precise state.

BuildService.ExecutePlanAsync(plan, reviewedActions, token) verifies plan/input/output identities and captures source/assets to unique owned scratch, then generates/compiles solely from captures. Source changes since review require replan; output changes invalidate overwrite consent. The execution snapshot is authoritative and used by every target. Keep legacy BuildAsync/BuildBothAsync as adapters to the planner, never separate validation paths. Expose plan JSON and generated-source preview without building.

For RawApplicationFolder preserve current App/Payload wrapping. For ExistingPafProject stage canonical App/Data/Other/help layout directly, excluding tooling/project state and recording exact inclusion policy. Preserve authored AppID, launcher/installer INIs, metadata and default data semantics. Do not nest old App/Data under App/Payload. Validate executable relative paths against chosen layout. Existing project hooks are neither rejected categorically nor compiled implicitly: expose them as opt-in source with trust requirements.

## Standard setup authoring

StandardSetupProfile supports guided baseline and complete expert authoring: structured Setup properties and ordered Files, Dirs, Icons, Tasks, Components, Types, Registry, Run, UninstallRun, InstallDelete, UninstallDelete, Languages, Messages/CustomMessages plus runtime Pascal Code and captured local includes. Preserve unknown sections/directives losslessly through a canonical ISS text document rather than dropping unknown text. Guided changes patch owned fields without discarding advanced text; unresolved conflicts block with line diagnostics. The supported runtime source is real build input under a strict directive/path policy. Reject arbitrary ISPP file/process/environment execution, network access, uncaptured includes and unbounded host File sources. Preserve unsupported raw compile-time source as explicit export-only authoring. No scripted input may silently bypass target/output publication boundaries.

Generate a resolved script into scratch; compile exactly it with the pinned installed backend and actual supported arguments. Enforce output directory/filename ownership through an owned generated wrapper and validated captured local source; do not trust arbitrary script-supplied output destinations. If the compiler cannot safely constrain a directive, reject compilation with an explicit export-only explanation; Advanced acknowledgement cannot waive offline/host-boundary constraints. Runtime install actions are distinct from compile-time execution and remain per-install user behavior. Source preview and compiler errors map to original documents/lines.

## Portable authoring/custom source and capability families

The existing lossless INI and capability catalog remain canonical. Current authored project launcher/installer/appinfo documents and profile views are views over the same session, not parallel drafts. Resolve generated safe defaults only where authored values are absent; show mandatory guard conflicts explicitly. Preserve unknown entries with exact backend-version support diagnostics. Build fails unsupported requested behavior rather than dropping it.

Stage trusted custom launcher NSH/includes and assets at the precise PAL consumption paths before compile; verify exact hashes at capture and use. Validate each transitive include against a closed directive grammar/path policy before compilation: reject !system, !execute, process/plugin invocation at compile time, dynamic unbounded includes, preprocessor-based indirect execution, network access and uncaptured host reads. A blacklist alone does not establish this boundary; unsupported constructs remain preserved export-only with actionable diagnostics. Stage installer runtime custom macros through an owned wrapper that composes reviewed hooks with the mandatory AppWrap upgrade gate; duplicate/conflicting macro ownership is an actionable error. Trusted extensions must have an actual compiler consumer; path/hash/purpose controls alone are insufficient. Include exact sources/licenses/recipe in deliverable source bundle. Import clears trust, edits clear trust, source change blocks.

Complete AppWrapPreMutation at the earliest upstream installer mutation point before DownloadFiles, CopyLocalFiles, LegacyVersions, plugin/CommonFiles work. Inspect pinned upstream source first; patch only a private builder copy with a reproducible pinned patch manifest. Do not simply delete GuardOrderBlocked diagnostics. Implement/enable each family only after source ordering is established. Runtime downloads stay runtime-only, explicit, integrity-pinned when supported, with offline-build assertions. Preserve/remove lists must not erase user Data unintentionally. Complete service/livemode/compatibility capabilities against actual PAL version or offer reviewed custom-code fallback where upstream lacks declarative support. For unsupported target families show a specific backend reason and working authored-code mechanism, never promise a generic supported toggle.

## Branding implementation contract

CapturedBranding is immutable original reference + captured path + SHA256 + dimensions + converted outputs for application/menu/launcher icon, setup executable icon and installer left-pane artwork. A shared selection supplies defaults; expose independent overrides only where backend supports them. Every build including single and PAF export captures image bytes exactly once before conversion; Both uses same capture.

Use native imaging conversion to preserve existing official icon family and centered sidebar crop, with actual converted preview/dimensions/applicable outputs. Standard setup uses supported SetupIconFile/WizardImageFile properties against its pinned backend. Compiled portable builder receives assets only in private clone, never modifies installed tools. Verify exact upstream source asset-consumption behavior before implementing glue; no fabricated installer.ini branding key.

PAF export retains selected artwork under Other/Source/AppWrap/Branding plus an executable offline AppWrap build recipe JSON (schema/backend version+hash pins/source+asset hashes/relative paths). Implement a CLI recipe consume route that creates private builder clone, reapplies branding and compiles without network. Explain stock official wizard limitations alongside the alternate reproducible AppWrap recipe; retention is required even if stock wizard cannot use the bitmap directly. Export source provenance/manifest documents exact builder modifications and matching source/license obligations.

## Reliability/safety implementation contract (R1-R3,R7-R10)

Add ObservationBoundary HostObservation/Isolated; CoverageIssue(area,path,reason); CleanupOutcome(status,retainedPaths,warnings) and LifetimeComplete on reports. Extend existing constructors additively or use a common OperationOutcome, maintaining readable older reports. Verdict supports Incomplete/Cancelled besides Pass/Fail. Pass is scoped to declared observations, never host confinement. GUI says host observation when directly launching with redirected environment. Environment redirection alone is not a security sandbox.

R1: explicit sandboxie request refuses missing provider or failed verification; no null-provider fallback. Host execution requires separate explicit selection/acknowledgement. No automatic dependency setup.

R3: unique AppWrap+GUID boxes and positively owned roots. Remove direct append fallback to Windows/Sandboxie.ini. Require supported config CLI, check every command exit/timeout/reload and effective readback before launch. If readback cannot establish effective settings, fail closed. Dispose only owned configuration; report retained config/hives/roots. Harvest failures are coverage losses, not empty-success snapshots. BlockNetworkFiles is not general network isolation; explain actual limits.

R7: mark temporary publication folder owned at creation, before copying. Cancellation/copy/verification failure reports retained partial tree; cleanup only owned identity-checked paths. Existing output preservation and stale overwrite review remain intact.

R8: retain original failure/cancellation with cleanup outcomes even when no successful result exists. Never replace primary error with cleanup error or claim deletion just because finally ran. Persist partial operation report where owned/report path is available. All callers render retained paths.

R9: track owned process tree via Windows job/lifetime mechanism; establish tracking before child execution where feasible. Wait for tracked descendants before final observations. Unsupported job assignment, escaped child, timeout or insufficient lifetime evidence -> Incomplete. Do not force-kill unrelated processes. Termination of owned test processes only follows selected cancellation policy and bounded cleanup reporting. Sandbox backend must positively establish box lifetime completion.

R10: RegistrySnapshot carries requested roots, actual coverage and issues for denied/missing distinction, enumeration errors, depth/entry limits and skipped descendants. Incomplete required coverage cannot produce Pass. Shared host changes cannot be attributed exclusively to app; timestamps/scope and attribution uncertainty remain visible.

## Offline operations, verbosity and enterprise workflows

Add versioned local batch manifest containing ordered projects/targets, per-item overrides and explicit continue-on-error/cancellation policy; preflight every item before first execution, reject overlapping outputs/scratch ownership, preserve per-item results and aggregate partial failure. Same project snapshots/planner execute each item. Add local organization preset/policy files for allowed backends/source roots/outputs, require integrity pins, destructive operation rules and trust permissions. Policies restrict capabilities and cannot create trust grants; invalid/newer schemas fail clearly. Standard safe presets plus Advanced complete configuration share documents.

Operation events carry id/phase/progress evidence, backend/version, effective config, skipped/refused actions, diagnostics, output hashes, cancellation, coverage and cleanup/recovery. Local redacted timeline/audit logs by default; raw private diagnostic export is explicit. Use stable CLI codes 0 success,2 usage,3 validation/refusal,4 operation failed/incomplete; preserve existing code contract and add structured detailed states rather than ambiguous success. Report phases honestly instead of invented percentages. CLI and GUI display same plan/results.

Build records include plan hash, source/artifact/asset hashes, authored/generated files, compiler version/hash, arguments, policy decisions and reproducibility limits (timestamps, compiler nondeterminism, external runtime inputs). Do not claim bit-reproducibility before measured evidence. Optional scratch root must be bounded local regular writable directory outside source/output/app-owned conflicts; private per-operation folder, owned markers and recovery journal. Recovery scan is explicit on startup/open, never auto-deletes ambiguous files; resume/restore/cleanup reviewed identities only. No idle polling or driver installation.

## Delivery tasks and acceptance

T1 Reliability boundary (worker reliability; independent): implement R1-R3,R7-R10 outcome contracts/providers. Acceptance: selected isolation cannot broaden permission; partial copies/failures/coverage/descendant uncertainty survive to results; no false confinement/cleanup claim. Static review during implementation; execute adverse-path checks only after T12.

T2 Canonical project persistence (core; depends approved DTO): schema migration, source kind, complete saved authoring state/drafts/trust reset. Acceptance: inactive/invalid drafts and all options survive save/open; selected PAF root preserved as source kind; no imported trust. Verify migration/draft/save interruption cases after T12.

T3 Session consumers (controller/core; T2): unify profile/config/images, guided/expert complexity and unsaved UX. Acceptance: every control edits canonical state; mode/tab/render cannot discard draft; Save/Discard/Cancel works. UI mockup before modifications; later WPF keyboard/layout check.

T4 Planner/executor (core; T2): full preflight + immutable captures + source-kind staging; adapter existing APIs. Acceptance: GUI/CLI/dryrun same diagnostics; existing PAF tree stays canonical; all targets share captured source/assets and stale reviews fail. Later plan/parity/change-after-review cases.

T5 Standard expert authoring (core/controller; T2,T4): profile/text/ISPP/Pascal/includes and line diagnostics. Acceptance: authored script truly changes artifact; guided edits lossless; unsafe/unreviewed compile-time effects blocked. Later compiler and install/upgrade/uninstall fixture coverage.

T6 Portable authored source/families (core; T2,T4): canonical INI consumption, actual trusted custom hooks/extensions, earlier mutation gate and full family handling. Acceptance: no inert controls; every requested field emitted/overridden/refused explicitly; gate precedes all mutation paths and existing data kept. Later real PAL and lifecycle fixtures.

T7 Branding capture/export (branding; T2/T4 integration): canonical image paths, single/Both/PAF capture, converted preview, setup icon/sidebar and consumable private-builder recipe. Acceptance: edit/infer/reopen state coherent; exported asset+recipe works offline; executable actually embeds intended art. Static source review first; binary/resource/render checks later.

T8 Batch/policy/scratch (core/controller; T4): local manifests/policies plus recoverable private scratch. Acceptance: no overlapping outputs, no policy trust escalation, accurate partial batch results, cleanup/recovery survives interruption. Later targeted failure/cancellation/recovery cases.

T9 Verbose CLI/GUI results/docs (controller; T1,T3-T8): navigable diagnostics/generated output preview, complete CLI parity and honest evidence/cleanup/isolation. Acceptance: concise summary + expandable actionable timeline; audit logs redact secrets; help/docs agree with executable paths. Preserve unrelated help changes. Later CLI envelope/exit/parity and manual workflow checks.

T10 Final static audit (independent auditor; T1-T9): source/diff/ownership/security review; reconcile complete R1-R11 and every audit capability with implementation locators. Acceptance: no source-level P1/P2 unresolved; no deferred requested features hidden as 'complete'. No execution yet.

T11 Qualification preparation (controller; can author alongside T1-T9): author focused regression fixtures/cases and declared owned lifecycle/artifact/GUI/performance commands; no execution. Acceptance: bounded source paths/fixtures, explicit execution interfaces and disposable isolation defined; exact command/toolchain evidence supplied by controller.

T12 IMPLEMENTATION COMPLETE GATE (controller+auditor; T10,T11): all requested product implementation and UI mockups complete, static audit reconciled. Only now authorize executable verification phase. If features remain, do not cross gate or claim completion.

T13 Final verification (controller/workers; T12): run actual pinned toolchain build and suites, raw vs PAF canonical artifacts, GUI/CLI plan parity, real standard+portable install/upgrade/uninstall on owned fixtures, custom code trust/consumption, complete branding embedding/rendering and PAF export recipe, offline/no-cert paths, isolation unavailable/config failures, descendants/registry coverage/cancel/cleanup, project restore/drafts, batch/policy/recovery and footprint. Measure startup time, idle CPU, working set/package size and build overhead using declared owned process. Report exact artifacts/commands/exit codes. Blocked environment gates remain incomplete; no source-only qualification.

T14 Remediation and signoff (controller/auditor; T13): targeted fixes, rerun affected gates, final independent review of final diff/evidence; verified GitHub PR/merge per user authorization and beta-only release policy. Do not fabricate runtime success or release readiness.

## Risks / resolved decisions

- Full expert text can contain compile-time execution; only the supported closed runtime-source subset compiles offline. Exact-source trust and immutable capture do not sandbox a compiler. Unrestricted text remains authorable/exportable and is explicitly refused for compilation.
- Existing PAF Data has distinct package semantics; preserve it with explicit plan preview rather than treating it as raw app payload.
- Sandboxie is optional installed external isolation dependency; unavailable means refused isolated run. Ordinary host observation stays separately acknowledged.
- Pinned upstream source availability is a prerequisite for earlier-gate/branding source patching, not permission to replace it with guessed behavior. Retain scope and report blockers until source supplied/prepared.
- Full native application source debugging (breakpoints/stepping/watch windows) is not a prerequisite for installer-script authoring; this audit did not establish that requirement. Compiler diagnostics and package lifecycle tooling are required.

## Initial public API freeze for implementers

These signatures are the initial integration contract. Extend additively when controller approves; do not fork independent planners or document stores. Types live in existing Core/Build modules. No executable implementation is specified here.

AppWrap.Core.Projects:

- ProjectSourceKind enum: RawApplicationFolder, ExistingPafProject.
- ComplexityMode enum: Standard, Advanced.
- PafProject.Authoring: nullable ProjectAuthoring (the implementation name for the authoring-state record), schema4 migration; older properties remain compatible aliases and unknown JSON retained.
- ProjectSession.Open(string root): ProjectSession.
- ProjectSession.Project: PafProject (get).
- ProjectSession.Authoring: ProjectAuthoringState (get).
- ProjectSession.Documents: IReadOnlyList<ProjectDocumentState> (get), with validated unique stable IDs. No mutable collection escapes; document Text is the explicit editing surface.
- ProjectSession.HasUnsavedChanges: bool (get).
- ProjectSession.CreateSnapshot(): ProjectSnapshot.
- ProjectSession.Save(): void; DiscardChanges(): void. Neither silently executes/builds.
- ProjectSession.SourceRoot/ProjectFilePath (get), OpenFile(projectFilePath), SaveAs(projectFilePath): project location and linked source location remain independent.
- ProjectDocumentState: Id, RelativePath, Language get; Text get/set; IsDirty get. Include unsaved custom/runtime-code text, not controls.
- ProjectAuthoringState contains SourceKind, Complexity, Version, MainExecutable, Targets, StandardSetup, PortableProfileText, document drafts, Images, ScratchRoot and PolicyPath; implementation uses current concrete record types where available.
- ProjectSnapshot: immutable Root, Revision, Project/authoring values, Documents and exact asset references. No mutable shared PafProject reference may leak through; clone/freeze values.

AppWrap.Core.BuildPlanning:

- BuildDiagnostic record: string Code, string Severity, string Message, string? Path=null, int? Line=null, string? Hint=null, string? Effect=null.
- BuildPlanResult record: BuildPlan? Plan, IReadOnlyList<BuildDiagnostic> Diagnostics; bool CanBuild derived from nonnull plan and absence of error diagnostics.
- BuildPlan immutable record: ProjectSnapshot Snapshot, IReadOnlyList<AppWrapInput> Inputs, ProjectSourceKind SourceKind, IReadOnlyList<BuildDiagnostic> Diagnostics, string PlanHash, string ScratchRoot. Additional exact source/backend/asset identities, effective document texts and requested review operations are required fields before execution integration; no live mutable document objects.
- PlannedAction record: stable action id, action kind, bounded path, current identity/hash and human-readable reason. Plan has RequestedActions and approved identity pins; caller supplies explicit review result, not a boolean imported from project JSON.

AppWrap.Build:

- BuildPlanningService(string baseDirectory, string stateDirectory).
- CreatePlanAsync(ProjectSnapshot snapshot, CancellationToken token): Task<BuildPlanResult>.
- BuildService.ExecutePlanAsync(BuildPlan plan, CancellationToken token): Task<IReadOnlyList<BuildResult>>. It refuses outstanding review operations; reviewed plan is created through an explicit approval adapter with checked action identities. Legacy BuildAsync/BuildBothAsync delegate to this same plan pipeline after preserving their existing expected-output/overwrite input semantics.
- Private branding recipe DTOs may stay Build-local; they reference Core snapshot asset roles without adding a second image state owner.

Reliability additions remain in existing Core/TestHarness and Core/Pipeline records with backward-compatible defaults: observation boundary, coverage issues, lifetime completeness and cleanup outcome; add Incomplete/Cancelled verdicts. RuntimeAudit partial outcomes use the same cleanup/coverage semantics. The reliability worker owns these additive types; core worker must not concurrently redefine them.

Controller coordination: reliability slice and branding slice approved to start; Core initial interfaces approved in principle and supplied to controller. SDK/runtime discovery reported by controller: SDK10.0.404/runtime10.0.15; VS2022/2026 available, cl requires documented environment. This is environment evidence only, not build proof.

## Per-family guarded official-template implementation and remaining audit map

Smallest genuine portable route extends existing tools/Prepare-PortableBackend.ps1 and its pinned Other/Source/InstallerWizard.nsi, reusing existing original upgrade guard helper and generated hook. Do not replace official installer semantics with a new installer. Add a version/hash-specific source transformation manifest and exact-count source anchors; reject unfamiliar upstream source. Insert one AppWrapPreMutation invocation after effective destination/app variant selection is settled, but before the earliest filesystem/registry/download/local-copy/legacy/plugin mutation on every install path, including silent/optional/legacy branches. The gate checks owned destination executables/launcher cleanup and aborts on refusal; no mutation family may bypass it. Retain late guard hook as defense in depth. Compile the patched private builder from captured matching source only in the later authorized execution phase. Archive matching patch/source/license/provenance with export recipe.

| Family | Existing module reused | Actual implementation obligation | Acceptance after implementation gate |
|---|---|---|---|
| DownloadFiles | InstallerRules.DownloadFilesRules + InstallerValidator.ValidateDownloads | Serialize both blocks, extraction/double-extract keys and integrity pins unchanged into effective installer INI; runtime downloads occur after guard; build does not fetch them | Owned runtime offline/network-failure cases preserve existing installation and report precise failure; build works disconnected |
| CopyLocalFiles | CopyLocalFilesRules + ValidateCopyLocal | Preserve exact supported registry/directory source discovery and package-relative destination, validate scope; official template consumes it after guard | Local fixture copy works and refused/absent source does not lose existing data |
| LegacyVersions | LegacyVersionsRules + ValidateLegacy | Emit existing 32-bit/OS rule groups, derive effective legacy destination/identity before gate, guard selected variant | Both modern and each authored legacy path invoke gate and preserve configured data |
| Plugin/CommonFiles | ValidatePlugin + metadata/installer docs | Keep authored PluginType/common-files semantics and exact supported template path selection; gate final effective target; do not infer a separate raw payload destination | Fixture installation into selected compatible host/common-files scope; bad host/destination refused before writes |
| Optional/preserve/remove/languages | Existing InstallerRules and merger | One authored document drives actual output; guard owns only documented mandatory keys, conflicts show diagnostics | Optional/silent choices and listed preserve/remove behavior match generated INI; Data untouched unless explicit reviewed operation |
| Services/LiveMode/compatibility | CapabilityCatalog + runtime custom source | Use exact backend-supported declarative mechanisms; where backend lacks a key, provide a concrete reviewed runtime custom hook with captured source, cleanup/recovery contract and explicit host privileges | Each enabled capability has an actual emitted consumer; unsupported backend variants have precise diagnostics, no success from UI-only state |

Compile-time source policy is a closed parser/allowlist, applied transitively before invoking the trusted compiler. Runtime macro names do not exempt their bodies. File/Icon/Include/LicenseData paths resolve only captured declared assets under owned scratch; forbid output-path commands and arbitrary compiler process hooks including OutFile overrides, !cd, !packhdr, !finalize, !system, !execute and indirect macro/preprocessor equivalents. Unknown/dynamic expansion that cannot be proven within policy is export-only, never executed after a trust checkbox. Inno output/include/source/preprocessor functions follow the same bounded policy. Template-owned compiler code is separately pinned trusted backend, not mixed with arbitrary authored text.

All audit non-R findings are assigned: inferred/canonical image state and image capture/export/preview to T2/T3/T7; complete project restore, inactive/invalid drafts and complexity/output separation to T2/T3; all authored INI/source consumption and existing PAF semantics to T4/T6; complete standard expert sections and compiler diagnostics to T5/T9; all blocked portable families to T6; local policies/batch/repro/scratch/recovery to T8/T9; structured diagnostic timeline/redaction/evidence labels/GUI+CLI parity to T9; offline/certificate/dependency separation spans T1/T4-T9; real Windows compile/lifecycle/media/accessibility/performance qualification to T13. Unknown decoder families and arbitrary application portability remain bounded honest limitations, not universal decoder/portability claims. Source-only tests cannot establish clean-machine/lifecycle behavior.

Public API freeze approved by controller with deep immutable snapshots, bounded atomic persistence and explicit in-session review/output identities. Early slice contracts are approved; full source implementation must satisfy the above acceptance before T12. No requested audit improvement is silently deferred by this specification.

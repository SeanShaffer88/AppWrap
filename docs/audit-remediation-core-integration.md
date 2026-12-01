# Independent Core, CLI and native integration audit

The actual compiler-required close-dispatch follow-up explicitly discards the returned DispatcherOperation: `_ = Dispatcher.BeginInvoke(new Action(Close));`. Current MainWindow.xaml.cs SHA-256 is `6C8978C464D8521569C9A9AABBBABE984BD48FFDCB46390494E4003D6FFCBFCB`; read/hash exit 0. **Approved**: this suppresses CS4014 while preserving queued dispatch and the previously reviewed Closing unwind; it adds no await or changed close policy. New candidate identity and observed clean-exit evidence remain separate gates.

### Recipe tamper fixture correction before suite9

Independent C2 source review: **APPROVED** frozen BrandingRemediationChecks.cs SHA-256 `E0606E037015EC2CA0CC69B5AD0F16F1BF03936D2B8164F82DAA62168DEEED33`. The fixture now supplies canonical generated appinfo and installer metadata so the real path-budget precheck can inspect valid inputs. It uses a new short owned temporary scratch folder and removes that folder in finally; this prevents evidence-root depth from masking the intended tamper check. Altered sidebar bytes must produce the exact `The exported package changed. Re-export its offline recipe.` error and must not reach the captured-package validation callback. Backend artwork nonmutation and reviewed-recipe hash rejection checks remain. The earlier `6590566...` candidate caught any UserInputException and was not approved as the requested precise regression; the final exact-message guard closes that test gap. No product validation or execution boundary was weakened. Source read/hash exited 0; actual build/suite9 remain separate gates, with no execution by C2.

### Fresh-window close reentrancy correction

Independent C2 targeted source review: **APPROVED** MainWindow.xaml.cs SHA-256 `DEE4093603C808E5E70C1717733ABA296AD36F1F5C365903B3A2F92FA6F70D60`. Retained candidate005 evidence reports Window.VerifyNotClosing/InternalClose from OnClosing when the clean workflow's awaits all complete synchronously. The changed terminal call schedules `Dispatcher.BeginInvoke(new Action(Close))` after the existing closingApproved/closingWorkflow assignments, allowing the initially cancelled Closing event to unwind before the final Close. Existing busy-operation cancellation, unsaved refusal/error return, state persistence, activity/preview bounded cleanup and final approved-close guard remain unchanged. No source-level modal or dirty-state bypass was added. Actual new-candidate compilation and repeated fresh clean exits remain required; neither is inferred from this static review. C2 executed no product/GUI/test here; hash/read checks exited 0. Private checkpoint and raw failure evidence remain outside the public source tree.

### CompilerEvidenceChecks newline assertion correction

Independent targeted C2 source review: **APPROVED**, test file SHA-256 `1A25DE03536C652E0DDAD11858E3F2C65B15AB54C7E37D28035D74DD8ED896B7`. The assertion at line 18 normalizes expanded text through existing CapturedSourceClosure.NormalizeLines before splitting and comparing the exact original mapped line. The helper at AppWrap.Core/BuildPlanning/CapturedSourceClosure.cs73 converts CRLF/CR to LF; it does not trim content or change the origin index. Thus the Windows AppendLine newline representation no longer creates a false mismatch, while the exact `DetailPrint included` and effective-line mapping checks remain. No product mapper, security assertion, suite selection or skip changed. Actual suite8 outcome remains a separate evidence gate. C2 did not run tests or a product executable.

Status: preliminary source review in progress, 2026-11-28. Not final sign-off. Reviewed current uncommitted working tree at baseline `08552022ab3cc3299ed508794679930fef734034` in `%USERPROFILE%/Repo/AppWrap-remediation-20261128`. The owner is still changing compiler-origin/recipe finalization and preparing a frozen packet; those changes must be reconciled before this review can close. GUI scope belongs to C1 and is not duplicated here.

Only source/documentation reads and read-only file identities were inspected. No script, parser, compiler, build, tests, GUI, probe, fixture or installer was executed. Applicable security/code-review skills and the canonical remediation plan were read; executable skill steps are deferred by the user's implementation-before-execution constraint. Earlier C1 source-policy S1/S2 and reliability Q1-Q3 correction reviews are reused as scoped source evidence, not runtime qualification.

## Findings requiring correction or explicit reconciliation

### C1 — P2: failed Save As changes the live session's destination and path base

`AppWrap.Core/Projects/ProjectSession.cs:142-145` rebases PolicyPath/SourceFolder, changes ProjectFilePath and Root, and replaces savedFileHash before calling Save. If Save refuses a changed destination or fails writing/moving the pending file, those in-memory changes remain. Subsequent Save targets the failed Save As destination rather than the last successfully saved project; relative policy resolution and other session consumers also see the new Root. Callers report the save failure but do not restore the session. This violates the transactional Save As behavior required by canonical project persistence.

Suggestion: stage destination and rebased authoring state, publish successfully, then commit session state; otherwise restore the complete old file/root/hash/saved-json and authoring graph while preserving current unsaved documents and approvals. The controller confirmed the requirement and assigned a targeted fix. Re-review the fix and failure-path authored regressions before closing this finding.

### C2 — P2: CLI review requests give plugin hooks the wrong approval purpose

`AppWrap.Cli/ProjectBuildCommands.cs:163-171` emits purpose `installer` only for `PafLayout.InstallerCustomPath`. A canonical `Other/Source/PortableApps.comInstallerPluginCustom.nsh` hook falls through to `source-include`. `AppWrap.Build/RuntimeSourcePolicy.cs:62-75` recognizes both canonical installer hooks and requires purpose `installer` for both. Thus following the CLI's emitted exact review request does not authorize the plugin hook, and the unattended build remains blocked despite an unchanged reviewed hash.

Suggestion: classify RuntimeSourcePolicy.PluginInstallerPath alongside InstallerCustomPath in the purpose selector. Keep the independent exact path/hash/RuntimeSource checks; do not weaken the runtime policy to accept include-only root approvals.

### C3 — P2: download prohibition does not cover supported custom runtime consumers

`AppWrap.Core/BuildPlanning/OrganizationBuildPolicy.cs:42-43` checks AllowRuntimeDownloads only against declarative `[DownloadFiles]`. AllowRuntimeCustomSource defaults true and is independently checked. `AppWrap.Build/RuntimeSourcePolicy.cs:40` explicitly permits inetc::get/post and NSISdl::download/download_quiet in reviewed runtime hooks. A policy with downloads false and custom source true therefore accepts a reviewed hook with a direct supported download instruction; the runtime action violates the policy's advertised download prohibition. Broader Exec/System/Pascal actions cannot be proven network-free by the present grammar either.

Suggestion: fail closed on active arbitrary custom runtime consumers when downloads are prohibited unless a supported restricted grammar can establish the relevant capability. If the policy intentionally means declarative downloads only, that narrower semantics requires explicit product/spec reconciliation rather than silently claiming all runtime downloads are disabled.

### Open requirement reconciliation: multi-project batch and build records

The approved specification at `docs/audit-remediation-plan.md:81` requires a versioned ordered multi-project batch manifest, per-item overrides, continue-on-error/cancellation behavior, complete preflight before first execution, cross-item output/scratch overlap refusal and aggregate partial results. Current Core/Build/CLI search finds only same-project paired outputs (`BatchBuild.cs`, `BatchArtifactPublisher.cs`), with no multi-project manifest/command route in CommandRouter. The controller has been asked whether this implementation remains pending. Paired installers alone do not satisfy this requirement.

The same specification at line 85 requires compiler version/hash/arguments, authored/generated files, policy decisions and reproducibility limits in build records. Current `AppWrap.Build/BuildRecordStore.cs:14-22` includes input/source/output hashes and draft identifiers/hashes, but compiler execution is a constant descriptive string. It does not persist actual argument/version records, effective generated-source identities, policy outcomes or concrete reproducibility limits. Final owner mapping must establish where those durable records are supplied or complete the receipt implementation.

## Positive preliminary source observations

- Schema 4 migration preserves unknown root properties; nested authoring/document extension data is retained. Nullable/collection shape checks protect normal project parsing. Invalid and inactive drafts are stored independently of presentation complexity; session-only approval state is not serialized into the project.
- ProjectSnapshot serializes its durable graph once, returns new parsed Project/Authoring values and deep-clones document extension data. BuildPlan clones mutable profile INI graphs, authored documents and standard setup. Editing a returned view does not mutate the canonical snapshot by inspection.
- CreatePlan is read-only in its intended interface, validates documents/configuration, snapshots source/backend trees and outputs, pins selected tools, and records replacement review diagnostics. ExecutePlan recomputes and compares the canonical plan before creating private scratch; source/backend/image captures are hash-compared before compilation. Existing output replacement requires explicit paths belonging to the plan.
- Both output targets consume one captured source/branding selection. Portable staging preserves ExistingPafProject layout, places raw input under App/Payload, and routes DataOnly/ProfileDefined choices through explicit validation and limited upgrade-scope diagnostics. Inactive PAL custom source is kept without claiming it was compiled.
- Pinned template v3 patches a private verified template before its main SectionIn RO/SetOutPath and mandatory guard macro. The prior ShowFinish SetOutPath belongs to the completion callback rather than an earlier install phase. Include roots are explicit; canonical runtime hooks are resolved through the reviewed closed-source policies before use. Final transitive include/recipe/changed-file reconciliation is still pending.
- Native guard accepts bounded root-relative lists with one primary plus at most 15 additional payload arguments (argc <= 20), canonicalizes every relative .exe target, rejects unknown modes and preserves the legacy four-argument, root-relative and preflight-only modes. It closes exact queried image/PID/creation identities, uses bounded WM_CLOSE/waits and re-enumeration, and does not force-terminate, elevate, start processes, access the network or persist state. ABI and actual upgrade behavior are unexecuted.
- File publication uses reviewed destination hashes, non-overwriting pending commit, preserved backups and durable recovery maps. Recovery import is inspection-only and grants no mutation authority. Paired publication defers cancellation through commit/rollback and retains changed/unrestorable outputs with explicit recovery evidence. Windows interruption/rename/cleanup qualification remains pending.
- CLI calls the shared canonical planner/executor, exposes stale-hash RuntimeSource approvals, rejects dry-run mutation, and maps usage/validation/operation failures to 2/3/4. Reliability report verdicts remain nonzero when incomplete. Exact target behavior, malformed-input refusal and failure serialization still need final reconciliation/execution.

## Initial read identities

These SHA-256 values identify the initial inspected source, not executable qualification. They must be compared with the final frozen packet and changed files re-reviewed.

| File | SHA-256 |
| --- | --- |
| AppWrap.Core/Projects/ProjectSession.cs | 11B83166183C13830BD107417E694AF1E6F76E3DD7F307B365B479F9F68A5329 |
| AppWrap.Core/Projects/ProjectAuthoring.cs | 1778C59D71639D791E13C551C1E2BEEF2DEEC3BA681443A902ED99970690D660 |
| AppWrap.Core/Projects/PafProject.cs | 94F70F5EF195D3B2CAD3A4EA079A55139F07737716A8F143CF60E02A19A77CFA |
| AppWrap.Core/Projects/ProjectStore.cs | 1406FF3D534CFB424EA66E672A297B50BC86488CACA1186BAEF638A993CE101A |
| AppWrap.Core/Projects/SourceSnapshot.cs | 40FE1B26D8839F6D95AB6513654EE4AD29E4F4D27AB4BCA23BD7097FDE19A35C |
| AppWrap.Core/BuildPlanning/BuildPlan.cs | DAF257D817F872F5068C5970CCAEA89222EBB808F15506CD8493A360FEF32C98 |
| AppWrap.Core/BuildPlanning/OrganizationBuildPolicy.cs | FB770FD6E21FD14297961CB34860E146CCB1955B1FEB11C2D703DB2BD56A2569 |
| AppWrap.Generators/UpgradeGuardGenerator.cs | C7F1644D255FBAE5A723065342C0EDDBA4E8B48D45A652A61B89525514ACCF00 |
| native/UpgradeGuard/UpgradeGuard.cpp | 03E21208539977B4956BAC6762CB38F8570A5FDE001C30C1E343D32C430D5FE3 |
| AppWrap.Build/ProjectExecution.cs | 009F29D3AD689647AC26EBA1BC085EF3975FA4C8E8C37D5C11D8136212A52FED |
| AppWrap.Build/BuildPlanningService.cs | 461453514D21F209A37918BF6673AD2E4479CDAE2FA5604AFBDABA4F786DB438 |
| AppWrap.Build/BuildRecordStore.cs | CF15F7CDD9C3243AD6A2BEACF96672CDABF1AEB39DF9A6E9A911A0236D40A731 |
| AppWrap.Build/BuildProcessEnvironment.cs | 41C67118E76B36713DD3F6C929DFBC141EBA569F7BA2E4DEBC90CBFFD2335172 |

Source hashes were obtained with Get-FileHash in a bounded read command (exit 0). Writing this report through apply_patch provides no exit code. The initial reports' corrected PowerShell escaping concern is closed and is not a finding here. Setup uninstall inventory is assigned elsewhere; it is deliberately excluded until its corrected frozen source is available. Final sign-off requires the final source packet, closed findings, completed requested implementation and the later comprehensive verification evidence.

## Full Core candidate review and correction reconciliation

Reviewed the current 61-member checkpoint `outputs/remediation/core-cli-source-checkpoint-20261128.json` with SHA-256 `72F97608D540AA42B066CEF33CF3E964F3BF7866648647E4A7D624203008F2C8`. Bounded source-member SHA comparison returned exit 0 and found only `AppWrap.Core/BuildPlanning/MultiProjectBuild.cs` changed relative to the checkpoint; batching remains separately owned and unreviewed here. The checkpoint identifies the inspected Core/CLI/native/generator/recipe/receipt/origin/regression candidate; it is not an executable validation record. No product/script/parser/compiler/test/GUI/probe/fixture/installer was executed.

C1 is addressed at source: SaveAs now restores ProjectFilePath, Root, savedFileHash, savedJson, PolicyPath and SourceFolder when Save fails. Existing documents/approvals remain in the session; successful Save commits its normal state. The authored failure regression checks the identity/path restoration. C2 is addressed at source: both canonical installer hook paths now produce the installer approval purpose. These source corrections do not establish actual failure-path or unattended-build results.

### C3 residual — P2: policy classifies mutable display language rather than actual runtime consumers

The download-policy correction conservatively refuses custom runtime source, but `OrganizationBuildPolicy.Validate` still detects it using exact `document.Language is "nsh" or "nsi" or "iss"`. Project JSON permits any non-null Language string. RuntimeSourcePolicy and OwnedGuardSource choose the actual installer/launcher consumers by canonical RelativePath, independently of that field. Thus the same canonical hook with Language `text` or `NSH`, nonempty runtime instructions and a valid exact source grant bypasses AllowRuntimeCustomSource=false and the new downloads-false custom-source refusal.

Suggestion: derive active runtime consumers from normalized canonical paths and actual selected target/execution mode, with case-insensitive comparisons; the editor's syntax-label field cannot authorize capabilities. StandardSetup content must remain independently covered. Add authored regressions using misleading/mixed-case language labels before the final execution phase.

### C4 — P1: recipe and public non-profile Existing PAF routes bypass compiler-facing INI validation

`AppWrap.Build/RecipePackageValidation.cs:14-65` validates source guards, embedded helper, launcher custom source and identity. It never validates the actual captured appinfo.ini/plugininstaller.ini or installer.ini with the shared compiler-literal and installer path/capability rules. `BrandingRecipe.CompileAsync` then runs the trusted wizard over that package. The wizard's `third_party/portableapps/Other/Source/InstallerWizard.nsi:252` writes INI values directly into compiler text using `!define ${Variable} "${Value}"`. Quote/backtick/control characters, `${...}` and `$%...%` therefore remain compiler inputs. An externally reviewed recipe hash binds bytes; it does not grant compile-time source/environment access.

There is a second route to the same boundary: a public BuildService call using ExistingPafProject with no profile/authored metadata passes SnapshotFromInputs without constructing a metadata profile. BuildPlanningService's existing literal loop only runs when profile is non-null, and its generator preflight does not pass source metadata text. Later PortableBuild reads the actual existing metadata at lines 59-60; PortableAppsGenerator.Generate at lines 27-35 returns it wholesale for ExistingPafProject. PafValidator checks normal PAF semantics but does not enforce the compiler-literal refusal. Normal session-based GUI/CLI captured metadata is guarded; that does not cover this direct adapter.

Suggestion: centralize the exact compiler-facing INI safety and semantic checks, apply them to actual canonical metadata/installer captures in every route, and recheck immediately before the wizard consumer. Include plugin metadata, non-profile Existing PAF, recipe and normal captured/profile paths. Preserve original unsupported text for export with a precise diagnostic; do not silently escape it into changed runtime values.

The public `BrandingRecipe.CompileAsync` additionally accepts a caller-supplied validator delegate as its only semantic source gate. Consumers can pass a no-op delegate (the authored test source does so). Production RecipeBuildService supplies the validator, but the public modular API can bypass it. Mandatory validation should be unconditional in the public compile boundary, with explicit approvals; any callback may only add checks. Alternatively internalize the low-level compile operation and expose only the validated public route.

### C5 — P2: successful receipts still omit effective generated compiler-input identities

The revised CompilerInvocationEvidence records actual attempted outer executable SHA/FileVersion and bounded argument structure with path placeholders, and BuildRecordStore now includes policy effect codes and current source grants. This addresses most of the earlier receipt gap and honestly distinguishes nested wizard invocation from observed outer commands. However, a successful Standard receipt does not hash the effective generated package.iss consumed by ISCC. CompilerFailureEvidence copies that source only after failure; invocation records contain executable identity/arguments, not generated input hashes. Equivalent effective generated-input identities should accompany other direct compiler invocations where possible. The canonical specification explicitly requires authored/generated files in reproducible records.

Suggestion: record bounded path-placeholder/SHA-256/byte identities for effective generated compiler sources immediately before invocation and serialize those identities into successful receipts. Retain the explicit compiler nondeterminism and unobserved nested-command limits; no byte-identical output claim is needed.

## Additional source observations from the full candidate

- Native Canonical now opens final components with OPEN_REPARSE_POINT and checks opened attributes/final paths. ValidateDestinationTree visits all existing selected-destination descendants before preflight-only return or process action in every ABI mode; it rejects reparses/uncertainty and bounds entry/depth/time checks at 50,000/40/8 seconds. The four-mode junction regression and outside-marker assertion are authored but unrun. This is source-level path preflight, not a guarantee against later filesystem races or a measured wall-clock bound on blocking OS I/O.
- CapturedSourceClosure carries explicit document/original-line provenance while inlining reviewed includes. StandardSetupResolver copies only unchanged lines into original-line maps; merged/transformed/generated lines retain effective-source fallback. CompilerFailureEvidence copies only registered sources, validates registry filenames/line shapes, bounds file/byte counts, and does not open paths reported by compiler output. Actual compiler diagnostics and native resource behavior remain untested.
- Recipe namespace regeneration archives the prior complete namespace under Other/Source/AppWrapHistory/<unique>, generates into a separate temporary namespace, and merges only collisions whose old hashes match the prior receipt. Unknown top-level/nested files remain canonical; preflight enumerates known generated conflicts and overall inventories bound repeated history growth. An unowned namespace is refused with resolution guidance. No linked input tree is modified by this output-stage regeneration. Rebuild/recipe/self-include behavior still needs the corrected semantic gate and later actual qualification.
- Recipe source bytes are read/hash-bound together; backend and captured package inventories are compared before compilation. File captures use opened-file final-path verification and non-overwriting creation. Normal planner image/backend/source identity checks and durable publication maps remain intact in the inspected candidate.
- Null policy collection/root regressions and failed SaveAs/origin/effective-source regressions are authored, not executed. PafProject performs collection/text shape checks; numeric values for presentation-only enum fields are still not explicitly rejected at parse time. Final malformed/unknown-enum cases should produce structured validation rather than fallback behavior.

Current verdict remains **changes required** for C3-C5 and complete batch/Setup/final-delta reconciliation. The current native binary and modified wizard pin intentionally remain historical/pending; source inspection does not bless their ABI or permit claiming final artifact readiness. Park this audit while owners make the targeted corrections; re-review exact changed source and all new batch/Setup integration before the implementation-complete gate, then independently review the later comprehensive verification evidence.

## Targeted C3/C4/C5 and public PAL correction review

Reviewed the refreshed checkpoint/source and authored CompilerBoundaryChecks/PalChecks changes. Initial 65-member checkpoint SHA-256 `29A57F863EBC7E6EBDCFC292C09C266E87558D7CE4BA1BE9E083F9B3CBA17E37` matched all listed working-tree members in bounded hash inspection (exit 0). During review, a targeted dependency correction was frozen in checkpoint SHA-256 `E1246FEBC72CB6682684B6095C8FB1954377B8B2E6AA860B60C52BA4371C778A`: PafLayout.PluginInstallerCustomPath is now canonical in Core, OrganizationBuildPolicy references that Core constant, and Build.RuntimeSourcePolicy keeps its public constant as an alias. This fixes the initially found unresolved Core-to-Build symbol without adding a reverse assembly reference. No build was run to obtain that source finding or closure.

C3 is addressed at source: HasActiveRuntimeSource no longer consults Language. It selects both installer hook paths case-insensitively, selects launcher source only for active PAL/non-DataOnly consumers, and treats StandardSetup content independently for Standard output. Thus inactive authoring does not become a blanket prohibition and actual runtime hooks cannot bypass restrictions through editor-language labels. The authored source checks cover text/NSH labels and case-varied canonical paths.

C4 is addressed at source in the inspected actual routes:

- PortableCompilerInputPolicy centrally rejects compiler expansions/quote/backtick/controls in actual metadata and installer values and applies parser/installer/download/path/plugin identity semantics. ValidatePackage supplies normal PAF metadata validation as well.
- The planner loads bounded canonical INIs for Existing PAF public inputs even without a supplied profile/document list, validates the effective generated/merged values, and retains those effective inputs in the execution plan.
- Portable staging validates the actual captured canonical package before PAL/shim/wizard execution; the wizard build path repeats that captured check nearest the consumer.
- RecipePackageValidation reads the actual captured appinfo.ini or plugininstaller.ini plus installer.ini before composing guard identity. Authoring metadata cannot replace those effective values. The low-level callback-driven BrandingRecipe.CompileAsync is internal; public RecipeBuildService supplies the mandatory validator. No public no-op-validator route remains.
- Public PalCompiler validates the actual supplied profile, shared metadata/installer boundary, actual captured package and exact actual launcher-INI agreement with generated validated profile before compiler selection. Existing custom source must still match exact closed-source expansion/current approvals. This is validation of compile inputs, not approval of runtime application behavior.

C5 is addressed at source: invocation records now include explicit generated-source/configuration/resource placeholder paths, purposes, SHA-256 and byte identities. Known Standard/PAL/raw-shim/portable/recipe call sites declare those inputs before ProcessRunner records the attempted invocation. Evidence has 256-file, 64-MiB/file, 256-MiB input and 256-KiB record limits. FileVersionMetadata is expressly file metadata; it is not misreported as a version probe. Nested wizard-generated compilation remains honestly source-defined rather than independently observed. Successful records contain identities rather than raw source text.

### C6 — P2: existing PAL argument assertions conflict with the intended /NOCONFIG contract

`AppWrap.Generators/PortableLauncherGenerator.cs:89` prepends /NOCONFIG in PalLaunchArguments.Build. `AppWrap.Tests/PalChecks.cs:74-86` still expects an argument array beginning with /O and lacking /NOCONFIG, then expects six arguments with no conditional define. The actual new contract has seven in that case. These authored assertions necessarily disagree with the intended generator and would reject the protected invocation when the suite is eventually run.

Suggestion: update the exact expected array, count and ordering comment to retain /NOCONFIG first. Do not weaken/remove the compiler guard to satisfy the old expectations. This is a source comparison, not an executed failing-test result.

The prior snapshot/SaveAs/plugin/origin/native/namespace findings are reused with their source limits. Current targeted verdict: C1-C5 source corrections accepted; C6 and final batch/Setup correction integration remain open. All compilation, parser, script, test, GUI, probe, fixture, installer and performance verification remains unrun. Only this audit addendum was written; apply_patch exposes no exit code.

## Final pre-execution closure

C6 is source-closed: PalChecks now expects /NOCONFIG first, the exact guarded array, seven plain arguments and the first-flag assertion. The final project-load delta additionally validates all six typed authoring enums plus Targets members/OutputPaths keys with field-specific refusal, while retaining valid legacy numeric members and exact RawFields drafts. The authored regressions include every invalid field/collection and an unchanged refused-file assertion; no test ran. Final checkpoint SHA-256 `F3180E12EBE2656CC403934C1FF82FB76C741FCC4E5697BCDB16F5C557A4577E` and all listed source hashes match (bounded read exit 0).

Independent C1 batch T1, GUI G1-G5/G2 polish and self-Setup S3 closures have been reconciled with the actual batch CLI route and Program registrations. All assigned known source findings C1-C6 and the structured-load note are closed within the reviewed scope. The consolidated pre-execution approval and mandatory unrun artifact/runtime gates are in audit-remediation-source-gate.md. This is source-only sign-off; historical native/wizard binaries, actual prepared fixture configuration, all compilation/tests/lifecycle/UI/performance checks and final evidence review remain pending.

## Compiler path-budget correction review during renewed execution hold

Reviewed current CompilerPathBudget and its planner/portable/PAL/recipe call sites plus authored ProjectPlanningRemediationChecks. No parser, script, compiler, build, tests, CLI, GUI, probe, fixture or installer was executed during this review; the renewed UI implementation hold remains intact. Earlier observed qualification results supplied by the controller are not treated as results for this new source delta.

**Changes required: PB1/PB2.** The proposed 259-UTF-16-character budget addresses the observed legacy NSIS private-path failure without silently changing scratch storage or public identities. The fixed appwrap-build-32-character-nonce and target-index forecast matches ProjectExecution; recipe staging forecasts its separately nested recipe-32-character-nonce. Actual shared planning emits CompilerPathLimit and returns a refused plan without directory creation or tool invocation. Direct PAL/portable/recipe callers have actual-path checks; output filename substitutions match the pinned wizard except for PB1.

### PB1 — P2: language defaults and case semantics disagree with the wizard filename

`AppWrap.Build/CompilerPathBudget.cs:InstallerArtifactPath` uses `Language ?? ""` and a case-sensitive `language != "Multilingual"`. The pinned `third_party/portableapps/Other/Source/InstallerWizard.nsi:730-735` replaces missing/empty language with English before constructing its filename. A valid authored INI with no Language consequently receives `_English` at execution, while the forecast only appends `_`; both planned and actual helper checks undercount seven characters and can allow a true output path above 259.

The wizard's subsequent `${If} ... != "Multilingual"` is case-insensitive: its pinned LogicLib.nsh:158-163 implements _!= through _==/StrCmp. Therefore valid multilingual/MULTILINGUAL values produce no language suffix, while the C# forecast incorrectly adds one and may falsely refuse a supported scratch root.

Suggestion: normalize missing/empty language to English and compare Multilingual with OrdinalIgnoreCase before substitutions. Author missing, empty and case-varied language filename/boundary regressions. Retain effective authored AppID/DisplayVersion/PluginName and online-suffix handling.

### PB2 — P2: DataOnly routes are checked against inactive PAL compiler paths

`CompilerPathBudget.Validate` unconditionally adds the PAL backend script and launcher INI whenever the profile's ExecutionKind is Pal. Actual `PortableBuild.cs:132` sets palProfile to null for DataOnly and never invokes PAL for that route. An otherwise valid data-only plugin retaining inactive PAL settings may therefore be refused solely because a hypothetical PAL script/configuration path exceeds the limit. This contradicts the accepted active-route-only scope and lossless inactive authoring.

Suggestion: guard this PAL-specific forecast with the same non-DataOnly active condition used by writesLauncher and actual palProfile. Author a data-only plugin case at a path length where the hypothetical PAL path exceeds the budget but all actual route compiler paths fit. Existing prebuilt PAF/no-compilation paths should continue avoiding hypothetical launcher outputs.

The source regression cases currently cover deep-scratch refusal/no writes, explicit shorter scratch, actual-path refusal and authored app/plugin filenames, but not PB1/PB2; they remain unrun. No filesystem boundary expansion or source mutation was found in the path-budget implementation itself. GUI/CLI both receive the shared structured diagnostic and explicit shorter-local-scratch guidance. Actual managed compilation, expected diagnostic rendering, boundary execution and affected regressions require the renewed implementation-complete gate.

Initial read identities: CompilerPathBudget.cs SHA-256 `159E23FA7DDB8414F861AEB6873AB5108FA7B5F8B9AB646121FFD794BECE29D2`; BuildPlanningService.cs `87A2845AE2E03D57E310FC9E57982C3C899E2CFB999202AEA4AAA8947CBF620F`; PortableBuild.cs `2895B53181208CF57A3BA1D9EF69B7F26F40D18189A2C930F7B60AEE63305777`; PalCompiler.cs `C62A5DD9F4E3D489A6C5CA06A7E5C55A7BCC5CC7B17C5DE95F5C6292BA56AF97`; BrandingRecipe.cs `A0D16B09E4B1683AA550B0468B3E80A965A66546901760F54C2EC72989169F0F`. Read/hash command exit 0; report patch tool does not provide an exit code.

### PB1/PB2 targeted source closure

The corrected frozen checkpoint SHA-256 is `21E9C2A524363A491E590608489B36EF78714DFAB04181B103AA78A537325060`; every listed source-member hash matches current files (bounded read/hash command exit 0). PB1 now maps missing/empty Language to English and compares Multilingual with OrdinalIgnoreCase, matching the pinned wizard/LogicLib semantics. PB2's PAL-specific paths now require writesLauncher, preserving the actual non-DataOnly active-route condition.

Authored regressions add absent/empty-language exact-259/over-260 boundaries, all three Multilingual spellings, and a DataOnly PAF component retaining inactive PAL text at a deep scratch root. These source cases exercise the reported mismatches and preserve the inactive text. **PB1/PB2 are addressed at source level; no additional finding in this targeted delta.** This does not establish boundary execution or final compiler success. All new path-budget cases remain unrun under the renewed Home/UI implementation hold; the separate Home and owned WPF harness source gate has not been reviewed or approved here. No product/parser/script/compiler/test/CLI/GUI/probe/fixture execution occurred. Only this audit append was written; apply_patch provides no exit code.

### Candidate004 recipe scratch and qualification assertion delta

Independent targeted static review, 2026-11-28: **no new P1/P2 blocker found in this delta.** RecipeBuildService's additive optional scratchRoot is wired through the actual recipe CLI parser and execution route. Explicit roots must already exist, pass local/reparse/protected-path checks and remain disjoint from the inferred canonical package root, pinned backend and reviewed output (both containment directions). A fresh nonce child carries an ownership marker; cleanup deletes that child only after path/marker checks. Failure cleanup reconciles nested retained-workspace evidence after successful parent removal, or reports the retained child. Mandatory recipe hash, captured-package validation, pinned backend and output identity publication remain in force. The recipe receipt records a root-path hash, observed creation time and workspace nonce; it does not add the literal scratch path to the ordinary receipt. Default Data/RecipeBuilds remains unchanged.

RecipeScratchChecks covers CLI plumbing, safe separate roots, protected/missing/overlapping roots, mandatory hash rejection with no publication and owned-child cleanup, and linked-root refusal. Program registers it. These cases preserve the prior security contracts. CompilerPathBudget retains the already approved missing/empty-English, case-insensitive Multilingual and active non-DataOnly PAL route conditions; no silent scratch fallback was added.

FixtureLeaky now validates the explicit USERPROFILE/TEMP/TMP/LOCALAPPDATA/APPDATA values against one appwrap-test-GUID root and the copied package path, checks all existing ancestors for links, and refuses before its package/profile writes. The negative test supplies an owned deliberately invalid environment and requires exit 4 with no package data or roaming write. This review does not duplicate or approve any separate KnownFolder concern assigned to the implementation owner. PafPackageChecks retains byte-exact owned-helper comparison and absence of absolute build-machine paths while updating its expectation to the actual common package-root macro. The payload-hook negative still requires UserInputException for both format routes; it no longer depends on obsolete diagnostic wording. No product security check was removed by these assertion corrections.

Read-time source SHA-256 identities (hash reads exit 0):

| File | SHA-256 |
| --- | --- |
| AppWrap.Build/RecipeBuildService.cs | 9BBC3E32D228D98B4DEABC183ED66B8CE1E7D50375F345D12903DD8FB9A64B2D |
| AppWrap.Build/BuildRecordStore.cs | EF199DCFA39DB9C7A5231601AD8D52C76769FF12EF70DAF2F94A974A8A722E41 |
| AppWrap.Cli/CliArguments.cs | 58E92F3D1481C20E722742CE407A5E0D43AC8297F92EA2B6642F5641F9D9F420 |
| AppWrap.Cli/ProjectBuildCommands.cs | 32AADCDAEFED0105200057592E473D1546A735A5EBED8F1A853896391410F7F5 |
| AppWrap.Build/CompilerPathBudget.cs | F85B27814EB351AD568AE972648997A8E334F588B0E6B2ECD8208011CF1E038F |
| AppWrap.Tests/Program.cs | 7506917B211463BB0DACF3560F2A49C0EC39D4C6EE73863DC55320CB4506844B |
| AppWrap.Tests/RecipeScratchChecks.cs | 9947AA7DCDB733123D41B536639AF9297052F74DDF172BB48CA1F5EB780EC2C9 |
| AppWrap.Tests/TestHarnessAsyncChecks.cs | B1F0D09CECD03262EA0F29E8F6F595336FD94FC0DF8E3CE9592A9F44D10D1A62 |
| AppWrap.Tests/PafPackageChecks.cs | 05EDAA641DCDE6A3416E53DCC8493941D5A166A965221240E44E4F2CFAA44D6C |

Actual evidence is still incomplete: shared retry5 receipt `20261128T235400069Z-8b01161d68f34aafb0aa12f60ad62179` records runner/process exit 1 at 23:55:40Z, with terminal failure at PafPackageChecks113 (obsolete payload-hook message matching). The corrected assertion requires a subsequent real run. This is source approval, not full-suite or candidate004 runtime approval. C2 ran no compiler, suite, CLI, GUI, fixture, harness or installer in this review. Exploratory reads with incorrect globs/paths were corrected; they are not successful checks. Only this report was modified.

# AppWrap architecture

Current remediation source contract, November 29. Comprehensive executable verification is deferred until all implementation is complete. Historical qualification documents describe their named snapshots and do not certify this candidate.

## Module map

| Module | Responsibility | Dependencies |
| --- | --- | --- |
| AppWrap.Core | Input rules, naming, lossless profiles, canonical project session/snapshot, diagnostics, policy and captured-source closure | .NET |
| AppWrap.Generators | Standard setup resolution, metadata, PAL configuration, launch shim and owned upgrade hook | Core |
| AppWrap.Imaging | Bounded Windows-native decoding, icon families, sidebar conversion and preview | WPF |
| AppWrap.Build | Read-only shared planning, frozen captures, pinned compiler adapters, branding recipe, publication/recovery and explicit runtime observation | Core, Generators, Imaging |
| AppWrap.Gui | Native Standard/Advanced views over one session and the shared plan | Core, Build |
| AppWrap.Cli | Structured command/help interface over the same session/plan and explicit observation services | Core, Build |
| AppWrap.Tests | Meaningful pure, compiler, native/runtime and lifecycle checks with evidence scoped to actual execution | Relevant modules |

Module import does not start processes, timers, downloads or telemetry. Authoring and building remain offline; no certificate is required. Explicitly authored generated-installer runtime downloads are separate from build operations. No packaging path runs a packaged application or vendor installer.

## Canonical state and dependency direction

PafProject schema 4 retains legacy fields and unknown JSON. ProjectSession is the editing authority; project/configuration/profile/code/image views update its authoring state. Standard/Advanced controls presentation, independently of Standard installer versus PortableApps/PAF format. Save/Save As persists a complete project, including invalid/inactive drafts; source-file export is explicit. ProjectRoot and linked SourceRoot are distinct. See [project-model.md](project-model.md).

Immutable ProjectSnapshot stores the complete revision. Public graph access returns copies. BuildPlan input access also returns independent mutable graphs; execution derives authoritative inputs again from the frozen snapshot. Imported data never grants runtime-source trust.

## Planning and capture

BuildPlanningService.CreatePlanAsync performs only bounded reads and hashes. GUI review, CLI --dry-run, actual builds and legacy BuildAsync/BuildBothAsync adapters share it. It validates layouts, modes, exact docs/includes, required tools/assets, image decoding, local organization policy, source/output/scratch boundaries and current output identities.

ExecutePlanAsync replans and checks PlanHash before mutation, creates unique positively owned local scratch, captures the source once and verifies it, captures/converts branding once, and snapshots/verifies private tool trees. Every format uses those same authoring/image bytes. Standard compilation reads the source capture directly; the final portable target can consume it by moving, avoiding redundant full copies. A non-final portable target needs a separate frozen copy.

Raw sources wrap under App/Payload. Existing PAF sources retain canonical App/Data/Other/help layout. Real plugininstaller.ini metadata supports App/CommonFiles components. DataOnly and ProfileDefined launch kinds avoid invented EXEs. Targets without a known exact EXE receive destination-validation-only upgrade scope, with explicit external-host limitations.

## Compiler boundaries

StandardSetupSourcePolicy and StandardSetupResolver compose actual structured ISS sections, raw ISS and runtime Pascal with mandatory output/identity ownership. Authored local compiler inputs are checked in the source capture. Generated runtime event handlers compose through official Inno event attributes. Unsupported unrestricted ISPP is preserved export-only.

RuntimeSourcePolicy accepts supported PAL hooks and CustomCodePreInstall/PostInstall/OptionalCleanup bodies through a closed grammar. CapturedSourceClosure expands only literal, bounded, exactly reviewed local includes. Trust is current-session exact path/hash/purpose/scope; save/import/edit cannot silently grant or retain it. ServiceN remains disabled in pinned PAL; explicit reviewed runtime custom source is the available expert mechanism, with no hidden service installation/elevation.

All NSIS compiler routes use /NOCONFIG and private fixed environment/search paths. The pinned installer template is modified only in a private clone. Its reproducible patch records original/patched SHA-256 and inserts AppWrapPreMutation before main destination creation, runtime downloads, legacy migration, optional cleanup and installer hooks. It also fixes compiler lookup under trusted NSIS includes and roots package compiler files explicitly so original source cannot shadow helpers.

DownloadFiles, CopyLocalFiles, LegacyVersions and plugin/CommonFiles settings are actual installer inputs, subject to validation and the early gate. Guard-owned settings override visibly. Data-removal/overlap conflicts remain blocked. Stock official compilation cannot silently omit the gate: AppWrap guard source requires the matching patched recipe.

## Branding and reproducibility

CapturedBranding deduplicates original references, verifies captured bytes and produces one normalized application/menu/launcher icon family, independent setup icon and sidebar bitmap. Both formats reuse them. Standard receives supported SetupIconFile/WizardImageFile paths. Portable compilation copies exact normalized files and substitutes artwork only in its private builder.

PAF exports retain raw authoring documents, assets, modified corresponding source/licenses, integrity maps and an actual offline recipe. RecipeBuildService validates the independently reviewed recipe hash, exact package/backend inventories, owned guard/helper and current source reviews, then compiles the canonical tree directly without rewrapping it. Compiled outputs retain source/artwork provenance without claiming their mutated installed tree is an executable rebuild recipe.

## Publication, cancellation and recovery

Single and paired file publication flushes prepared bytes to disk on the existing destination handle before flushing its exact destination/pending/backup map. Folder publication also preallocates its pending and prior-backup paths and flushes a typed folder map before the first destination move. Schema1 file maps remain readable, including entries created with the original seven-argument constructor. Schema2 folder maps explicitly carry canonical SourceSnapshot tree SHA-256 and original/prepared byte totals; the unchanged SourceSnapshot exclusions and limits apply. Unsupported kinds, null/malformed state, duplicate fields and ambiguous paths are refused. The map is inspection-only and grants no imported restoration or deletion authority. Multiple filesystem moves are not a power-loss atomic transaction.

Existing outputs remain identity-bound reviewed actions. Commit defers cancellation through commit/rollback. Changed backup, pending or destination trees are preserved. A copy that fails or is cancelled before its complete tree hash is established is not recursively cleaned: only its verified, still-empty owned directory may be removed. Any nonempty/unverified partial tree is retained with its exact path and an explicit statement that no content identity was verified. Failed rollback and successful-but-incomplete cleanup retain the map and report every remaining owned backup/pending path, instead of silently losing the recovery association. The map is removed only when those paths no longer require recovery.

Scratch and recipe workspaces are private per-build local directories; an existing RAM volume may be selected without installing drivers or elevating. Both initialization paths share OwnedBuildWorkspace: an exclusively created child moves through not-created, created-unmarked, positively owned and removed/retained states. A directory identity and no-delete fence cover initialization and compiler use. Cleanup reacquires delete access and revalidates that same volume/file identity before mutation. An unmarked child is removed only by an empty-directory operation; unexpected contents remain for manual review. A marked child requires its exact bounded ownership marker, retained until its other children have been removed. Directory identities unavailable on a selected filesystem cause retention/refusal rather than a guessed cleanup. The user-selected parent, foreign siblings, collisions and changed markers are never adopted or swept. Evidence/marker initialization failures preserve their primary exception and report any retained child. Owned cleanup runs on exit/error/cancellation, with retained-path evidence. An interruption or power loss is not an atomic multi-file transaction. Recovery inspection is read-only; importing a map never grants deletion/restoration authority.

Build receipts remain local and redact absolute application paths, usernames and source text. They record plan/revision/source/tool/asset/output hashes. No cloud account or signing certificate is involved.

## Runtime observation

The test harness and runtime audit are explicit separate actions. Reports distinguish HostObservation from Isolated provider execution, preserve coverage gaps, descendant lifetime completeness, cleanup status and retained paths. Limited host observation produces Incomplete rather than a false clean-machine Pass. Explicit Sandboxie requests fail closed if its supported provider/configuration cannot be verified; they never switch to host execution. Observation evidence is not a global confinement or accessibility certification.

## Verification status

Current source changes and regression sources are prepared. Full builds, tests, UI runs, installer lifecycle checks and startup/memory/package-size/build-overhead measurements must run after the all-source-complete gate. Earlier passing checks apply only to the earlier snapshots that produced them. See the final remediation evidence and task status for actual results and blockers.

Compiler failures retain explicit source diagnostics in `Data/CompilerFailures/<unique-id>`. Only declared captured/effective source files are read; compiler-emitted paths never authorize filesystem reads. Exact unchanged copied lines and captured includes carry deterministic original document/line mappings. Merged, rewritten and generated lines report the retained effective file/line with `GeneratedOrTransformed`, without an inferred original location. Effective source is limited to 16 MiB per entry, authored source to 4 MiB, registry to 8 MiB, and each capture to 128 files/32 MiB. This private diagnostic folder contains source text and remains for explicit user review/removal; ordinary local build records remain redacted. Preservation failures report partial retained paths.

Successful local build records include actual outer compiler/builder argument arrays with `{scratch}`, `{source}`, `{appwrap}` and `{state}` path placeholders, executable SHA-256 and file-version metadata (null if unavailable), exact source grants and policy decision codes/effects. The pinned wizard's nested NSIS command is source-defined rather than independently process-observed. These are reproducibility records, not a byte-identical executable guarantee.

When rebuilding an existing AppWrap PAF output, the entire previous `Other/Source/AppWrap` namespace is archived under `Other/Source/AppWrapHistory/<unique-id>` within the output. Exact manifest-owned generated filename collisions may be refreshed only while their previous hashes still match. Unrelated top-level and nested files retain their canonical paths; unowned or edited collisions refuse replacement. Existing inventory depth/entry/byte limits also bound retained history. History IDs and compiler timestamps prevent byte-identical output claims.

The shared `PortableCompilerInputPolicy` validates the actual effective metadata and installer INIs for every portable route: ordinary preflight (including existing PAF with no supplied profile/documents), captured staging, recipe validation and the public PAL compiler. Literal restrictions, installer path/semantic rules, AppID/Control.Start and component-kind checks cannot be waived by runtime source review. The PAL public boundary additionally validates the profile and requires its actual captured launcher INI to match the validated generated configuration. `BrandingRecipe.CompileAsync` is internal implementation; public module consumers use `RecipeBuildService.ExecuteAsync`, whose mandatory captured-package/source validation cannot be replaced by a callback.

Compiler invocation records now include explicit effective source/configuration/artwork input path placeholders, purposes, SHA-256 and byte lengths, captured at known compiler call sites before process launch. Standard records bind the exact merged `package.iss`; PAL records bind its effective main script/launcher INI/custom source/icon; installer/recipe records bind captured canonical INIs, guard/custom source/helper and private installer source/artwork. Original payload and pinned backend tree identities remain in their existing plan/recipe inventories. Capture allows at most 256 declared inputs per invocation, 64 MiB per file and 256 MiB total; invocation JSON is capped at 256 KiB. Ordinary receipts contain no raw source. `FileVersionMetadata` is read from the captured executable; it is not a command-line version probe. Nested wizard-emitted compiler source remains a pinned-source-defined operation rather than independently observed input evidence.

Organization runtime-source restrictions follow active canonical consumer paths with case-insensitive matching, independently of the editable editor Language label. Prohibiting installer runtime downloads conservatively prohibits active custom runtime source as well; this does not claim to confine the packaged application's later network behavior.

Pinned NSIS compiler output paths support at most 259 usable UTF-16 characters. Preflight predicts the owned nonce/target staging paths and public launcher/artifact names, reporting `CompilerPathLimit` before execution when they would exceed that bound. Choose an explicit shorter existing local scratch volume/folder in Advanced options or `--scratch`; AppWrap does not silently relocate portable state or shorten the application identity. Direct compiler/recipe boundaries recheck known actual paths. This path constraint is independent of source tree entry/depth/size limits.

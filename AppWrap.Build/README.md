# AppWrap.Build

Native child creation, handle ownership, cancellation and source-only qualification
contracts are documented in [PROCESS-LAUNCH.md](PROCESS-LAUNCH.md).

Windows .NET 10 execution module, MIT original code. Depends on Core, Generators and Imaging; no hidden downloads, telemetry or certificate requirement. Explicit installed tool backends are separate from runtime dependencies of packaged applications.

`UpgradeRetirementPlanner.Plan(installedRoot, predecessorManifestPath, predecessorManifestSha256, candidateManifestPath, candidateManifestSha256, token)` is read-only. It validates pinned schema2 distribution manifests, computes predecessor-minus-candidate ownership, and inspects the exact local installation without following links. Only unchanged single-link regular files with the predecessor hash and byte length, and currently empty predecessor-owned directories no longer required by the candidate, become review proposals. Data, modified, untracked, linked and uncertain paths produce retention diagnostics. Incomplete inspection withholds all proposals. Returned file/directory identities describe this snapshot; they grant no future deletion or restoration authority. No cleanup runs, no rollback is claimed, and setup integration is deferred until a separately reviewed execution/revalidation contract exists. Existing beta setup behavior is unchanged.

`UpgradeRetirementPlanner.CreateRules(predecessorManifestBytes, predecessorManifestSha256, candidateManifestBytes, candidateManifestSha256)` is the pure packaging seam. It copies and validates the exact schema2 manifest bytes with the same bounded parser, then returns immutable schema1 rules: both manifest hashes/versions, predecessor-minus-candidate file paths with old SHA-256/length, and directory candidates. Candidate paths and implicit parent paths remain required; Data is excluded explicitly. Directory candidates are not a claim of current emptiness, and file rules are not a claim about current installed bytes. This operation has no filesystem, native, process or network calls. Publisher sidecar transport, setup consumption and native deletion remain deferred; an eventual executor must authenticate the exact installed predecessor manifest/version and revalidate each path immediately before changing anything. A matching filename, imported rule list or freshly computed installed-manifest hash cannot establish predecessor ownership by itself.

BuildPlanningService.CreatePlanAsync is the read-only preflight shared by GUI, CLI --dry-run and actual builds. BuildService.ExecutePlanAsync consumes its frozen snapshot, rechecks plan/input/output identities, captures source/branding/tools into owned local scratch and publishes transactionally. Legacy BuildAsync/BuildBothAsync are adapters to this same plan, without a second validation path.

```csharp
using AppWrap.Build;
using AppWrap.Core.Projects;

var session = ProjectSession.OpenFile(projectFile);
var planner = new BuildPlanningService(appWrapDirectory, stateDirectory);
var review = await planner.CreatePlanAsync(session.CreateSnapshot(), cancellationToken);
if (!review.CanBuild) throw new InvalidOperationException("Resolve review.Diagnostics first.");
// Review existing output identities in review.Plan.Outputs before selecting replacements.
var results = await new BuildService(appWrapDirectory, stateDirectory)
    .ExecutePlanAsync(review.Plan!, reviewedExistingOutputPaths, cancellationToken);
```

Raw sources wrap under App/Payload; ExistingPafProject preserves canonical App/Data/Other/help layout. Real plugininstaller.ini supports App/CommonFiles components. ProfileDefined/DataOnly choices never synthesize a dummy source EXE. Destination-validation-only upgrade scope is explicitly reported when no selected process target exists.

RuntimeSourcePolicy expands reviewed literal source closures before consuming actual PAL/installer hooks. OwnedGuardSource recognizes only exact first-party guard source paired with this release's embedded helper, then validates any user suffix. Standard setup resolution uses actual captured expert sections/Pascal. Compiler inputs and pinned backend identities are checked before mutation; all NSIS entry points disable ambient configuration and use private fixed environments.

PinnedInstallerTemplate applies its recorded patch exclusively in a private clone: early AppWrapPreMutation plus explicit trusted include/package resource roots. Actual installer families retain public hook timing after the early gate. Custom compile-time process/network execution and uncaptured sources stay export-only.

BrandingAssets captures distinct originals once and normalizes all icon/sidebar outputs once. Every format reuses those bytes. PAF exports carry a pinned offline BrandingRecipe, exact source/asset inventories and raw authoring documents. RecipeBuildService validates the reviewed recipe and current source approvals, compiles the canonical tree directly and owns cleanup/publication. Compiled outputs retain source/provenance without a stale runnable installed-tree recipe.

File publication flushes identity maps before moving output/pending/backup files; FolderArtifactPublisher applies owned-folder publication. Recovery inspection is read-only. Cancellation is deferred across commit/rollback. Changed/unknown files are retained; cleanup evidence is attached to the original exception through OperationCleanup.GetOutcome. Process crash/power loss is not an atomic multi-file transaction. Optional scratch may use an existing local/RAM volume; no driver or elevation is installed.

BuildResult includes output path/SHA-256/size, cleanup warning and optional redacted local BuildRecordPath. Records omit source text, usernames and absolute application paths. They are evidence receipts, not compiler/runtime qualification by themselves.

The runtime test harness and RuntimeAuditor are explicit separate actions; no build runs them. Reports include observation boundary, coverage gaps, descendant lifetime and cleanup/retained paths. Explicit Sandboxie requests fail closed instead of switching to host observation. Limited observation is not global host-confinement proof.

Current source awaits comprehensive verification after the all-source-complete gate. See [architecture](../docs/architecture.md), [project model](../docs/project-model.md), [CLI](../docs/CLI.md), and [runtime harness](../docs/TEST-HARNESS.md). Packed-module consumption is a separate distribution check.

Public recipe compilation is `RecipeBuildService.ExecuteAsync`; the callback-driven low-level BrandingRecipe compiler is internal. All portable compiler entry points share actual canonical INI literal/semantic validation. Compiler records include exact effective generated source/config/resource hashes and byte lengths with redacted path placeholders; executable file-version metadata is distinguished from an executed version probe.

Recipe scratch may be explicitly selected through the optional trailing `scratchRoot` argument (CLI `recipe build --scratch`). It must be an existing separate local folder without links. The service records a redacted root identity and unique workspace nonce, owns cleanup of that child only, and keeps the default within Data/RecipeBuilds when no selection is made.

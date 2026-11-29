# Ordered multi-project batches

`AppWrap.Cli batch <manifest.json> --dry-run --json` prepares all saved projects through the same canonical session and planner as individual builds. This is distinct from a single project producing Both formats. AppWrap and compilation remain offline; explicitly authored installer runtime downloads are a separate choice.

```json
{
  "schemaVersion": 1,
  "continueOnError": false,
  "items": [
    { "id": "editor", "projectFilePath": "projects/editor.json" },
    { "id": "viewer", "projectFilePath": "projects/viewer.json" }
  ]
}
```

Paths resolve relative to the manifest. Paths must be local; IDs are unique ignoring case, at most 80 ASCII letters, numbers, dots, hyphens or underscores. Schema 1 accepts 1–64 projects in an at most 4 MiB manifest. Unknown or duplicate fields, missing/null items and unsupported schemas are rejected. Every item names a saved project JSON file, including custom project names. Output formats, output destinations, scratch storage and all authoring choices come from each complete project. Version 1 has no manifest output overrides.

`--dry-run` completes preflight without writing files or starting tools. JSON includes each project's diagnostics, revision, plan hash, output identities and exact source review requests. No source approval or overwrite consent is loaded from a manifest or saved project.

After reviewing sources, provide `--approve-sources '<JSON object>'` mapping exact item IDs to the same explicit approval arrays used by individual builds. Each approval contains `relativePath`, `sha256`, `purpose` and `scope: "RuntimeSource"`. Existing source policy verifies current captured bytes and allowed purpose; unsupported compiler actions remain rejected. This flag grants only the named source reviews in the current invocation. An empty map grants nothing.

`--overwrite` explicitly approves existing outputs from the plans just prepared, preserving each plan hash and exact output identity. Canonical execution revalidates source, tool and destination identities before mutation. A later changed destination requires another review. The manifest cannot supply this consent.

Every project is prepared before any compiler or output write. Duplicate/nested outputs, outputs over another project's source/input/project file/manifest, and scratch overlaps with sources or outputs block **all** execution. Shared/nested application source folders are rejected for independence; identical scratch bases are supported because each canonical execution owns a unique child workspace. Invalid projects retain their source/output declarations and an independent input declaration inventory: application/setup icons, sidebar images, organization policy, executable, captured source documents, profile assets/extensions and standard compiler inputs. Relative image paths resolve against the source folder; policy paths resolve against the project folder, matching canonical planning. Missing files remain protected. A folder output containing a declared file conflicts just as an exact file output does. The inventory is bounded to 4,096 paths per item and grants no trust. If a relevant declaration or include/profile boundary cannot be resolved safely, a fatal global diagnostic prevents every write, even with continuation enabled.

Execution follows manifest order. The default stops after the first project failure; `continueOnError: true` or `--continue-on-error` permits independently eligible projects after full preflight, including eligible projects beside validation failures. Global path conflicts always prevent execution. Cancellation stops future projects. Per-item statuses are `Succeeded`, `Failed`, `ValidationFailed`, `Cancelled` or `NotRun`. JSON retains failure type/message, compiler/source recovery evidence and cleanup retained paths. Completed projects remain published: there is no transaction or rollback across projects.

Exit codes: `0` means every project completed (or every project passed dry-run); `3` means preflight prevented execution or dry-run found errors; `4` means partial completion, build failure or cancellation. Argument syntax retains the CLI's existing usage-error code.

## Host consumption

`MultiProjectBatchService.PrepareAsync(manifest, snapshotProvider, token)` accepts an explicit host adapter returning immutable `ProjectSnapshot` objects. The host can use canonical `ProjectSession` source review APIs or provide already reviewed snapshots, without a second policy parser. It performs no writes. `ExecuteAsync(prepared, replacements, token, progress)` uses the canonical executor. Replacements are keyed by exact item ID and contain `MultiProjectOutputApproval(planHash, outputIdentities)`. Progress includes item ID/index/count and canonical phase. `ExecutePreparedAsync` is a trusted host adapter seam used by deferred regression source for deterministic inert execution.

Source implementation and regression preparation do not establish compiled or runtime results. Manifest, collision, continuation, cancellation and real batch packaging checks remain deferred until the controller's all-implementation gate opens.

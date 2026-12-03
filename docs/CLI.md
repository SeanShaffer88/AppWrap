# AppWrap command-line reference

AppWrap is a dual-mode executable: the wizard and the command-line
interface are one self-contained `AppWrap.exe`, and the two entry points
are interchangeable.

- **`AppWrap.Cli.exe`** is a tiny native console shim that forwards its
  arguments to `AppWrap.exe` (located beside it) and exits with the same
  exit code. It exists so scripts keep a console-subsystem entry point
  with the familiar name; if `AppWrap.exe` is missing beside it, the shim
  exits 4 with an explanatory message.
- **`AppWrap.exe` itself** accepts the same command line directly:
  `AppWrap.exe build …`, `AppWrap.exe --help`, and so on. With no
  arguments — or an unrecognized first argument — it opens the wizard
  exactly as before; only an unmistakable CLI invocation (a command name
  or a global flag as the first argument) runs the CLI in-process.
- The router's `gui` command, when it is already running inside
  `AppWrap.exe`, reports that the GUI is this executable and exits 0
  instead of launching a sibling.

The CLI exposes every capability of the wizard and the Development Suite
as commands, so scripts and local AI operators can drive AppWrap without
the GUI. It is a thin shell over the same Core/Build operations the wizard
calls: validation, packaging, project handling and the test harness behave
identically, and failures surface as the same typed errors.

Keep the executables in the distribution folder: the CLI resolves its
packaging backends from the `third_party` tree beside `AppWrap.exe` and
stages builds in the `Data` folder beside it. Read-only project/config/profile commands work without compilers. Build dry-run uses the same complete preflight as actual compilation, so a missing or unfinalized pinned backend is a validation failure (exit 3), with no writes or execution.

## Global options

Accepted anywhere on the command line, for every command:

| Option | Meaning |
| --- | --- |
| `--json` | Print exactly one JSON object (the envelope below) on stdout. Nothing else is written to stdout. |
| `--dry-run` | `build`, `batch`, `project create` and `portabilize` only: validate and print the plan without writing. Every other executable command rejects this option with usage exit 2 before dispatch. |
| `--verbose` | Progress lines on stderr. Stdout stays machine-clean, so `--json --verbose` is safe to parse. |
| `--help` | Help for the command (or the top-level command list). Exit 0. |
| `--version` | Print `AppWrap <version>`. Exit 0. |

Options use `--name value` or `--name=value`. Unknown options, missing
values, duplicated options and conflicting flag pairs are usage errors
(exit 2) that name the valid choices.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. For `project validate` / `profile validate`: no error-severity diagnostics. For `test`: verdict Pass. |
| 2 | Usage error: unknown command/option, missing or extra arguments, unknown config document/section/key, conflicting flags. Help for the command is printed with the message. |
| 3 | Validation failed: input or validator diagnostics with error severity. Nothing was written. |
| 4 | Build or test failure: a backend/build failure, a failing test verdict (the report is still written), a cancellation, or `gui` when `AppWrap.exe` is absent. |

Errors never print a stack trace in JSON mode.

## The JSON envelope

Every command under `--json` prints one object:

```json
{
  "ok": true,
  "command": "project validate",
  "exitCode": 0,
  "result": { },
  "diagnostics": [
    { "severity": "warning", "code": "TodoPlaceholder",
      "file": "App/AppInfo/appinfo.ini", "section": "Details", "key": "Publisher",
      "message": "…", "hint": "…" }
  ],
  "error": null
}
```

`result` is command-specific (documented per command below) or null.
`diagnostics` is the structured form of what human mode prints as lines;
`section`, `key` and `hint` are null when a diagnostic is not about one
field. `error` carries the failure message when `ok` is false.

## Commands

### `build` — package a folder

The wizard's Build action, all four output modes.

```
appwrap build --source <folder> [options]
```

| Option | Meaning |
| --- | --- |
| `--source <folder>` | Linked application source. Optional when a complete `--project` already supplies it; required for a `--preset`. |
| `--mode installer\|portable\|both\|paf` | Output mode. Default `installer` (the wizard default). |
| `--name <name>` | App name. Default: the `--project` project's name, else the folder name. |
| `--version <version>` | App version. Default `1.0`. |
| `--launch <relative exe>` | Launch executable inside the source folder. Default: the folder's sole `.exe`; if there are several, the command fails and lists them. |
| `--output <path>` | Destination. For `installer`/`portable`: the full package file path. For `both`: a folder; both suggested filenames are written into it. For `paf`: a folder; the package folder (named after the app's AppID) is created inside it. Default: the Desktop folder with the suggested filename/folder. |
| `--filename-style <style>` | `Name-Version-Setup` (default), `Name_Setup`, or `Name-Setup-Version` (the enum names `NameVersionSetup`, `NameOnly`, `NameSetupVersion` are also accepted). |
| `--icon <image>` | Shared application/menu/launcher icon selection, captured for every format. `--setup-icon` independently overrides setup executable artwork. |
| `--sidebar <image>` | Shared sidebar selection. Standard uses its supported artwork property; compiled portable uses private-builder artwork; PAF retains it for the offline AppWrap recipe. |
| `--start-menu` / `--no-start-menu` | Offer a Start Menu shortcut in the installer. Default on. |
| `--desktop` / `--no-desktop` | Offer a Desktop shortcut in the installer. Default off. |
| `--run-after` / `--no-run-after` | Offer to launch the app after install. Default on. |
| `--startup` | Offer Start with Windows after install. Default off. |
| `--website <url>` | Developer website offered after install (absolute http/https URL). |
| `--profile <file>` | Portable profile for portable modes: a `.json` profile as saved by the wizard, or a launcher `.ini` (treated as the profile's launcher document, PAL kind). Imported under the wizard's trust rules — imports never grant trust. A profile with validation errors stops the build with exit 3 before anything is written. |
| `--project <file-or-folder>` | Complete schema 4 project, including authoring drafts, source linkage, inactive choices and exact output paths; explicit flags override selected choices. Imports grant no source trust. |
| `--overwrite` | Replace existing output files / PAF package folder. Without it, an existing destination is an error (exit 3) — the CLI's equivalent of the wizard's replace confirmation. |

Human output: one `Built …` line per output with path, size and SHA-256.

JSON `result`:

```json
{ "mode": "portable", "name": "ListSorter", "version": "1.0",
  "launch": "ListSorter.exe", "source": "C:\\Apps\\ListSorter", "dryRun": false,
  "outputs": [ { "mode": "portable", "path": "C:\\Users\\…\\Desktop\\ListSorter-1.0-Portable.paf.exe",
                 "sha256": "…", "bytes": 123456 } ] }
```

With `--dry-run`, `outputs` carries the planned destinations (no `sha256`/
`bytes`) and nothing is written — including no project record.

Example:

```powershell
appwrap build --source C:\Apps\ListSorter --mode both --output D:\Packages --json
appwrap build --source C:\Apps\ListSorter --mode paf --project C:\Apps\ListSorter --dry-run
```

### `project validate <folder-or-project-file>`

Runs `PafValidator` over the folder (a path to `appwrap.project.json`
itself is also accepted). Prints every diagnostic with severity, code,
file, field, message and hint. Exit 3 when any diagnostic is an error;
warnings and info still exit 0.

JSON `result`: `{ "root", "projectFile": bool, "name", "pafSpecVersion" }`,
with all diagnostics in the envelope's `diagnostics` array.

### `project info <folder-or-project-file>`

Summarizes the stored project, or the project inferred for a bare folder
(inference does not write the file). JSON `result`:

```json
{ "root", "inferred": false, "name", "pafSpecVersion", "schemaVersion": 3,
  "createdUtc", "sourceSnapshotHash", "sourceSnapshotTruncated": false,
  "icon": { "path": "App/AppInfo/appicon.ico", "resolved": "C:\\Apps\\…\\App\\AppInfo\\appicon.ico", "exists": true },
  "sidebar": { "path": null, "resolved": null, "exists": false },
  "buildHistory": [ { "mode": "PortableApps", "completedUtc" } ],
  "userChoices": { } }
```

### `project create <folder>`

The wizard's New project from template action.

| Option | Meaning |
| --- | --- |
| `--template blank\|wrapped` | Default `blank`. `blank` scaffolds a minimal valid PAF project (TODO placeholders surface as validator warnings, never errors). `wrapped` records the wrap-a-folder template for an existing app folder: it loads or infers the project, stamps the template origin, and saves `appwrap.project.json`. |
| `--name <name>` | App name. Default: the folder name. |
| `--app-id <id>` | Must equal the AppID AppWrap derives from the name (letters/digits + `Portable`); anything else is a usage error naming the derived ID. |
| `--advanced` | Blank template only: start with Advanced mode on and retain runtime-source starters requiring exact review before building. |

Use `--dry-run --json` to preview a validated creation plan without creating folders, writing source drafts or saving a project file. A blank preview checks a new or empty destination, including its nearest existing parent; it does not prove future write access, available capacity or a successful build. A wrapped preview reads the existing canonical project or infers one in memory. Saved identity, template origin, unknown fields and inactive drafts remain unchanged.

Both templates return `root`, `template`, `name`, `projectFile`, `pafSpecVersion` and `dryRun`. Blank projects also return `appId` and `advancedMode`; real creation retains scaffold diagnostics. Wrapped projects also report `inferred`. The project file location follows the current canonical session rather than an assumed side effect of preview. Real creation returns `dryRun=false`.

Example: `appwrap project create C:\Work\MyProject --name "My App" --advanced --dry-run --json`.

### `config list|get|set` — project configuration

Operates on a project folder's three INI documents through the Phase 2
configuration workspace (the lossless INI model; unknown sections, keys,
comments and ordering survive every edit; saves are atomic and refresh the
project snapshot). Documents: `appinfo`, `launcher`, `installer`, and
`project` — the project's own properties in `appwrap.project.json`, which
has a single section, `Images`, with two path fields: `IconPath` and
`SidebarImagePath`. For the project document, `list` reports the stored
path (project-relative when the file lives in the project), the resolved
absolute path and whether the file exists; `get` prints the stored path;
`set` takes an image path (relative paths resolve against the project
root) and saves the project file through the same workspace save.

```
appwrap config list <folder> [document]
appwrap config get <folder> <document> <section> <key>
appwrap config set <folder> <document> <section> <key> <value>
```

- `list` without a document lists the four documents with their paths and
  field counts. With a document, it lists every guided field with its
  current value (`(not set)` when absent).
- `get` prints the value, or `(not set)` for a known field with no value.
  JSON `result`: `{ "document", "section", "key", "present": bool, "value" }`.
- `set` writes one field and saves. Boolean fields accept only
  `true`/`false` (anything else is exit 3). An unknown document, section or
  key — one that is neither in the guided field catalog nor present in the
  document — is a usage error (exit 2) whose message lists the valid
  sections and keys. JSON `result`: `{ "document", "section", "key", "value", "path" }`.

Loading a bare folder infers its project in memory (as the wizard does);
`set` then also persists `appwrap.project.json` through the workspace save,
exactly like the wizard's editors.

### `profile validate <file>`

Loads a portable profile — a `.json` profile as saved by the wizard, or a
launcher `.ini` treated as the profile's launcher document — and runs the
portable-profile validator (capability catalog, sequential gaps, uncovered
registry writes, unsafe cleanup, broad targets, tokens). Exit 3 on any
error-severity diagnostic. JSON `result`: `{ "file", "format": "json"|"ini", "executionKind" }`.

### `test <package-folder>` — runtime test harness

The wizard's Test package action: an explicit, separate action — builds
never run a packaged app. The package is copied to a throwaway sandbox,
launched once with a redirected profile, and file-snapshot diffs are
classified into `test-report.json`; writes to the profile are portability
violations.

| Option | Meaning |
| --- | --- |
| `--mode portable\|paf` | Which package kind the folder is. Default `portable`. |
| `--launch <file>` | Launch file at the package root. Default: the package's appinfo `[Control] Start`, else its sole root `.exe`. |
| `--timeout <seconds>` | 1–3600. Default 60. On timeout the app is asked to close, then terminated. |
| `--report <path>` | Default: `Data/TestReports/test-report-<yyyyMMdd-HHmmss>.json` beside the CLI (the GUI's convention). |
| `--registry` | Also observe the registry (Windows only): the HKCU/HKLM `Software` roots are snapshotted before and after the run; registry violations fail the verdict. The wizard's Test panel always observes the registry. The JSON result gains `registryObserved`, `registryChanges` and `registryViolations`. |
| `--sandboxie` | Explicit provider request for test or audit --runtime. Missing/unverifiable support fails closed; no automatic host fallback or dependency installation. Reports retain boundary, coverage, lifetime and cleanup limitations rather than claiming global host confinement. |

Exit 0 on verdict Pass, 4 on verdict Fail — the report is written either
way. JSON `result`:

```json
{ "verdict": "Pass", "reportPath", "appName", "mode": "portable",
  "appExitCode": 0, "timedOut": false, "durationSeconds": 1.2,
  "detectedWrites": 3, "observationBackend": "host",
  "violations": [ { "root": "Profile", "path": "AppData/Roaming/App/settings.ini",
                    "change": "Created", "category": "ProfileLeakage" } ],
  "cleanupWarning": null }
```

### `audit <source>` — portable-conversion audit

Audits a setup `.exe`/`.msi` or portable `.zip` for conversion to a
PortableApps.com package: where the app stores data and which registry
entries it creates (`docs/AUDIT.md`). Static by default — nothing is
executed: a zip is inventoried (and extracted under
`Data/Audit/<name>-<id>` beside the CLI, kept so `build --source` can
package the payload), an `.msi`'s tables are read, an `.exe` is
identified by family with its payload stated as an audit limit.

| Option | Meaning |
| --- | --- |
| `--runtime` | Explicit second pass (Windows only): silently install a setup into scratch and launch its app, or profile a zip only with `--sandboxie`. Setup runtime without `--sandboxie` uses the host and can change its registry. Never part of a build. |
| `--engines` | Use the pipeline's prepared extraction engines for the static pass (7-Zip / innoextract / lessMSI under `third_party/engines` beside the CLI; `docs/PIPELINE.md` stage 1): installer payloads are unpacked and inventoried instead of stopping at family identification. Without prepared engines the lines say so and the pass degrades to family identification + the explicit audit limit. |
| `--sandboxie` | Explicit provider request for test or audit --runtime. The installer or selected zip app runs inside a dedicated box; box files and registry observations are harvested. Missing/unverifiable support fails closed; no automatic host fallback or dependency installation. Reports retain boundary, coverage, lifetime and cleanup limitations rather than claiming global host confinement. |
| `--draft <profile.json>` | Synthesize a DRAFT portable profile from the findings and save it in the wizard's profile `.json` shape. The draft is untrusted until reviewed and saved in the profile workspace; if the draft itself has validation errors the command exits 3 (the file is still written). |
| `--report <path>` | Write the full audit report JSON (`audit-report` shape: source, kind, payload folder, main executable, typed findings with evidence and confidence). |
| `--launch <file>` | For `--runtime`: installed app's launch file relative to its install folder, or a zip executable relative to the extracted payload. Default: the inventoried main `.exe`. |
| `--silent-args <args>` | For `--runtime` with an `.exe`: the installer's silent arguments as one string, for families AppWrap does not know. An unknown family without this is refused, never run interactively. |
| `--msi-fixture <file>` | Read MSI tables from a recorded fixture JSON instead of `msi.dll` (non-Windows hosts and checks). |

JSON `result`: `{ "source", "sourceKind", "payloadFolder", "mainExecutable",
"findings": [ { "kind", "subject", "detail", "evidence", "confidence",
"hardWarning" } ], "hardWarnings", "draftProfile", "draftNotes",
"draftUnmapped", "reportPath" }` (draft/report fields only when requested).

A reviewed draft builds like any saved profile:
`appwrap build --source <payloadFolder> --mode paf --audit-draft <profile.json>`
(`--audit-draft` is `--profile` under its audit name; the two cannot be
combined).

### `gui`

Launches `AppWrap.exe` beside the CLI and exits 0. When no `AppWrap.exe`
sits beside the CLI, it fails with exit 4 and a message naming the expected
location.

## Notes for AI operators

- Discover commands with `AppWrap.Cli.exe --help --json` or inspect one
  with `AppWrap.Cli.exe build --help --json`. The result contains `usage`
  lines and a `commands` list with each command's name, `supportsDryRun` capability, positional argument
  counts and option descriptions. This is read-only and uses the same command
  definition as text help.

- Prefer `--json` and branch on `exitCode` + `ok`; parse `diagnostics` for
  field-level fixes instead of scraping human text.
- Exit 3 always means "fix the input" (the diagnostics or error message
  say exactly which field); exit 4 means the operation itself failed.
- `build --dry-run --json` is the safe preflight: it validates everything
  the real build validates and reports the exact destinations.
- The CLI executes packaged apps/vendor installers only through explicit runtime commands; builds do not run them. The
  `test` and `audit --runtime` routes are separate from building. Authored hooks compile only through the closed captured-source policy —
  the same guarantees as the GUI.

## Complete offline project builds

`build --project <saved.json>` loads the full canonical session, including linked source, Standard/Advanced-independent authoring, expert ISS/Pascal, profile documents, images and inactive drafts. `--preset <saved.json> --source <folder>` uses the same file as an organization preset without importing trust. `--save-project <new.json>` explicitly saves the complete selected project after successful preflight; dry-run never writes it. Custom-named JSON projects live outside the linked application folder; a conventional source-root appwrap.project.json is also supported.

Additional build options:

| Option | Effect |
| --- | --- |
| `--source-kind` | RawApplicationFolder or ExistingPafProject; raw sources wrap under App/Payload, existing PAF layout is retained directly |
| `--launch-kind` | Application, ProfileDefined or DataOnly; no dummy source EXE |
| `--package-kind` | Application, AppPlugin or CommonFilesPlugin; component metadata uses plugininstaller.ini |
| `--standard-script` | Exact local ISS draft under the closed compiler-input policy |
| `--setup-icon` | Independent setup executable icon |
| `--scratch` | Private per-build local scratch root, optionally on an existing RAM drive; no driver/elevation |
| `--policy` | Local organization restrictions on formats, roots, size, runtime capabilities and publisher |
| `--preview` | Add generated source previews to JSON output after successful preflight |
| `--approve-sources` | Explicit JSON review declarations for this invocation only, as below |
| `--acknowledge-force-cleanup` | Current-invocation acknowledgement for the exact selected force-cleanup profile |

`--dry-run --json` returns structured diagnostics, snapshotRevision, planHash, exact destinations and reviewRequests with relativePath, UTF-8 sha256, purpose and RuntimeSource scope. It checks local tools/assets and does not execute compilers, applications, installers or downloads. An error prevents building. Existing output replacement needs --overwrite and is bound to the plan's exact current identities; changed destinations require replanning.

For source review, inspect the exact material named in reviewRequests, then pass an explicit JSON array using the same fields. Standard source review hashes the canonical complete profile returned by StandardSetupSourcePolicy.ReviewDocument, including raw ISS, Pascal and structured sections; transitive literal includes each need source-include review. Approvals are not restored from project/profile files. Edit/import revokes them; reverting text does not restore a revoked grant.

```powershell
appwrap build --project D:\Projects\MyApp.json --dry-run --preview --json
appwrap build --project D:\Projects\MyApp.json --approve-sources '[{"relativePath":"App/AppInfo/Launcher/Custom.nsh","sha256":"<reviewed-64-hex-digest>","purpose":"launcher","scope":"RuntimeSource"}]' --json
appwrap project export-sources D:\Projects\MyApp.json --output D:\Exports\MyApp-Authoring
```

Source export requires a new folder, preserves exact original drafts and their project/profile data, does not copy application binaries and grants no trust. Config commands now bind the canonical project session; Save updates project JSON rather than claiming that every draft was written into the linked source folder.

## Offline PAF recipes and recovery

PAF output retains selected artwork, original authoring documents, modified corresponding source/licenses, exact package/backend inventories and Other/Source/AppWrap/recipe.json. It requires the matching AppWrap patched offline builder; stock official compilation cannot silently omit the early guard.

```powershell
appwrap recipe build D:\Packages\MyAppPortable\Other\Source\AppWrap\recipe.json --sha256 <independently-reviewed-recipe-digest> --output D:\Packages\MyApp.paf.exe --json
appwrap recovery inspect D:\Packages\.appwrap-publication-<id>.json --json
```

Recipe compilation captures the canonical package directly, verifies its exact inventories and owned guard/helper, checks current source reviews, uses a private pinned backend and publishes with reviewed identities. It never wraps an existing PAF under Payload again. Recipe scratch is owned and cleaned, with retained-path evidence on failure. Compiled installers retain source/artwork provenance without advertising their mutated installed tree as a runnable reconstruction recipe.

Publication maps are flushed before output/pending/backup moves. Recovery inspection reads identities and guidance only; it never restores or deletes files. Changed/unknown files are preserved. Process termination/power loss is not an atomic multi-file commit. Cancellation/failure JSON includes attached cleanup and retained project-save paths when available.

Successful builds return local buildRecord paths for redacted receipts: plan/revision IDs, source/tool/asset hashes and output hashes, without source text, usernames or absolute application paths. Runtime test/audit JSON separately reports observation boundary, lifetimeComplete, coverageIssues and cleanup; incomplete coverage is not a clean-machine Pass.

The current remediation is source-implemented pending comprehensive verification after the all-source-complete gate. Prior test/build results describe their original snapshots.

`appwrap batch <manifest.json> --dry-run --json` preflights an ordered multi-project manifest before execution. See [batch builds](batch-builds.md) for the bounded schema, continuation/cancellation behavior and per-item source review map. `--overwrite` reviews only the exact identities pinned in that invocation's plans.

Recipe builds also accept `--scratch <existing-short-local-folder>`. This creates one unique owned child and requires a local non-reparse folder separate from the package, pinned backend and output. Without the flag, the existing Data/RecipeBuilds default is unchanged. The recipe compiler's path forecast still runs before compilation; mandatory reviewed-hash/source validation is unchanged. Cleanup removes only the owned child, and the redacted recipe record includes the selected root path hash, observed creation time and workspace nonce. Public API compatibility is retained through the additive optional `scratchRoot` argument on RecipeBuildService.ExecuteAsync.


### Embedded CLI host observation

The additive optional `CliEnvironment.OnCommandDispatch` init property accepts a local `Action<string>` observer. Its default is null and the existing five-parameter constructor remains unchanged. The callback runs once after help/version handling and the unsupported-dry-run gate, immediately before an allowed command is routed. Metadata and rejected previews never invoke it; setting the property performs no initialization or background work. It does not grant source trust or waive validation.

## `portabilize` — automatic isolated portable app workflow

```
AppWrap.Cli.exe portabilize C:\Inputs\AppSetup.exe --output D:\PortableApps\AppPortable --dry-run --json
AppWrap.Cli.exe portabilize C:\Inputs\AppSetup.exe --output D:\PortableApps\AppPortable --execute-isolated --json
```

The GUI's Make Portable action and this command use the same `PortabilizationService`. One initial `--execute-isolated` authorizes only the selected input, owned isolated stages, finite limits and new output scope. There is no host execution fallback, implicit driver installation, certificate requirement, network lookup or dependency download. Existing installed Sandboxie is checked and must be compatible. A missing prerequisite or real ambiguity is returned as a consolidated decision; optional unknown metadata stays empty.

`--dry-run` calls only the shared read-only `PlanAsync`, even when the consent flag is present. It does not extract using a process, create an output/project/state directory, configure a box, execute installer help, compile, write logs or import trust. Help discovery that would require isolation is a planned action, never a reported observation. Omit both flags and the command returns usage exit 2 before creating a coordinator.

| Option | Effect |
| --- | --- |
| `--output <new-folder>` | Required new destination; existing output is not overwritten. |
| `--target paf|portable` | `paf` is the portable app folder default; `portable` compiles a PortableApps.com installer as well as retaining the durable project/capture. |
| `--launch <relative-exe>` | Explicit application launch choice. No shortest-EXE guessing. |
| `--recipe <local-json>` | Closed local schema1 recipe, with exact source identity and no imported execution trust. |
| `--installer-arguments <json-array>` | Exact documented argument vector such as `["/S"]`, passed only to the captured installer inside its owned box. Never a shell command. |
| `--name`, `--app-version`, `--publisher` | Optional explicit metadata overrides; detected metadata does not replace these values. |
| `--source-sha256` | Optional expected source identity. A mismatch blocks the plan/execution. |
| `--install-timeout`, `--exercise-timeout`, `--total-timeout` | Positive seconds, defaults 300/30/1200; backend bounds still apply. |
| `--max-source-mb`, `--max-capture-mb` | MiB limits, defaults 4096/8192. |
| `--max-files`, `--max-registry-keys`, `--max-registry-values`, `--max-depth` | Finite capture bounds, defaults 50000/10000/100000/32. |
| `--keep-scratch` | Retain successful private recovery evidence; uncertain failure cleanup is always reported separately. |

JSON retains the standard envelope. Its result includes `dryRun` and the typed `plan`; execution also includes the terminal `result` with stage, durable project/payload/artifact paths, metadata provenance, per-stage coverage, validation, decisions and cleanup. Raw registry values are not part of the UI/log result DTO. Completed workflow exits 0; NeedsInput exits 3; incomplete/failed/cancelled execution exits 4. Successful packaging does not imply universal portability. Validation and exercised/untested paths remain separate fields.

A recipe accepts only `schemaVersion`, `installerArguments`, `launchExecutable`, `exerciseArguments`, `helpArgument`, and `helpReason`. Installer and exercise arguments are arrays of exact strings. A help attempt requires one explicitly justified `/?` or `--help` argument and runs only in a separate disposable owned box; it may actually start installation, so it is never treated as a read-only or universally safe probe. Unknown input without a documented recipe returns one actionable NeedsInput decision rather than guessing a switch list. Imported recipes cannot authorize host execution, shell scripts, downloads or source trust.

The additive optional `CliEnvironment.PortabilizationServiceFactory` init property injects an explicit host-owned `IPortabilizationService` without changing the existing constructor. The default is lazy and creates the production coordinator only after command/request consent checks. Hosts must preserve its plan/execute instance binding; source trust and execution authority cannot be supplied through serialized plan fields.
## Maintained developer verification

Use [the offline verification plan](verification.md) through `tools/Invoke-AppWrapVerification.ps1`. Plan-only validates without processes/workspace writes; execution uses fixed known stage kinds, explicit source/owned acknowledgements and private bound receipts. This is a PowerShell developer entrypoint, not an additional AppWrap CLI command. Keep compiler, packed-consumer, controlled-render and runtime results separate.

Recovery inspection remains read-only: legacy schema1 file maps and additive schema2 folder maps carry exact pending/backup/destination identity, original byte lengths and tree hashes. Imported maps never grant automatic restore/delete authority; preserve uncertain paths and follow the reported exact recovery guidance.

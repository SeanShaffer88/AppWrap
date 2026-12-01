# AppWrap project model

This is the current schema 4 source contract. The November 28 remediation awaits comprehensive executable verification; source implementation does not establish compiler, installer, UI or lifecycle success.

## The project file

PafProject remains the durable root. Schemas 1 → 2 → 3 → 4 migrate forward without removing unknown JSON properties; newer schemas are refused. Projects are bounded to 16 MiB and individual code/INI drafts to 1 MB. Schema 4 adds nullable authoring to the existing name, PAF version, creation date, image paths, source hash, build history and user choices. Older projects infer defaults. Unknown authoring and standard-profile properties also survive saving.

| Authoring state | Stored information |
| --- | --- |
| Source | Linked sourceFolder, source kind, launch kind and portable package kind |
| Presentation | Standard/Advanced complexity mode; switching retains drafts |
| Application | Version, main executable, shortcuts and naming style |
| Outputs | Requested targets, selected format and separate saved paths, including inactive formats |
| Standard setup | Completion options, exact ISS, structured Setup/section entries and runtime Pascal |
| Portable behavior | Complete profile JSON, execution kind, metadata/launcher/installer drafts and assets |
| Branding | Application icon, independent setup icon and sidebar choices |
| Operations | Optional local scratch root and organization policy |
| Unfinished edits | Raw field values and exact invalid/inactive documents |

Root is the project location; SourceRoot is its linked application folder. A source-root appwrap.project.json remains supported. Save As can place custom-named JSON outside the application folder without writing to that program tree. Relative source paths resolve against the project location; images resolve against the linked source. Merely opening or building does not save a project.

## Session and documents

ProjectSession.Open(root) or OpenFile(file) owns Project, Authoring, Documents, HasUnsavedChanges, CreateSnapshot, Save, SaveAs and DiscardChanges. Initial inference avoids a full source hash; shared preflight performs the actual bounded inventory.

ProjectDocumentState has a unique stable Id, normalized relative path, language, mutable exact Text and IsDirty. Editors update this state; rerendering does not reread drafts from disk. Missing literal includes are discovered with local path, depth/count and size bounds, without granting trust. Validation reports missing or unsupported includes.

ProjectConfigWorkspace.Open(session) binds guided fields, raw INI, images and custom code to this state. Save writes project JSON, not source files. The older standalone disk-workspace API remains a compatibility adapter; current authoring uses the session overload.

Save Project publishes one flushed JSON containing all drafts. It checks the loaded identity, preserves the previous file during replacement and refuses concurrent external edits. Retained save paths are attached as AppWrap.ProjectSaveRetained. No multi-document file transaction is needed for canonical saving.

ExportAuthoringSources(newDestination) explicitly exports exact drafts and project/profile data into a new folder. It never replaces an existing folder, does not copy binaries and keeps the application linked. This differs from a built PAF folder and its executable offline recipe.

## Snapshot and shared plan

ProjectSnapshot freezes a revision, complete project graph, exact documents and session approvals. Project/Authoring access returns independent graphs. Invalid raw values can be saved; build validation considers active choices.

BuildPlanningService.CreatePlanAsync(snapshot, token) is the shared GUI, CLI, dry-run and legacy-build preflight. It performs bounded local reads/hashes only: target/layout/document/code/policy validation, image limits, tool pins, declared local compiler inputs, protected paths and current output identities. It creates no directories and starts no process.

BuildPlan contains source/tool/asset identities, exact output identities, diagnostics, scratch selection and PlanHash. Errors prevent building. Existing outputs need explicit identity review. ExecutePlanAsync replans the canonical snapshot, compares PlanHash, captures/verifies inputs and executes only those captures. Mutating an exposed input copy cannot alter execution.

## Source snapshot and payload safety

Inventory is bounded to 50,000 entries, 40 levels and 20 GB; reparse paths are rejected. SHA-256 covers ordered relative paths, lengths and content hashes. Only the conventional root appwrap.project.json is excluded as tooling state; nested same-named payload files remain ordinary files.

| Source kind | Staging |
| --- | --- |
| RawApplicationFolder | Wraps application content under App/Payload |
| ExistingPafProject | Retains canonical App, Data, Other, help and existing layout directly; no second Payload wrapper |

Application launch requires an actual selected source EXE. ProfileDefined requires a real PAL target and can describe Java/interpreter/runtime-acquired targets without inventing a source EXE. DataOnly standard setup emits no application launch, icons or startup handlers. Data-only portable output requires actual AppPlugin/CommonFilesPlugin metadata at App/AppInfo/plugininstaller.ini; it cannot masquerade as an ordinary application package.

Components/profile-defined targets without a selected EXE use destination validation only. This does not close an external receiving application or prove its quiescence; the plan explicitly reports that scope.

## Grounded layout and actual consumers

| Document | Consumer |
| --- | --- |
| App/AppInfo/appinfo.ini | Authored application metadata and stable AppID |
| App/AppInfo/plugininstaller.ini | Plugin/CommonFiles metadata, PluginName and PluginType |
| App/AppInfo/installer.ini | Authored install/upgrade families merged with visible mandatory guard overrides |
| App/AppInfo/Launcher/<AppID>.ini | Actual PAL configuration |
| App/AppInfo/Launcher/Custom.nsh | Pinned PAL 2.2.9 segment source |
| Other/Source/PortableApps.comInstallerCustom.nsh | Runtime installer hooks composed with the owned guard |
| Other/Source/PortableApps.comInstallerPluginCustom.nsh | Validated plugin hook variant |

Pinned source determines the PAL custom path. Older manual prose mentions Other/Source/Custom.nsh; PAL 2.2.9 Segments.nsh actually consumes App/AppInfo/Launcher/Custom.nsh.

## Source review and offline compilation

Trust is session-only exact relative path + UTF-8 SHA-256 + purpose + RuntimeSource scope. Loading/importing never grants it; edits invalidate it. Force-cleanup acknowledgement is bound to the current profile and is not imported as authority.

The closed policy supports actual PAL segment hooks, three pinned installer hooks, runtime Pascal and literal captured includes. Transitive includes need source-include reviews and are expanded before compilation. Unrestricted NSIS/ISPP preprocessing, compile-time process execution, unsafe File/OutFile and uncaptured assets stay preserved export-only with diagnostics. Explicit runtime installer actions remain separate from creator-side offline building.

All NSIS entry points use /NOCONFIG. Private process environments pin NSISDIR, NSISCONFDIR, TEMP/TMP and tool search. The private installer template roots package files/config/artwork and trusted includes explicitly, then changes compiler lookup to its trusted include directory. Package-side source cannot shadow nested backend helpers.

## Templates, policies and evidence

Blank PAF templates explicitly select ExistingPafProject. Template origin remains historical metadata, separate from complexity/output kind. Offline organization presets are saved project data; policies narrow formats, roots, source size, runtime capabilities and publisher metadata. Policies never grant trust.

Single/paired publication flushes exact destination/pending/backup identity maps before moving files. Handled failures restore originals or report retained paths. Process crash/power loss is not a multi-file atomic transaction. Recovery-map inspection never grants restoration/deletion authority.

Redacted local build receipts contain plan/revision IDs, source/tool/asset hashes and output identities, omitting source text, absolute application paths and usernames. Compiler, runtime, UI, performance and installer-lifecycle evidence is separate and remains pending until the source-complete gate.

A failed Save As restores the original live project location, linked source, policy path and saved-file identity while preserving the original error and recovery paths. Source drafts remain unsaved and available. Build errors preserve bounded effective/generated source and deterministic copied-line origins under the private `Data/CompilerFailures` folder; generated/transformed diagnostics use an effective-file fallback.

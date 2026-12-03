# AppWrap.Core

Windows .NET 10 domain/state module. Original AppWrap code is MIT; no package dependencies or import-time processes, timers, network or telemetry.

The canonical public state API is ProjectSession with PafProject schema 4, ProjectAuthoring, exact ProjectDocumentState drafts and immutable ProjectSnapshot. ProjectConfigWorkspace.Open(session) supplies guided/raw views over that same state. Unknown JSON/INI data and invalid/inactive drafts survive saving. Project location and linked application source are distinct.

```csharp
using AppWrap.Core;
using AppWrap.Core.Projects;

var session = ProjectSession.Open(sourceFolder);
session.Authoring.AppVersion = "1.2";
session.Authoring.MainExecutable = "App.exe";
session.Authoring.Targets = [OutputMode.Standard];
session.Authoring.OutputPaths[OutputMode.Standard] = outputFile;
var snapshot = session.CreateSnapshot();
session.SaveAs(projectFile); // explicit complete project save, outside payload
```

ProjectSession.OpenFile loads external project files. The project text, raw-byte SHA256 and byte length are captured from one bounded regular local handle, including UTF8 BOM/non-ASCII input. Missing is an explicit observation: a project appearing after inference invalidates Save. External project loading never adopts an unrelated conventional filename's identity. Save checks that captured identity and flushes/replaces the single complete JSON; SaveAs retains the linked source. Access/IO/link uncertainty remains an error rather than absence. The small Core.IO.OpenedFileIdentity.VerifyOpenedFile operation validates an existing stream's final local path/regular-file evidence without opening another handle; the Build capture wrapper uses the same check. DiscardChanges restores saved state and clears trust. ExportAuthoringSources creates a new source-draft export without copying application binaries or replacing existing folders.

ProjectSourceKind distinguishes raw wrapping from canonical existing PAF layout. ProjectLaunchKind distinguishes Application, ProfileDefined and DataOnly; PortablePackageKind distinguishes applications, AppPlugin and CommonFilesPlugin. ComplexityMode.Standard/Advanced is independent of output format.

BuildPlanning contracts include BuildDiagnostic, BuildPlan/BuildPlanResult and exact input/output identities. Plan graph access returns copies. StandardSetupSourcePolicy and CapturedSourceClosure provide bounded closed compiler-input validation and exact captured include expansion. Session approvals are path/hash/purpose/scope bound and never serialized as authority. OrganizationBuildPolicy only narrows capabilities.

PortableProfiles contains the lossless IniDocument, typed PortableProfile/EngineLock, validators, catalog and guided profile views. Imports clear trusted extensions and force-cleanup authority. InstallerValidator supports actual early-guarded install families, preserving data/overlap/HTTPS/hash rules. Declarative PAL ServiceN remains unsupported; explicit reviewed runtime custom source is a separate expert mechanism.

InputRules validates local paths, names, versions and explicit launch choices. PackageNaming supplies suggested file names; WizardPaths retains user-customized paths when suggestions change. Static validation does not run an app or prove runtime portability.

See [project model](../docs/project-model.md), [architecture](../docs/architecture.md), and [capability matrix](../docs/portable-capability-matrix.md) for exact contracts. Current remediation source and regression checks await the all-source-complete verification gate; earlier evidence applies only to its named snapshot. Packed-module consumption is verified separately by the distribution tooling.

`SandboxCaptureCheckpoint` is private evidence, including its raw registry values and additive `PrivateDiagnostics`. Never serialize it into ordinary logs, UI/CLI results, shared audit output or project files. Diagnostics retain bounded error/context facts, original lengths and truncation/count metadata; they do not grant capture, fallback, cleanup or synthesis authority. Ordinary result projection uses controlled coverage summaries only. The checkpoint's positional constructor and deconstruction remain unchanged, and diagnostics default to an empty list.

`RegistryDeletionJournal` is also private evidence. Its bounded exact raw bytes, digest and immutable records describe V2 **host-fallback suppression**, not absence of present physical copy values. Only explicit packaged-validation boxes use this mode; existing constructors, profiling and leak-test factories remain legacy. Every mask needs exact same-lifetime logical proof. Malformed, outside or unknown journal effects remain mandatory incomplete capture. `SandboxRunOutcome.OwnedProcesses` contains bounded, run-scoped PID/creation observations; it is never process-control or persisted execution authority.

`SandboxRegistryEngineBootstrapBaseline` and checkpoint IDs are private diagnostic evidence. Only the issuing provider's active in-session state can authenticate the baseline reference; constructing or importing this public record grants no execution, application ownership or registry assurance. The pinned four machine Classes engine masks retain Unknown view and do not change physical copy precedence. Legacy checkpoint constructors and deconstruction remain unchanged.

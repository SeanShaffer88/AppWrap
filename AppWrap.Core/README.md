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

ProjectSession.OpenFile loads external project files. Save checks external identity and flushes/replaces the single complete JSON; SaveAs retains the linked source. DiscardChanges restores saved state and clears trust. ExportAuthoringSources creates a new source-draft export without copying application binaries or replacing existing folders.

ProjectSourceKind distinguishes raw wrapping from canonical existing PAF layout. ProjectLaunchKind distinguishes Application, ProfileDefined and DataOnly; PortablePackageKind distinguishes applications, AppPlugin and CommonFilesPlugin. ComplexityMode.Standard/Advanced is independent of output format.

BuildPlanning contracts include BuildDiagnostic, BuildPlan/BuildPlanResult and exact input/output identities. Plan graph access returns copies. StandardSetupSourcePolicy and CapturedSourceClosure provide bounded closed compiler-input validation and exact captured include expansion. Session approvals are path/hash/purpose/scope bound and never serialized as authority. OrganizationBuildPolicy only narrows capabilities.

PortableProfiles contains the lossless IniDocument, typed PortableProfile/EngineLock, validators, catalog and guided profile views. Imports clear trusted extensions and force-cleanup authority. InstallerValidator supports actual early-guarded install families, preserving data/overlap/HTTPS/hash rules. Declarative PAL ServiceN remains unsupported; explicit reviewed runtime custom source is a separate expert mechanism.

InputRules validates local paths, names, versions and explicit launch choices. PackageNaming supplies suggested file names; WizardPaths retains user-customized paths when suggestions change. Static validation does not run an app or prove runtime portability.

See [project model](../docs/project-model.md), [architecture](../docs/architecture.md), and [capability matrix](../docs/portable-capability-matrix.md) for exact contracts. Current remediation source and regression checks await the all-source-complete verification gate; earlier evidence applies only to its named snapshot. Packed-module consumption is verified separately by the distribution tooling.

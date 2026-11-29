using System.IO;
using AppWrap.Build;
using AppWrap.Core;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;
using AppWrap.Generators;

/// <summary>
/// Phase 3 (PAF Package output) checks. The tree-builder level is exercised with
/// launcher compilation disabled: staging a package folder needs no Windows
/// compiler, while the pinned makensis/PAL compiles remain Windows-only (covered
/// by the real portable compile checks in Program). The transactional folder
/// publisher is exercised directly, like BatchArtifactPublisher in BatchChecks.
/// </summary>
internal static class PafPackageChecks
{
    public static async Task RunAsync(string root, string evidence, AppWrapInput input, Action<string, bool> check, Action<string, Action> reject)
    {
        var work = Path.Combine(evidence, "paf-package"); Directory.CreateDirectory(work);
        var outRoot = Path.Combine(work, "out"); Directory.CreateDirectory(outRoot);
        var folderOut = Path.Combine(outRoot, PackageNaming.GetFolderName(input.AppName));

        // --- Destination validation shape ------------------------------------
        var pafInput = input with { Mode = OutputMode.PafPackage, OutputPath = folderOut };
        InputRules.Validate(pafInput);
        check("paf package folder destination validates", true);
        // Saved autonomous projects retain the canonical current-AppWrap scratch default,
        // rather than persisting the common Temp ancestor of their linked source.
        var scratchSource = Path.Combine(work, "captured-application-source");
        Directory.CreateDirectory(scratchSource);
        File.WriteAllText(Path.Combine(scratchSource, "Fixture.exe"), "Original inert scratch planning fixture; never executed.");
        var scratchSession = ProjectSession.Open(scratchSource);
        check("new linked application project leaves scratch selection unset", scratchSession.Authoring.ScratchRoot == null);
        scratchSession.Authoring.MainExecutable = "Fixture.exe";
        scratchSession.Authoring.AppVersion = "1.0";
        scratchSession.Authoring.Targets = [OutputMode.PafPackage];
        scratchSession.Authoring.SelectedOutput = OutputMode.PafPackage;
        scratchSession.Authoring.OutputPaths[OutputMode.PafPackage] = Path.Combine(outRoot, "ScratchFixturePortable");
        var scratchProject = Path.Combine(work, "scratch-project", ProjectStore.FileName);
        Directory.CreateDirectory(Path.GetDirectoryName(scratchProject)!);
        scratchSession.SaveAs(scratchProject);
        var scratchReopened = ProjectSession.OpenFile(scratchProject);
        check("saved and reopened project preserves nullable scratch default", scratchReopened.Authoring.ScratchRoot == null);
        var firstState = Path.Combine(work, "first-appwrap-state");
        var defaultScratchPlan = await new BuildPlanningService(root, firstState).CreatePlanAsync(scratchReopened.CreateSnapshot());
        check("real planner resolves unset scratch to current AppWrap state Builds without creating it", defaultScratchPlan.CanBuild
            && defaultScratchPlan.Plan!.ScratchRoot == Path.Combine(firstState, "Builds") && !Directory.Exists(firstState));
        var futureState = Path.Combine(work, "future-appwrap-state");
        var futureScratchPlan = await new BuildPlanningService(root, futureState).CreatePlanAsync(ProjectSession.OpenFile(scratchProject).CreateSnapshot());
        check("future reopening uses that AppWrap instance state rather than capture Temp or a former lease", futureScratchPlan.CanBuild
            && futureScratchPlan.Plan!.ScratchRoot == Path.Combine(futureState, "Builds") && !Directory.Exists(futureState));
        var explicitScratch = Path.Combine(work, "explicit-user-scratch");
        scratchReopened.Authoring.ScratchRoot = explicitScratch;
        scratchReopened.Save();
        var explicitSession = ProjectSession.OpenFile(scratchProject);
        var explicitScratchPlan = await new BuildPlanningService(root, futureState).CreatePlanAsync(explicitSession.CreateSnapshot());
        check("explicit saved user scratch remains authoritative and passes ordinary validation", explicitSession.Authoring.ScratchRoot == explicitScratch
            && explicitScratchPlan.CanBuild && explicitScratchPlan.Plan!.ScratchRoot == explicitScratch && !Directory.Exists(explicitScratch));
        explicitSession.Authoring.ScratchRoot = work;
        var ancestorScratchPlan = await new BuildPlanningService(root, futureState).CreatePlanAsync(explicitSession.CreateSnapshot());
        check("common scratch ancestor is still rejected without deleting or changing source", !ancestorScratchPlan.CanBuild
            && ancestorScratchPlan.Diagnostics.Any(d => d.Message.Contains("outside the application folder and its ancestors", StringComparison.Ordinal))
            && File.ReadAllText(Path.Combine(scratchSource, "Fixture.exe")) == "Original inert scratch planning fixture; never executed.");
        check("paf folder name matches generator package id", PackageNaming.GetFolderName(input.AppName) == PortableAppsGenerator.PackageId(input));
        reject("paf package exe destination rejected", () => InputRules.Validate(pafInput with { OutputPath = folderOut + ".exe" }));
        reject("paf package destination inside source rejected", () => InputRules.Validate(pafInput with { OutputPath = Path.Combine(input.SourceFolder, "pkg") }));
        reject("paf package destination containing source rejected", () => InputRules.Validate(pafInput with { OutputPath = Path.GetDirectoryName(Path.GetFullPath(input.SourceFolder))! }));
        var fileDestination = Path.Combine(outRoot, "occupied"); File.WriteAllText(fileDestination, "x");
        reject("paf package destination occupied by a file rejected", () => InputRules.Validate(pafInput with { OutputPath = fileDestination }));
        reject("file output still requires exe name", () => InputRules.Validate(input with { OutputPath = Path.Combine(outRoot, "noext") }));
        reject("paf package build into app folder rejected", () =>
        {
            var service = new BuildService(root, Path.Combine(work, "state-boundary"));
            service.BuildAsync(pafInput with { OutputPath = Path.Combine(root, "PafPackageOut") }, CancellationToken.None).GetAwaiter().GetResult();
        });

        // --- Fixture ----------------------------------------------------------
        var fixture = Path.Combine(work, "fixture"); Directory.CreateDirectory(Path.Combine(fixture, "bin"));
        File.Copy(Environment.ProcessPath!, Path.Combine(fixture, "bin", "Demo.exe"));
        File.WriteAllText(Path.Combine(fixture, "readme.txt"), "PAF package fixture; never run by AppWrap.");
        Directory.CreateDirectory(Path.Combine(fixture, "resources"));
        File.WriteAllText(Path.Combine(fixture, "resources", "settings.json"), "{\"fixture\":true}");
        var fixtureInput = new AppWrapInput(fixture, input.AppName, input.AppVersion, "bin\\Demo.exe", true, false, folderOut, OutputMode.PafPackage);

        async Task<string> Stage(string stageName, AppWrapInput stageInput, bool paf)
        {
            var stage = Path.Combine(work, stageName); Directory.CreateDirectory(stage);
            var payload = Path.Combine(stage, "payload");
            BuildService.Snapshot(stageInput.SourceFolder, payload, CancellationToken.None);
            return await PortableBuild.StagePackageAsync(stageInput, payload, stage, work, CancellationToken.None, pafPackage: paf, compileLauncher: false);
        }

        // --- PAF package tree --------------------------------------------------
        var stagePaf = Path.Combine(work, "stage-paf");
        var package = await Stage("stage-paf", fixtureInput, paf: true);
        string InPackage(params string[] parts) => Path.Combine(new[] { package }.Concat(parts).ToArray());
        check("paf package has appinfo", File.Exists(InPackage("App", "AppInfo", "appinfo.ini")));
        check("paf package has installer.ini beside appinfo", File.Exists(InPackage("App", "AppInfo", "installer.ini")));
        check("paf package payload retained", File.ReadAllBytes(InPackage("App", "Payload", "bin", "Demo.exe")).SequenceEqual(File.ReadAllBytes(Path.Combine(fixture, "bin", "Demo.exe")))
            && File.Exists(InPackage("App", "Payload", "readme.txt")) && File.Exists(InPackage("App", "Payload", "resources", "settings.json")));
        check("paf package has help and notices", File.Exists(InPackage("help.html")) && File.Exists(InPackage("Other", "AppWrap-LICENSE.txt")) && File.Exists(InPackage("Other", "AppWrap-NATIVE-NOTICES.txt")));
        check("paf package has empty Data placeholder", Directory.Exists(InPackage("Data")) && !Directory.EnumerateFileSystemEntries(InPackage("Data")).Any());
        var hookPath = InPackage("Other", "Source", "PortableApps.comInstallerCustom.nsh");
        var guardInPackage = InPackage("Other", "Source", "AppWrap.UpgradeGuard.exe");
        check("paf package carries first-party guard hook and helper", File.Exists(hookPath) && File.Exists(guardInPackage));
        check("paf package guard helper matches staged helper", File.ReadAllBytes(guardInPackage).SequenceEqual(File.ReadAllBytes(Path.Combine(stagePaf, "AppWrap.UpgradeGuard.exe"))));
        var hook = File.ReadAllText(hookPath);
        check("paf package hook addresses helper through pinned package-root macro", hook.Contains("${APPWRAP_PACKAGE_ROOT}\\Other\\Source\\AppWrap.UpgradeGuard.exe", StringComparison.Ordinal) && !hook.Contains(stagePaf, StringComparison.Ordinal));
        var installerText = File.ReadAllText(InPackage("App", "AppInfo", "installer.ini"));
        check("paf package keeps guard coupling (NONE only with hook)", installerText.Contains("CloseEXE=NONE", StringComparison.Ordinal) && File.Exists(hookPath));
        var appInfoText = File.ReadAllText(InPackage("App", "AppInfo", "appinfo.ini"));
        check("paf package appinfo targets format 3.9", appInfoText.Contains("Type=PortableApps.comFormat", StringComparison.Ordinal) && appInfoText.Contains("Version=3.9", StringComparison.Ordinal));
        // The fixture mirrors the official installer's expected input: a package
        // folder whose App/AppInfo carries appinfo.ini + installer.ini and whose
        // payload sits under App. The whole tree must validate at PAF 3.9.
        var diagnostics = PafValidator.Validate(package);
        check("paf package passes PafValidator with zero errors", diagnostics.All(d => d.Severity != PafDiagnosticSeverity.Error));

        // --- Both portable formats use the same captured package-relative guard. ---
        var packageFile = await Stage("stage-file", fixtureInput with { Mode = OutputMode.PortableApps }, paf: false);
        string InFilePackage(params string[] parts) => Path.Combine(new[] { packageFile }.Concat(parts).ToArray());
        check("portable staging appinfo identical to paf staging", File.ReadAllBytes(InFilePackage("App", "AppInfo", "appinfo.ini")).SequenceEqual(File.ReadAllBytes(InPackage("App", "AppInfo", "appinfo.ini"))));
        check("portable staging installer.ini identical to paf staging", File.ReadAllBytes(InFilePackage("App", "AppInfo", "installer.ini")).SequenceEqual(File.ReadAllBytes(InPackage("App", "AppInfo", "installer.ini"))));
        check("portable staging omits empty Data but retains exact owned guard source helper", !Directory.Exists(InFilePackage("Data"))
            && File.ReadAllBytes(InFilePackage("Other", "Source", "AppWrap.UpgradeGuard.exe")).SequenceEqual(File.ReadAllBytes(guardInPackage)));
        var compiledHook = File.ReadAllText(InFilePackage("Other", "Source", "PortableApps.comInstallerCustom.nsh"));
        check("portable staging hook uses package root and no build-machine path", compiledHook.Contains("${APPWRAP_PACKAGE_ROOT}\\Other\\Source\\AppWrap.UpgradeGuard.exe", StringComparison.Ordinal)
            && !compiledHook.Contains(Path.GetDirectoryName(packageFile)!, StringComparison.Ordinal));

        // --- Pal profile staging ------------------------------------------------
        var profile = PortableProfileCodec.FromIniTexts("[Launch]\nProgramExecutable=Payload\\bin\\Demo.exe\n", "", null, null, PortableExecutionKind.Pal);
        var palPackage = await Stage("stage-pal", fixtureInput with { Profile = profile }, paf: true);
        var launcherIni = Path.Combine(palPackage, "App", "AppInfo", "Launcher", PortableAppsGenerator.PackageId(fixtureInput) + ".ini");
        check("paf package with profile has launcher ini", File.Exists(launcherIni) && File.ReadAllText(launcherIni).Contains("ProgramExecutable=Payload\\bin\\Demo.exe", StringComparison.Ordinal));
        check("paf package with profile passes PafValidator with zero errors", PafValidator.Validate(palPackage).All(d => d.Severity != PafDiagnosticSeverity.Error));

        // --- Export-only source is retained; exact review cannot authorize unsafe canonical hooks. ---
        var hooked = Path.Combine(work, "hooked"); Directory.CreateDirectory(Path.Combine(hooked, "Other", "Source"));
        File.Copy(Path.Combine(fixture, "bin", "Demo.exe"), Path.Combine(hooked, "Demo.exe"));
        const string exportOnly = "!error \"export-only fixture must never be compiled\"";
        File.WriteAllText(Path.Combine(hooked, "Other", "Source", "evil.nsh"), exportOnly);
        var hookedInput = new AppWrapInput(hooked, input.AppName, input.AppVersion, "Demo.exe", true, false, folderOut, OutputMode.PafPackage);
        foreach (var paf in new[] { true, false })
        {
            var stage = Path.Combine(work, "stage-export-" + paf); Directory.CreateDirectory(stage);
            var payload = Path.Combine(stage, "payload");
            BuildService.Snapshot(hooked, payload, CancellationToken.None);
            var exported = await PortableBuild.StagePackageAsync(hookedInput, payload, stage, work, CancellationToken.None, pafPackage: paf, compileLauncher: false);
            check("noncanonical source is retained as inert payload (pafPackage: " + paf + ")", File.ReadAllText(Path.Combine(exported, "App", "Payload", "Other", "Source", "evil.nsh")) == exportOnly
                && !File.ReadAllText(Path.Combine(exported, PafLayout.InstallerCustomPath)).Contains("evil.nsh", StringComparison.Ordinal));
        }
        const string unsafeHook = "!system \"never-execute-owned-fixture\"";
        var unsafeDocument = new ProjectDocumentDraft("unsafe-hook", PafLayout.InstallerCustomPath, "nsh", unsafeHook);
        var hash = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(unsafeHook)));
        var reviewedUnsafe = hookedInput with { AuthoredDocuments = [unsafeDocument], RuntimeApprovals = [new(PafLayout.InstallerCustomPath, hash, "installer")] };
        foreach (var paf in new[] { true, false })
        {
            var stage = Path.Combine(work, "stage-hook-" + paf); Directory.CreateDirectory(stage);
            var payload = Path.Combine(stage, "payload"); BuildService.Snapshot(hooked, payload, CancellationToken.None);
            var refused = false;
            try { await PortableBuild.StagePackageAsync(reviewedUnsafe, payload, stage, work, CancellationToken.None, pafPackage: paf, compileLauncher: false); }
            catch (UserInputException) { refused = true; }
            check("canonical compile-time hook refused even with exact review (pafPackage: " + paf + ")", refused);
        }

        // --- Folder publication --------------------------------------------------
        var commitRoot = Path.Combine(work, "commit"); Directory.CreateDirectory(commitRoot);
        string MakeTree(string name, string markerText)
        {
            var dir = Path.Combine(commitRoot, name);
            Directory.CreateDirectory(Path.Combine(dir, "App", "AppInfo"));
            File.WriteAllText(Path.Combine(dir, "App", "AppInfo", "appinfo.ini"), markerText);
            Directory.CreateDirectory(Path.Combine(dir, "Data"));
            return dir;
        }
        var staged = MakeTree("staged-v1", "version one");
        var stagedSnapshot = SourceSnapshot.Compute(staged);
        var destination = Path.Combine(commitRoot, "DestPortable");
        var published = await FolderArtifactPublisher.PublishAsync(staged, stagedSnapshot.Sha256!, stagedSnapshot.TotalBytes, destination, FolderOutputIdentity.Capture(destination), CancellationToken.None);
        check("folder publish creates destination with staged hash", Directory.Exists(destination) && SourceSnapshot.Compute(destination).Sha256 == stagedSnapshot.Sha256 && published.Result.Sha256 == stagedSnapshot.Sha256 && published.Result.OutputPath == destination);
        check("folder publish leaves no owned temp folders", !Directory.EnumerateDirectories(commitRoot, ".appwrap-*").Any());

        File.WriteAllText(Path.Combine(destination, "marker.txt"), "user edit after publish");
        var existing = FolderOutputIdentity.Capture(destination);
        var staged2 = MakeTree("staged-v2", "version two");
        var staged2Snapshot = SourceSnapshot.Compute(staged2);
        var republished = await FolderArtifactPublisher.PublishAsync(staged2, staged2Snapshot.Sha256!, staged2Snapshot.TotalBytes, destination, existing, CancellationToken.None);
        check("folder publish replaces existing folder", File.ReadAllText(Path.Combine(destination, "App", "AppInfo", "appinfo.ini")) == "version two" && !File.Exists(Path.Combine(destination, "marker.txt")) && republished.Result.Sha256 == staged2Snapshot.Sha256);
        check("folder publish removes backup and durable map after success", !Directory.EnumerateDirectories(commitRoot, ".appwrap-*.backup").Any()
            && !Directory.EnumerateFiles(commitRoot, ".appwrap-publication-*.json").Any());

        var destination2 = Path.Combine(commitRoot, "DestRollback");
        Directory.CreateDirectory(Path.Combine(destination2, "App"));
        File.WriteAllText(Path.Combine(destination2, "App", "keep.txt"), "original");
        var original2 = FolderOutputIdentity.Capture(destination2);
        var staged3 = MakeTree("staged-v3", "version three");
        var staged3Snapshot = SourceSnapshot.Compute(staged3);
        var rolledBack = false;
        try
        {
            await FolderArtifactPublisher.PublishAsync(staged3, staged3Snapshot.Sha256!, staged3Snapshot.TotalBytes, destination2, original2, CancellationToken.None,
                beforeReplace: () =>
                {
                    var mapPath = Directory.EnumerateFiles(commitRoot, ".appwrap-publication-*.json").Single();
                    var mapped = PublicationRecovery.Read(mapPath).Entries.Single();
                    check("durable typed folder map names verified pending and prior backup before replacement", mapped.ArtifactKind == PublicationArtifactKind.Folder
                        && mapped.Destination == destination2 && mapped.OriginalSha256 == original2.Hash
                        && mapped.PreparedSha256 == staged3Snapshot.Sha256 && mapped.PreparedBytes == staged3Snapshot.TotalBytes
                        && mapped.Backup != null && SourceSnapshot.Compute(mapped.Backup).Sha256 == original2.Hash
                        && SourceSnapshot.Compute(mapped.Backup).TotalBytes == mapped.OriginalBytes && SourceSnapshot.Compute(mapped.Pending).Sha256 == staged3Snapshot.Sha256);
                    throw new InvalidOperationException("Simulated commit failure.");
                });
        }
        catch (BuildFailureException) { rolledBack = true; }
        check("folder publish failure rolls back", rolledBack && File.ReadAllText(Path.Combine(destination2, "App", "keep.txt")) == "original" && !Directory.EnumerateDirectories(commitRoot, ".appwrap-*").Any()
            && !Directory.EnumerateFiles(commitRoot, ".appwrap-publication-*.json").Any());

        await RecoveryFailureCases(commitRoot, staged3, staged3Snapshot, check);
        var identity = FolderOutputIdentity.Capture(destination2);
        File.WriteAllText(Path.Combine(destination2, "App", "changed.txt"), "changed after capture");
        reject("folder identity detects destination change", () => identity.Verify());
    }
    private static async Task RecoveryFailureCases(string root, string staged, SourceSnapshot prepared, Action<string, bool> check)
    {
        (string Parent, string Destination, FolderOutputIdentity Identity) Original(string name)
        {
            var parent = Path.Combine(root, name); var destination = Path.Combine(parent, "package");
            Directory.CreateDirectory(destination); File.WriteAllText(Path.Combine(destination, "keep.txt"), "original");
            return (parent, destination, FolderOutputIdentity.Capture(destination));
        }
        static (string Path, PublicationRecoveryEntry Entry) ReadMap(string parent)
        {
            var path = Directory.EnumerateFiles(parent, ".appwrap-publication-*.json").Single();
            return (path, PublicationRecovery.Read(path).Entries.Single());
        }
        var emptyCopy = Original("empty-unverified-copy"); var emptySource = Path.Combine(emptyCopy.Parent, "source"); Directory.CreateDirectory(emptySource);
        var emptyIdentity = SourceSnapshot.Compute(emptySource); string? emptyPending = null;
        var emptyError = new IOException("Empty preverification failure"); Exception? emptyObserved = null;
        try
        {
            await FolderArtifactPublisher.PublishAsync(emptySource, emptyIdentity.Sha256!, emptyIdentity.TotalBytes, emptyCopy.Destination, emptyCopy.Identity, default,
                beforePendingVerification: path => { emptyPending = path; throw emptyError; });
        }
        catch (Exception error) { emptyObserved = error; }
        check("empty unverified pending cleanup removes only its positively identified empty directory", ReferenceEquals(emptyObserved, emptyError)
            && emptyPending != null && !Directory.Exists(emptyPending) && OperationCleanup.GetOutcome(emptyError) == null
            && SourceSnapshot.Compute(emptyCopy.Destination).Sha256 == emptyCopy.Identity.Hash);
        var unverified = Original("unverified-copy-error"); string? unverifiedPath = null;
        var copyError = new IOException("Injected preverification copy failure"); Exception? copyFailure = null;
        try
        {
            await FolderArtifactPublisher.PublishAsync(staged, prepared.Sha256!, prepared.TotalBytes, unverified.Destination, unverified.Identity, default,
                beforePendingVerification: path => { unverifiedPath = path; File.WriteAllText(Path.Combine(path, "foreign.keep"), "introduced bytes"); throw copyError; });
        }
        catch (Exception error) { copyFailure = error; }
        var unverifiedCleanup = copyFailure == null ? null : OperationCleanup.GetOutcome(copyFailure);
        check("unverified copy failure preserves introduced bytes and primary error without touching original", ReferenceEquals(copyFailure, copyError)
            && unverifiedPath != null && unverifiedCleanup?.RetainedPaths.SequenceEqual([unverifiedPath]) == true
            && unverifiedCleanup.Warnings.Any(warning => warning.Contains("never hash-verified"))
            && File.ReadAllText(Path.Combine(unverifiedPath, "foreign.keep")) == "introduced bytes"
            && SourceSnapshot.Compute(unverified.Destination).Sha256 == unverified.Identity.Hash
            && !Directory.EnumerateFiles(unverified.Parent, ".appwrap-publication-*.json").Any());
        var cancelledCopy = Original("unverified-copy-cancel"); string? cancelledPath = null; Exception? cancellationFailure = null;
        using (var cancelCopy = new CancellationTokenSource())
        {
            try
            {
                await FolderArtifactPublisher.PublishAsync(staged, prepared.Sha256!, prepared.TotalBytes, cancelledCopy.Destination, cancelledCopy.Identity, cancelCopy.Token,
                    beforePendingVerification: path => { cancelledPath = path; File.WriteAllText(Path.Combine(path, "foreign.keep"), "cancelled unknown bytes"); cancelCopy.Cancel(); });
            }
            catch (Exception error) { cancellationFailure = error; }
            var cancelledCleanup = cancellationFailure == null ? null : OperationCleanup.GetOutcome(cancellationFailure);
            check("preverification cancellation retains caller token and every unknown copied file", cancellationFailure is OperationCanceledException cancelled
                && cancelled.CancellationToken == cancelCopy.Token && cancelledPath != null
                && cancelledCleanup?.RetainedPaths.SequenceEqual([cancelledPath]) == true
                && File.ReadAllText(Path.Combine(cancelledPath, "foreign.keep")) == "cancelled unknown bytes"
                && SourceSnapshot.Compute(cancelledCopy.Destination).Sha256 == cancelledCopy.Identity.Hash
                && !Directory.EnumerateFiles(cancelledCopy.Parent, ".appwrap-publication-*.json").Any());
        }
        var partial = Original("locked-source-partial-copy"); var partialSource = Path.Combine(partial.Parent, "source"); Directory.CreateDirectory(partialSource);
        File.WriteAllText(Path.Combine(partialSource, "first.txt"), "first inert input"); File.WriteAllText(Path.Combine(partialSource, "second.txt"), "second inert input");
        var partialIdentity = SourceSnapshot.Compute(partialSource);
        // Observe this unchanged owned directory's enumeration, then deny the last source read. Earlier copies remain unverified.
        var ordered = Directory.EnumerateFiles(partialSource).ToArray(); Exception? sharingFailure = null; bool reachedVerification = false;
        using (var lockedSource = new FileStream(ordered[^1], FileMode.Open, FileAccess.Read, FileShare.None))
        {
            try
            {
                await FolderArtifactPublisher.PublishAsync(partialSource, partialIdentity.Sha256!, partialIdentity.TotalBytes, partial.Destination, partial.Identity, default,
                    beforePendingVerification: _ => reachedVerification = true);
            }
            catch (Exception error) { sharingFailure = error; }
        }
        var partialCleanup = sharingFailure == null ? null : OperationCleanup.GetOutcome(sharingFailure);
        var partialPath = partialCleanup?.RetainedPaths.SingleOrDefault();
        check("actual partial copy sharing failure retains earlier copied bytes without recursive cleanup", sharingFailure is IOException
            && (sharingFailure.HResult & 0xFFFF) == 32 && !reachedVerification && partialPath != null
            && File.ReadAllText(Path.Combine(partialPath, Path.GetFileName(ordered[0]))) == File.ReadAllText(ordered[0])
            && !File.Exists(Path.Combine(partialPath, Path.GetFileName(ordered[^1])))
            && SourceSnapshot.Compute(partial.Destination).Sha256 == partial.Identity.Hash);
        var failed = Original("rollback-incomplete"); string? failedMap = null; PublicationRecoveryEntry? failedEntry = null; BuildFailureException? primary = null;
        try
        {
            await FolderArtifactPublisher.PublishAsync(staged, prepared.Sha256!, prepared.TotalBytes, failed.Destination, failed.Identity, default,
                beforeReplace: () => { (failedMap, failedEntry) = ReadMap(failed.Parent); throw new IOException("Primary replace failure"); },
                beforeRollback: () => throw new IOException("Secondary rollback failure"));
        }
        catch (BuildFailureException error) { primary = error; }
        var cleanup = primary == null ? null : OperationCleanup.GetOutcome(primary);
        check("failed folder rollback retains original backup and map in typed cleanup", primary != null && primary.Details.Contains("Primary replace failure")
            && failedMap != null && failedEntry?.Backup != null && cleanup?.RetainedPaths.Contains(failedMap) == true
            && cleanup.RetainedPaths.Contains(failedEntry.Backup) && File.ReadAllText(Path.Combine(failedEntry.Backup, "keep.txt")) == "original"
            && SourceSnapshot.Compute(failedEntry.Backup).Sha256 == failed.Identity.Hash && !Directory.Exists(failed.Destination)
            && PublicationRecovery.Read(failedMap).Entries.Single().OriginalSha256 == failed.Identity.Hash);
        var changed = Original("changed-backup"); string? changedMap = null; PublicationRecoveryEntry? changedEntry = null;
        try
        {
            await FolderArtifactPublisher.PublishAsync(staged, prepared.Sha256!, prepared.TotalBytes, changed.Destination, changed.Identity, default,
                beforeReplace: () => { (changedMap, changedEntry) = ReadMap(changed.Parent); File.WriteAllText(Path.Combine(changedEntry.Backup!, "unknown.keep"), "unexpected neighbor"); throw new IOException("Replace failed after backup changed"); });
        }
        catch (BuildFailureException) { }
        check("changed original backup is never removed to make rollback succeed", changedMap != null && changedEntry?.Backup != null && File.Exists(changedMap)
            && File.ReadAllText(Path.Combine(changedEntry.Backup, "unknown.keep")) == "unexpected neighbor"
            && File.ReadAllText(Path.Combine(changedEntry.Backup, "keep.txt")) == "original" && !Directory.Exists(changed.Destination));
        var appeared = Original("appeared-destination"); string? appearedMap = null; PublicationRecoveryEntry? appearedEntry = null;
        try
        {
            await FolderArtifactPublisher.PublishAsync(staged, prepared.Sha256!, prepared.TotalBytes, appeared.Destination, appeared.Identity, default,
                beforeReplace: () => { (appearedMap, appearedEntry) = ReadMap(appeared.Parent); Directory.CreateDirectory(appeared.Destination); File.WriteAllText(Path.Combine(appeared.Destination, "foreign.keep"), "foreign output"); });
        }
        catch (BuildFailureException) { }
        check("new unknown destination and prior backup both survive failed folder replacement", appearedMap != null && appearedEntry?.Backup != null
            && File.Exists(appearedMap) && File.ReadAllText(Path.Combine(appeared.Destination, "foreign.keep")) == "foreign output"
            && File.ReadAllText(Path.Combine(appearedEntry.Backup, "keep.txt")) == "original");
        var pendingChanged = Original("changed-pending"); string? pendingMap = null; PublicationRecoveryEntry? pendingEntry = null;
        try
        {
            await FolderArtifactPublisher.PublishAsync(staged, prepared.Sha256!, prepared.TotalBytes, pendingChanged.Destination, pendingChanged.Identity, default,
                beforeReplace: () => { (pendingMap, pendingEntry) = ReadMap(pendingChanged.Parent); File.WriteAllText(Path.Combine(pendingEntry.Pending, "unknown.keep"), "changed pending"); });
        }
        catch (BuildFailureException) { }
        check("changed prepared tree survives cleanup with its durable map and restored original", pendingMap != null && pendingEntry != null
            && File.Exists(pendingMap) && File.ReadAllText(Path.Combine(pendingEntry.Pending, "unknown.keep")) == "changed pending"
            && File.ReadAllText(Path.Combine(pendingChanged.Destination, "keep.txt")) == "original");
        var locked = Original("successful-retention"); string? lockedMap = null; PublicationRecoveryEntry? lockedEntry = null; FileStream? held = null;
        try
        {
            var result = await FolderArtifactPublisher.PublishAsync(staged, prepared.Sha256!, prepared.TotalBytes, locked.Destination, locked.Identity, default,
                beforeReplace: () => { (lockedMap, lockedEntry) = ReadMap(locked.Parent); held = new FileStream(Path.Combine(lockedEntry.Backup!, "keep.txt"), FileMode.Open, FileAccess.Read, FileShare.Read); });
            check("successful folder publication warns with both retained backup and durable map", lockedMap != null && lockedEntry?.Backup != null
                && result.Warning?.Contains(lockedMap) == true && result.Warning.Contains(lockedEntry.Backup)
                && File.Exists(lockedMap) && SourceSnapshot.Compute(locked.Destination).Sha256 == prepared.Sha256);
        }
        finally { held?.Dispose(); }
    }

}

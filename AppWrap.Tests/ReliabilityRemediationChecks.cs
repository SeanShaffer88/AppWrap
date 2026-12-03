using System.Text.Json;
using System.Text.Json.Nodes;
using AppWrap.Core;
using AppWrap.Build;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

/// <summary>Regression source only until the controller opens final verification.</summary>
internal static class ReliabilityRemediationChecks
{
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var work = Path.Combine(evidence, "reliability-remediation"); Directory.CreateDirectory(work);
        var package = Path.Combine(work, "package"); Directory.CreateDirectory(package);
        File.WriteAllBytes(Path.Combine(package, "fixture.exe"), [0]); // Never executed: runner seam only.
        var request = new TestRunRequest("Fixture", TestRunMode.Portable, package, Path.Combine(work, "report.json"), "fixture.exe");
        var limited = await TestHarness.RunAsync(request, new StubRunner(), CancellationToken.None, new LimitedRegistry(), [@"HKCU\Software"]);
        check("limited host observation cannot pass", limited.Report.Verdict == TestVerdict.Incomplete
            && limited.Report.Boundary == ObservationBoundary.HostObservation
            && limited.Report.CoverageIssues!.Any(issue => issue.Area == "Registry"));
        var restored = TestReport.FromJson(limited.Report.ToJson());
        check("report preserves coverage boundary lifetime and cleanup", restored.CoverageIssues!.Count == limited.Report.CoverageIssues!.Count
            && restored.LifetimeComplete && restored.Cleanup?.Status == "Removed");
        var primary = new OperationCanceledException("Fixture cancellation");
        try { await TestHarness.RunAsync(request, new StubRunner(primary), CancellationToken.None); check("cancellation expected", false); }
        catch (OperationCanceledException error)
        {
            check("original cancellation identity and cleanup evidence survive", ReferenceEquals(primary, error)
                && OperationCleanup.GetOutcome(error)?.Status == "Removed");
            check("cancelled run persists incomplete partial report", File.Exists(request.ReportPath)
                && TestReport.FromJson(File.ReadAllText(request.ReportPath)).Verdict == TestVerdict.Incomplete);
        }
        var isolated = await TestHarness.RunSandboxieAsync(request, new StubSandbox(), CancellationToken.None);
        check("isolated scratch observations do not claim confinement", isolated.Report.Verdict == TestVerdict.Incomplete
            && isolated.Report.Boundary == ObservationBoundary.Isolated && isolated.Report.CoverageIssues!.Any(issue => issue.Area == "Filesystem"));
        var otherwisePass = isolated.Report with { Verdict = TestVerdict.Pass, CoverageIssues = [] };
        check("required cleanup uncertainty downgrades pass", TestHarness.ApplyCleanup(otherwisePass, new("Unknown", ["fixture"], ["release failed"])).Verdict == TestVerdict.Incomplete);
        check("cleanup does not hide an observed failure", TestHarness.ApplyCleanup(otherwisePass with { Verdict = TestVerdict.Fail }, new("Retained", ["fixture"], [])).Verdict == TestVerdict.Fail);
        check("intentional scratch retention is not cleanup failure", TestHarness.ApplyCleanup(otherwisePass, new("KeptByRequest", ["fixture"], [])).Verdict == TestVerdict.Pass);
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
        var nativeFailure = new System.ComponentModel.Win32Exception(5, "Fixture termination denied");
        var cancellation = OperationCleanup.CancellationPrimary(nativeFailure, cancelled.Token, "owned-fixture");
        check("cancellation remains primary when native cleanup fails", cancellation is OperationCanceledException
            && ReferenceEquals(cancellation.InnerException, nativeFailure)
            && OperationCleanup.GetOutcome(cancellation)!.Warnings.Any(warning => warning.Contains("Fixture termination denied")));
        var retainedChild = Path.Combine(work, "owned-parent", "partial-child");
        var unrelated = Path.Combine(work, "owned-parent-other", "keep");
        var reconciled = OperationCleanup.ReconcileRemovedParent(new("Unknown", [retainedChild, unrelated], ["Original failure remains"]),
            Path.Combine(work, "owned-parent"), new("Removed", [], []));
        check("proven parent removal reconciles only its own descendants", reconciled.Status == "Incomplete" && reconciled.RetainedPaths.SequenceEqual([unrelated])
            && reconciled.Warnings.Contains("Original failure remains"));
        check("uncertain parent cleanup cannot clear retained paths", OperationCleanup.ReconcileRemovedParent(new("Retained", [retainedChild], []),
            Path.Combine(work, "owned-parent"), new("Unknown", [], [])).RetainedPaths.Contains(retainedChild));
        var first = SandboxieBoxSpec.Profiling(Path.Combine(work, "box"));
        var second = SandboxieBoxSpec.Profiling(Path.Combine(work, "box"));
        check("sandbox names are unique and within supported length", first.BoxName != second.BoxName
            && new[] { first.BoxName, second.BoxName }.All(name => name.Length == 32 && name.StartsWith("AW_", StringComparison.Ordinal)
                && name[3..].All(char.IsAsciiHexDigit)));
        var staged = Path.Combine(work, "staged"); Directory.CreateDirectory(staged); File.WriteAllText(Path.Combine(staged, "payload"), "fixture");
        var destination = Path.Combine(work, "published");
        using var cancel = new CancellationTokenSource(); cancel.Cancel();
        try
        {
            await FolderArtifactPublisher.PublishAsync(staged, "unused", 7, destination, FolderOutputIdentity.Capture(destination), cancel.Token);
            check("publication cancellation expected", false);
        }
        catch (OperationCanceledException)
        {
            check("already-cancelled publication creates no pending or destination", !Directory.EnumerateDirectories(work, ".appwrap-*.tmp").Any()
                && !Directory.Exists(destination));
        }
        RecoveryMapCases(work, check);
        WorkspaceInitializationCases(work, check);
    }
    private static void RecoveryMapCases(string work, Action<string, bool> check)
    {
        var root = Path.Combine(work, "map-shapes"); Directory.CreateDirectory(root);
        var hash = new string('A', 64);
        var entry = new PublicationRecoveryEntry(Path.Combine(root, "app.exe"), Path.Combine(root, ".appwrap-fixture.tmp"), null, false, null, hash, 7);
        var original = new PublicationRecoveryReport(1, "Prepared", DateTimeOffset.UtcNow, [entry]);
        var node = JsonSerializer.SerializeToNode(original)!.AsObject();
        var legacy = node["Entries"]![0]!.AsObject(); legacy.Remove("ArtifactKind"); legacy.Remove("OriginalBytes");
        var legacyPath = Path.Combine(root, "legacy.json"); File.WriteAllText(legacyPath, node.ToJsonString());
        check("schema1 legacy seven-field file recovery entries remain inspectable", PublicationRecovery.Read(legacyPath).Entries.Single().ArtifactKind == PublicationArtifactKind.File);
        var folder = entry with { Destination = Path.Combine(root, "folder"), OriginalExisted = true, OriginalSha256 = hash,
            Backup = Path.Combine(root, ".appwrap-fixture.backup"), ArtifactKind = PublicationArtifactKind.Folder, OriginalBytes = 4 };
        var folderPath = Path.Combine(root, "folder.json"); PublicationRecovery.Write(folderPath, "Prepared", [folder]);
        var loaded = PublicationRecovery.Read(folderPath);
        check("folder recovery maps carry explicit tree kind and both byte identities", loaded.Schema == 2 && loaded.Entries.Single() == folder
            && loaded.Guidance == PublicationRecovery.InspectionGuidance && loaded.Guidance.Contains("no restoration or deletion authority"));
        Action<JsonObject>[] invalid = [
            map => map["Entries"] = null,
            map => map["Entries"]![0] = null,
            map => map["Entries"]![0]!["ArtifactKind"] = null,
            map => map["Entries"]![0]!["ArtifactKind"] = "UnknownKind",
            map => map["Entries"]![0]!["ArtifactKind"] = 99,
            map => map["Entries"]![0]!["PreparedSha256"] = null,
            map => map["Entries"]![0]!["PreparedBytes"] = -1,
            map => map["Entries"]![0]!["Destination"] = map["Entries"]![0]!["Pending"]!.GetValue<string>(),
            map => map["Schema"] = 3
        ];
        for (var index = 0; index < invalid.Length; index++)
        {
            var malformed = JsonSerializer.SerializeToNode(original)!.AsObject(); invalid[index](malformed);
            var path = Path.Combine(root, "invalid-" + index + ".json"); File.WriteAllText(path, malformed.ToJsonString());
            var refused = false; try { _ = PublicationRecovery.Read(path); } catch (UserInputException) { refused = true; }
            check("malformed/null/unknown recovery shape refuses without action " + index, refused && !File.Exists(entry.Destination));
        }
        var duplicate = Path.Combine(root, "duplicate.json");
        File.WriteAllText(duplicate, JsonSerializer.Serialize(original).Replace("\"Schema\":1", "\"Schema\":1,\"Schema\":1", StringComparison.Ordinal));
        var duplicateRefused = false; try { _ = PublicationRecovery.Read(duplicate); } catch (UserInputException) { duplicateRefused = true; }
        check("duplicate recovery fields refuse ambiguous inspection", duplicateRefused);
        var empty = Path.Combine(root, "null.json"); File.WriteAllText(empty, "null");
        var nullRefused = false; try { _ = PublicationRecovery.Read(empty); } catch (UserInputException) { nullRefused = true; }
        check("null recovery document refuses without adopting any path", nullRefused);
        var oversized = Path.Combine(root, "oversized.json"); File.WriteAllText(oversized, new string(' ', 1_000_001));
        var largeRefused = false; try { _ = PublicationRecovery.Read(oversized); } catch (UserInputException) { largeRefused = true; }
        check("recovery reads enforce the opened-byte bound", largeRefused);
    }
    private static void WorkspaceInitializationCases(string work, Action<string, bool> check)
    {
        var parent = Path.Combine(work, "workspace-init"); Directory.CreateDirectory(parent);
        var sibling = Path.Combine(parent, "unrelated.keep"); File.WriteAllText(sibling, "untouched sibling");
        OwnedBuildWorkspace New(string name) => new(parent, Path.Combine(parent, name));
        var failedEvidence = New("evidence-failure"); var primary = new IOException("Original evidence initialization failure"); Exception? observed = null;
        try { failedEvidence.Initialize(default, () => throw primary); } catch (Exception error) { observed = error; }
        var removed = failedEvidence.Cleanup();
        check("evidence initialization failure preserves primary and removes only its empty new child", ReferenceEquals(primary, observed)
            && removed.Status == "Removed" && failedEvidence.State == BuildWorkspaceState.Removed && !Directory.Exists(failedEvidence.Stage));
        var failedMarker = New("marker-failure"); var markerError = new IOException("Original marker initialization failure"); observed = null; var disposed = false;
        try { failedMarker.Initialize(default, () => new FixtureScope(() => disposed = true), () => throw markerError); } catch (Exception error) { observed = error; }
        removed = failedMarker.Cleanup();
        check("marker initialization failure restores evidence scope and removes only empty unmarked child", ReferenceEquals(markerError, observed)
            && disposed && removed.Status == "Removed" && !Directory.Exists(failedMarker.Stage));
        var partial = New("partial-unmarked"); var partialError = new IOException("Marker step failed after an unexpected entry appeared"); observed = null;
        var foreign = Path.Combine(partial.Stage, "unexpected.keep");
        try { partial.Initialize(default, () => new FixtureScope(), () => { File.WriteAllText(foreign, "keep exact bytes"); throw partialError; }); }
        catch (Exception error) { observed = error; }
        var retained = partial.Cleanup();
        if (observed != null) OperationCleanup.Attach(observed, retained);
        check("nonempty unmarked child is retained with its exact path and original error", ReferenceEquals(observed, partialError)
            && partial.State == BuildWorkspaceState.Retained && retained.RetainedPaths.SequenceEqual([partial.Stage])
            && OperationCleanup.GetOutcome(partialError)?.RetainedPaths.Contains(partial.Stage) == true && File.ReadAllText(foreign) == "keep exact bytes");
        var collision = New("existing-collision"); Directory.CreateDirectory(collision.Stage);
        var existing = Path.Combine(collision.Stage, "existing.keep"); File.WriteAllText(existing, "not ours"); observed = null;
        try { collision.Initialize(default, () => new FixtureScope()); } catch (Exception error) { observed = error; }
        var notRequired = collision.Cleanup();
        check("colliding build path is never adopted or removed", observed is IOException && !collision.Created
            && notRequired.Status == "NotRequired" && File.ReadAllText(existing) == "not ours" && !File.Exists(collision.Marker));
        var cancelled = New("cancelled-unmarked"); using var cancel = new CancellationTokenSource(); observed = null;
        try { cancelled.Initialize(cancel.Token, () => new FixtureScope(), cancel.Cancel); } catch (Exception error) { observed = error; }
        removed = cancelled.Cleanup();
        check("cancelled initialization retains cancellation and cleans only its empty child", observed is OperationCanceledException cancellation
            && cancellation.CancellationToken == cancel.Token && removed.Status == "Removed" && !Directory.Exists(cancelled.Stage));
        var changed = New("changed-marker"); changed.Initialize(default, () => new FixtureScope()).Dispose();
        File.WriteAllText(changed.Marker, new string('0', 32)); File.WriteAllText(Path.Combine(changed.Stage, "payload"), "retain payload");
        retained = changed.Cleanup();
        check("changed ownership marker prevents recursive scratch cleanup", retained.RetainedPaths.Contains(changed.Stage)
            && File.ReadAllText(Path.Combine(changed.Stage, "payload")) == "retain payload");
        var cleanupFailure = New("cleanup-failure"); cleanupFailure.Initialize(default, () => new FixtureScope()).Dispose();
        var buildFailure = new IOException("Primary compile failure");
        retained = cleanupFailure.Cleanup(() => throw new IOException("Secondary cleanup failure")); OperationCleanup.Attach(buildFailure, retained);
        check("cleanup failure attaches exact scratch path without replacing primary", buildFailure.Message == "Primary compile failure"
            && OperationCleanup.GetOutcome(buildFailure)?.RetainedPaths.SequenceEqual([cleanupFailure.Stage]) == true && Directory.Exists(cleanupFailure.Stage));
        var busy = New("locked-cleanup"); busy.Initialize(default, () => new FixtureScope()).Dispose();
        var busyFile = Path.Combine(busy.Stage, "payload"); File.WriteAllText(busyFile, "still locked");
        using (var held = new FileStream(busyFile, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            var busyCleanup = busy.Cleanup();
            check("real sharing failure preserves scratch ownership marker and exact retained path", busyCleanup.RetainedPaths.SequenceEqual([busy.Stage])
                && File.Exists(busy.Marker) && File.ReadAllText(busyFile) == "still locked");
        }
        var success = New("normal-cleanup"); success.Initialize(default, () => new FixtureScope()).Dispose();
        Directory.CreateDirectory(Path.Combine(success.Stage, "nested")); File.WriteAllText(Path.Combine(success.Stage, "nested", "payload"), "owned");
        removed = success.Cleanup();
        check("normal build cleanup removes only its positively owned child", removed.Status == "Removed" && !Directory.Exists(success.Stage)
            && Directory.Exists(parent) && File.ReadAllText(sibling) == "untouched sibling");
    }
    private sealed class FixtureScope(Action? dispose = null) : IDisposable { public void Dispose() => dispose?.Invoke(); }
    private sealed class StubRunner(Exception? error = null) : ITestProcessRunner
    {
        public Task<TestProcessOutcome> RunAsync(TestProcessStart start, TimeSpan timeout, CancellationToken token) =>
            error is null ? Task.FromResult(new TestProcessOutcome(0, false, TimeSpan.Zero)) : Task.FromException<TestProcessOutcome>(error);
    }
    private sealed class StubSandbox : ISandboxProvider
    {
        public bool IsAvailable => true;
        public Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token) =>
            Task.FromResult(new SandboxRunOutcome(0, false, TimeSpan.Zero));
        public Task<CleanupOutcome> ReleaseAsync(SandboxieBoxSpec spec, CancellationToken token) => Task.FromResult(new CleanupOutcome("Removed", [], []));
        public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec) => [];
        public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token) => RegistrySnapshot.Empty;
    }
    private sealed class LimitedRegistry : IRegistrySnapshotProvider
    {
        public RegistrySnapshot Capture(IReadOnlyList<string> roots, CancellationToken token) => new(
            new Dictionary<string, IReadOnlyDictionary<string, RegistryValueSnapshot>>(),
            [new("Registry", roots[0], "Fixture denied access")]);
    }
}

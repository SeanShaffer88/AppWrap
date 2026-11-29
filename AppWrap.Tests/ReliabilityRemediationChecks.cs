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
            && first.BoxName.Length <= 38 && Guid.TryParseExact(first.BoxName[3..], "N", out _));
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
            check("pending directory is cleaned when copy never starts", !Directory.EnumerateDirectories(work, ".appwrap-*.tmp").Any()
                && !Directory.Exists(destination));
        }
    }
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

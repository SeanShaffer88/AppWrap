using System.Security.Cryptography;
using System.Text.Json;
using AppWrap.Build.Audit;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

/// <summary>Inert provider fixtures; reads pinned OS tool bytes without executing the tool or any application.</summary>
internal static class NativeBaselineInitializationChecks
{
    internal static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "native-baseline-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(root);
        var path = Path.Combine(Environment.SystemDirectory, "reg.exe");
        var tool = new PortabilizationToolIdentity("RegistryExport/Registry64", path, Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(path))), "Registry64");
        var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_inert_native_baseline", new("inert", "inert", "inert"));
        var temporary = new Dictionary<string, string> { ["TEMP"] = "owned-inert", ["TMP"] = "owned-inert" };
        string Area() { var area = Path.Combine(root, Guid.NewGuid().ToString("N")); Directory.CreateDirectory(area); return area; }
        async Task<(Exception? Error, string Area)> Run(Fake capture, IReadOnlyList<PortabilizationToolIdentity>? tools = null, CancellationToken token = default)
        {
            var area = Area(); Exception? error = null;
            try { await PortabilizationService.InitializeNativeBaseline(capture, lease, temporary, area, new(area), tools ?? [tool], token); capture.Order.Add("target eligible"); }
            catch (Exception observed) { error = observed; }
            return (error, area);
        }
        var good = new Fake(lease); var success = await Run(good);
        using (var receipt = JsonDocument.Parse(File.ReadAllBytes(Directory.GetFiles(success.Area, "*.outcome.private.json").Single())))
            check("native initialization uses exact owned lease planned system reg help temporary environment and preparing receipt before baseline",
                success.Error == null && good.Order.SequenceEqual(new[] { "initialize", "baseline", "target eligible" })
                && good.Path == path && good.Arguments.SequenceEqual(new[] { "/?" }) && ReferenceEquals(good.Environment, temporary)
                && good.Timeout == TimeSpan.FromSeconds(30) && good.Purpose == SandboxCaptureRunPurpose.Extraction
                && receipt.RootElement.GetProperty("Action").GetString() == "NativeBaselineInitialization"
                && receipt.RootElement.GetProperty("Phase").GetString() == "Preparing"
                && File.Exists(Path.Combine(success.Area, "native-before.private.json")));
        foreach (var outcome in new[] { new SandboxRunOutcome(1, false, TimeSpan.Zero), new SandboxRunOutcome(0, true, TimeSpan.Zero),
            new SandboxRunOutcome(0, false, TimeSpan.Zero) { ForcedTermination = true }, new SandboxRunOutcome(0, false, TimeSpan.Zero, false),
            new SandboxRunOutcome(0, false, TimeSpan.Zero) { CapturedOutput = new string('x', 16385) },
            new SandboxRunOutcome(0, false, TimeSpan.Zero) { CoverageIssues = [new("Registry", "inert", "unavailable")] } })
        {
            var fake = new Fake(lease) { Outcome = outcome }; var rejected = await Run(fake);
            check("native initialization nonzero timeout force incomplete lifetime truncated output or mandatory coverage stops before baseline and target",
                rejected.Error != null && fake.Order.SequenceEqual(new[] { "initialize" })
                && Directory.GetFiles(rejected.Area, "*.outcome.private.json").Length == 1 && !File.Exists(Path.Combine(rejected.Area, "native-before.private.json")));
        }
        var unavailable = new Fake(lease) { MissingRegistry = true }; var unavailableResult = await Run(unavailable);
        check("successful initialization never waives an unavailable mandatory native registry baseline",
            unavailableResult.Error?.GetType().Name == "IncompleteCapture" && unavailable.Order.SequenceEqual(new[] { "initialize", "baseline" })
            && File.Exists(Path.Combine(unavailableResult.Area, "native-before.private.json")));
        foreach (var tools in new IReadOnlyList<PortabilizationToolIdentity>[] { [], [tool, tool], [tool with { Path = Path.Combine(root, "reg.exe") }],
            [tool with { Sha256 = new string('0', 64) }], [tool with { Role = "RegistryExport/Registry32" }] })
        {
            var fake = new Fake(lease); var rejected = await Run(fake, tools);
            check("native initialization missing duplicate wrong path changed hash or wrong architecture refuses before provider and receipts",
                rejected.Error != null && fake.Order.Count == 0 && Directory.GetFiles(rejected.Area).Length == 0);
        }
        using var cancelled = new CancellationTokenSource(); cancelled.Cancel();
        var cancelledFake = new Fake(lease); var cancellation = await Run(cancelledFake, token: cancelled.Token);
        check("native initialization pre-cancellation preserves token without provider or fallback",
            cancellation.Error is OperationCanceledException error && error.CancellationToken == cancelled.Token && cancelledFake.Order.Count == 0);
        using var providerCancellation = new CancellationTokenSource();
        var providerCancelled = new Fake(lease) { Cancel = providerCancellation.Token }; var providerResult = await Run(providerCancelled, token: providerCancellation.Token);
        check("native initialization provider cancellation preserves the same token and stops before baseline",
            providerResult.Error is OperationCanceledException providerError && providerError.CancellationToken == providerCancellation.Token
            && providerCancelled.Order.SequenceEqual(new[] { "initialize" }));
    }
    private sealed class Fake(SandboxCaptureLease expected) : ISandboxCaptureProvider
    {
        internal readonly List<string> Order = [];
        internal SandboxRunOutcome Outcome = new(0, false, TimeSpan.Zero);
        internal bool MissingRegistry;
        internal CancellationToken? Cancel;
        internal string? Path;
        internal IReadOnlyList<string> Arguments = [];
        internal IReadOnlyDictionary<string, string>? Environment;
        internal TimeSpan Timeout;
        internal SandboxCaptureRunPurpose Purpose;
        public bool IsAvailable => true;
        public SandboxCaptureReadiness InspectCapture() => throw new NotSupportedException();
        public Task<SandboxCaptureLease> OpenCaptureAsync(SandboxieBoxSpec spec, PortabilizationLimits limits, CancellationToken token) => throw new NotSupportedException();
        public Task<SandboxRunOutcome> RunCapturedAsync(SandboxCaptureLease lease, string executable, IReadOnlyList<string> arguments,
            IReadOnlyDictionary<string, string> environment, TimeSpan timeout, CancellationToken token, SandboxCaptureRunPurpose purpose = SandboxCaptureRunPurpose.Installer)
        {
            if (!ReferenceEquals(lease, expected)) throw new Exception("Wrong owned lease.");
            Order.Add("initialize"); Path = executable; Arguments = arguments; Environment = environment; Timeout = timeout; Purpose = purpose;
            return Cancel is { } cancellation ? Task.FromException<SandboxRunOutcome>(new OperationCanceledException(cancellation)) : Task.FromResult(Outcome);
        }
        public Task<SandboxCaptureCheckpoint> CaptureAsync(SandboxCaptureLease lease, PortabilizationStage stage, CancellationToken token)
        {
            if (!ReferenceEquals(lease, expected) || stage != PortabilizationStage.Preparing) throw new Exception("Wrong baseline identity.");
            Order.Add("baseline");
            return Task.FromResult(new SandboxCaptureCheckpoint(lease.LeaseId, lease.BoxName, lease.Roots, stage, DateTimeOffset.UtcNow, [], [],
                MissingRegistry ? [new("Registry", "inert", "unavailable")] : [], true));
        }
        public Task<CleanupOutcome> CloseCaptureAsync(SandboxCaptureLease lease, CancellationToken token) => throw new NotSupportedException();
        public Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token) => throw new NotSupportedException();
        public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec) => throw new NotSupportedException();
        public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token) => throw new NotSupportedException();
    }
}

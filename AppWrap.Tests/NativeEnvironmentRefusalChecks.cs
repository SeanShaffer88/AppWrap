using System.Text.Json;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

/// <summary>Inert owned-environment and immutable refusal-record fixtures; no boxed or host process is launched.</summary>
internal static class NativeEnvironmentRefusalChecks
{
    internal static void Run(string evidence, Action<string, bool> check)
    {
        const string owned = @"C:\owned-native";
        var app = new Dictionary<string, string> { ["AW_CONFIG"] = @"C:\owned-native\Data\settings.ini" };
        var temporary = new Dictionary<string, string> { ["TEMP"] = owned + @"\Temp", ["TMP"] = owned + @"\Temp" };
        var combined = SandboxieProvider.MergeOwnedApplicationEnvironment(app, temporary, owned);
        app["AW_CONFIG"] = "changed"; temporary["TEMP"] = "changed";
        check("inner application environment contains exact trusted TEMP TMP and an immutable copy of application variables",
            combined["TEMP"] == owned + @"\Temp" && combined["TMP"] == owned + @"\Temp" && combined["AW_CONFIG"] == owned + @"\Data\settings.ini");
        temporary = new() { ["TEMP"] = owned + @"\Temp", ["TMP"] = owned + @"\Temp" };
        bool Reject(IReadOnlyDictionary<string, string> application, IReadOnlyDictionary<string, string>? temps = null, string root = owned)
        { try { _ = SandboxieProvider.MergeOwnedApplicationEnvironment(application, temps ?? temporary, root); return false; } catch (UserInputException) { return true; } }
        foreach (var key in new[] { "TEMP", "temp", "TmP" })
            check("candidate temporary variable collision refuses case-insensitively even for the same value", Reject(new Dictionary<string, string> { [key] = owned + @"\Temp" }));
        var sixtyTwo = Enumerable.Range(0, 62).ToDictionary(i => "AW_" + i, _ => "v");
        check("inner combined environment accepts exactly64 variables", SandboxieProvider.MergeOwnedApplicationEnvironment(sixtyTwo, temporary, owned).Count == 64);
        sixtyTwo["AW_62"] = "v";
        check("inner combined environment refuses65 variables", Reject(sixtyTwo));
        check("inner application environment retains exact128-unit parser value bound", !Reject(new Dictionary<string, string> { ["AW"] = new('v', 124) })
            && Reject(new Dictionary<string, string> { ["AW"] = new('v', 125) }));
        check("inner temporary environment requires both trusted keys", Reject(new Dictionary<string, string>(), new Dictionary<string, string> { ["TEMP"] = owned + @"\Temp" }));
        foreach (var invalid in new[] { @"C:\outside\Temp", "relative/Temp", @"C:\owned-native-other\Temp", owned + @"\Temp:stream", @"\\server\share\Temp" })
            check("inner temporary paths reject nonlocal relative escaping or stream paths", Reject(new Dictionary<string, string>(), new Dictionary<string, string> { ["TEMP"] = invalid, ["TMP"] = invalid }));
        check("inner owned root itself cannot be relative", Reject(new Dictionary<string, string>(), root: "relative"));
        var rootPath = Path.Combine(evidence, "native-refusal-" + Guid.NewGuid().ToString("N")); Directory.CreateDirectory(rootPath);
        var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_inert_refusal", new("inert-file", "inert-key", "inert-ipc"));
        var baseline = new SandboxCaptureCheckpoint(lease.LeaseId, lease.BoxName, lease.Roots, PortabilizationStage.Preparing,
            DateTimeOffset.UnixEpoch, [], [], [], true) { CheckpointId = Guid.NewGuid() };
        var first = baseline with { Stage = PortabilizationStage.CapturingRuntime, CheckpointId = Guid.NewGuid(), CapturedAt = DateTimeOffset.UnixEpoch.AddSeconds(1) };
        var candidate = new NativePortabilityCandidate("inert", "Fixture", "1.0", "inert", new('A', 64)) { ExpectedConfigPaths = [@"settings\settings.ini"] };
        PortabilizationService.WriteNativeRefusal(rootPath, candidate, PortabilizationService.NativeRefusalGuard.OutsideRegistryChanges, lease,
            baseline, baseline, first, "native-first", owned + @"\Data", owned + @"\Temp", "run-000006-NativeExercise");
        using var record = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(rootPath, "native-refusal.private.json")));
        check("native refusal diagnostic binds exact in-memory guard run and checkpoint identities without raw captured contents",
            record.RootElement.GetProperty("Guard").GetString() == "OutsideRegistryChanges"
            && record.RootElement.GetProperty("Baseline").GetProperty("CheckpointId").GetGuid() == baseline.CheckpointId
            && record.RootElement.GetProperty("Current").GetProperty("CheckpointId").GetGuid() == first.CheckpointId
            && record.RootElement.GetProperty("OwnedLease").GetProperty("LeaseId").GetGuid() == lease.LeaseId
            && !record.RootElement.TryGetProperty("Registry", out _) && !record.RootElement.TryGetProperty("Files", out _));
        bool WrongLease()
        {
            try { PortabilizationService.WriteNativeRefusal(rootPath, candidate, PortabilizationService.NativeRefusalGuard.OutsideRegistryChanges, lease,
                baseline, baseline, first with { LeaseId = Guid.NewGuid() }, "native-first", owned + @"\Data", owned + @"\Temp", "run-000006-NativeExercise"); return false; }
            catch (Exception error) when (error.GetType().Name == "IncompleteCapture") { return true; }
        }
        check("native refusal never adopts a checkpoint from another lease", WrongLease());
    }
}

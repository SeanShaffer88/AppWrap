using System.Text.Json;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;
using Identity = PortabilizationOwnedChecks.OwnedScenarioIdentity;

/// <summary>Actual owned-run ordering/finalization primitives with inert delegates; never prepares or launches an owned case.</summary>
internal static class OwnedRecoveryRunBoundaryChecks
{
    internal static async Task RunAsync(Action<string, bool> check)
    {
        var identities = Enumerable.Range(1, 31).Select(index => new Identity("c" + index.ToString("D2"), "inert-variant", "inert-fault")).ToArray();
        var scope = new PortabilizationOwnedChecks.OwnedRegistryScope("AWAutonomy7a6d1c64cd8e46c8959705dd6f5fec29");
        var checkpoint = new SandboxCaptureCheckpoint(Guid.NewGuid(), "AW_inert", new("inert", "inert", "inert"), PortabilizationStage.Validating,
            DateTimeOffset.UnixEpoch, [], [], [], true);
        var order = new List<string>();
        await PortabilizationOwnedChecks.MissingKeyBaseline(() => { order.Add("QUERY1"); return Task.FromResult(new SandboxRunOutcome(1, false, TimeSpan.Zero)); },
            () => { order.Add("mandatory snapshot"); return Task.FromResult(checkpoint); }, scope);
        order.Add("launch eligible");
        check("owned missing-key query1 initializes before mandatory baseline and launch", order.SequenceEqual(new[] { "QUERY1", "mandatory snapshot", "launch eligible" }));
        foreach (var outcome in new[] { new SandboxRunOutcome(0, false, TimeSpan.Zero), new SandboxRunOutcome(1, true, TimeSpan.Zero),
            new SandboxRunOutcome(1, false, TimeSpan.Zero, false), new SandboxRunOutcome(1, false, TimeSpan.Zero) { ForcedTermination = true } })
        {
            bool snapshot = false, refused = false;
            try { await PortabilizationOwnedChecks.MissingKeyBaseline(() => Task.FromResult(outcome), () => { snapshot = true; return Task.FromResult(checkpoint); }, scope); }
            catch (IOException) { refused = true; }
            check("owned missing-key wrong exit timeout incomplete lifetime or force refuses before baseline", refused && !snapshot);
        }
        bool mandatoryRefused = false;
        try { await PortabilizationOwnedChecks.MissingKeyBaseline(() => Task.FromResult(new SandboxRunOutcome(1, false, TimeSpan.Zero)),
            () => Task.FromResult(checkpoint with { CoverageIssues = [new("Registry", "inert", "unavailable")] }), scope); }
        catch (IOException) { mandatoryRefused = true; }
        check("owned missing-key query never waives unavailable mandatory capture", mandatoryRefused);
        SandboxCaptureCheckpoint? persisted = null;
        PortabilizationOwnedChecks.PersistOwnedCheckpoint(checkpoint, scope, value => persisted = value);
        check("owned checkpoint persistence receives the exact valid capture unchanged", ReferenceEquals(persisted, checkpoint));
        foreach (var invalid in new[] { checkpoint with { Quiescent = false },
            checkpoint with { CoverageIssues = [new("Registry64", "inert", "unavailable")] },
            checkpoint with { CoverageIssues = [new("Files", "inert", "unavailable")] } })
        {
            persisted = null; bool refused = false;
            try { PortabilizationOwnedChecks.PersistOwnedCheckpoint(invalid, scope, value => persisted = value); }
            catch (IOException error) { refused = error.Message == "Owned retained-state checkpoint is incomplete."; }
            check("owned invalid checkpoint persists exact state before unchanged strict refusal", refused && ReferenceEquals(persisted, invalid));
        }
        var invalidCapture = checkpoint with { Quiescent = false };
        var writeFailure = new IOException("inert private checkpoint persistence failure " + new string('x', 5000));
        Exception? captureError = null;
        try { PortabilizationOwnedChecks.PersistOwnedCheckpoint(invalidCapture, scope, _ => throw writeFailure); }
        catch (Exception error) { captureError = error; }
        check("invalid capture remains primary with original strict stack and bounded secondary write evidence", captureError is IOException
            && !ReferenceEquals(captureError, writeFailure) && captureError.Message == "Owned retained-state checkpoint is incomplete."
            && captureError.StackTrace!.Contains("RequireOwnedCheckpoint", StringComparison.Ordinal)
            && captureError.Data["OwnedQualification.CheckpointWriteError"] is string detail && detail.Length <= 4096
            && detail.Contains("inert private checkpoint persistence failure", StringComparison.Ordinal));
        Exception? validWriteError = null;
        try { PortabilizationOwnedChecks.PersistOwnedCheckpoint(checkpoint, scope, _ => throw writeFailure); }
        catch (Exception error) { validWriteError = error; }
        check("valid capture with failed required evidence preserves original write failure before target", ReferenceEquals(validWriteError, writeFailure));
        async Task<(Exception? Error, JsonElement Summary, int Calls)> Exercise(Func<int, CancellationToken, Task<object>> operation,
            CancellationToken token = default, Action<object>? writer = null)
        {
            JsonElement summary = default; int calls = 0; Exception? observed = null;
            try { await PortabilizationOwnedChecks.RunClaimedCases(identities, (index, actualToken) => { calls++; return operation(index, actualToken); },
                value => { summary = JsonSerializer.SerializeToElement(value); writer?.Invoke(value); }, token); }
            catch (Exception error) { observed = error; }
            return (observed, summary, calls);
        }
        static object Returned(int index) => new { Id = "c" + (index + 1).ToString("D2"), status = "DeclaredRefusalObserved", evidence = "inert actual-return fixture" };
        static int Count(JsonElement summary, string key) => summary.GetProperty(key).GetInt32();
        var diagnosticSummary = await Exercise((_, _) => Task.FromException<object>(captureError!));
        check("owned partial report durably retains bounded secondary checkpoint persistence failure", ReferenceEquals(diagnosticSummary.Error, captureError)
            && diagnosticSummary.Summary.GetProperty("cases")[0].GetProperty("checkpointWriteError").GetString() is string writeDetail
            && writeDetail.Length <= 4096 && writeDetail.Contains("inert private checkpoint persistence failure", StringComparison.Ordinal));
        var success = await Exercise((index, _) => Task.FromResult(Returned(index)));
        check("owned run reports success only after all31 actual case contracts returned and preserves expected-refusal outcomes",
            success.Error == null && success.Calls == 31 && Count(success.Summary, "completed") == 31 && Count(success.Summary, "notRun") == 0
            && success.Summary.GetProperty("status").GetString() == "PassedDeclaredOwnedScenarios"
            && success.Summary.GetProperty("limitations").GetString()!.Contains("whole-hive registry-view coverage", StringComparison.Ordinal)
            && success.Summary.GetProperty("cases")[0].GetProperty("status").GetString() == "DeclaredRefusalObserved");
        var firstFailure = new IOException("inert unexpected case failure");
        var failure = await Exercise((_, _) => Task.FromException<object>(firstFailure));
        check("first unexpected owned-case failure stops remaining30 and preserves the original exception",
            ReferenceEquals(failure.Error, firstFailure) && failure.Calls == 1 && Count(failure.Summary, "failures") == 1 && Count(failure.Summary, "notRun") == 30
            && failure.Summary.GetProperty("cases").GetArrayLength() == 31 && failure.Summary.GetProperty("cases")[1].GetProperty("status").GetString() == "NotRun");
        var cleanupFailure = new IOException("Owned box cleanup is incomplete; reported roots and evidence retained.");
        cleanupFailure.Data["OwnedQualification.Cleanup"] = new { Status = "Retained", RetainedPaths = new[] { "owned-inert" } };
        var uncertain = await Exercise((_, _) => Task.FromException<object>(cleanupFailure));
        check("cleanup uncertainty stops the matrix and retains joined cleanup evidence", ReferenceEquals(uncertain.Error, cleanupFailure) && uncertain.Calls == 1
            && uncertain.Summary.GetProperty("cases")[0].GetProperty("cleanup").GetProperty("Status").GetString() == "Retained");
        var returnedCleanup = new CleanupOutcome("Retained", ["owned-inert"], []);
        foreach (var primary in new Exception?[] { null, new IOException("inert original case failure") })
        {
            var finalizationFailure = new IOException("inert evidence write or host absence check failure");
            Exception? observed = null;
            try { PortabilizationOwnedChecks.FinalizeOwnedCleanup(returnedCleanup, primary, () => throw finalizationFailure); }
            catch (Exception error) { observed = error; }
            check("returned cleanup survives later persistence or host-absence failure with or without primary",
                ReferenceEquals(observed, finalizationFailure) && ReferenceEquals((primary ?? observed)!.Data["OwnedQualification.Cleanup"], returnedCleanup));
        }
        using var before = new CancellationTokenSource(); before.Cancel();
        var preCancelled = await Exercise((index, _) => Task.FromResult(Returned(index)), before.Token);
        check("pre-cancelled claimed run writes all31 NotRun records before propagating the same token",
            preCancelled.Error is OperationCanceledException preError && preError.CancellationToken == before.Token && preCancelled.Calls == 0
            && Count(preCancelled.Summary, "attempted") == 0 && Count(preCancelled.Summary, "notRun") == 31 && preCancelled.Summary.GetProperty("status").GetString() == "Cancelled");
        using var between = new CancellationTokenSource();
        var betweenCancelled = await Exercise((index, _) => { between.Cancel(); return Task.FromResult(Returned(index)); }, between.Token);
        check("between-case cancellation writes completed1 and remaining30 without launching next case", betweenCancelled.Error is OperationCanceledException betweenError
            && betweenError.CancellationToken == between.Token && betweenCancelled.Calls == 1 && Count(betweenCancelled.Summary, "completed") == 1 && Count(betweenCancelled.Summary, "notRun") == 30);
        using var inflight = new CancellationTokenSource(); var cancellation = new OperationCanceledException("inert in-flight cancellation", inflight.Token);
        cancellation.Data["OwnedQualification.ActiveRunStop"] = "inert joined stop evidence";
        var cancelled = await Exercise((_, _) => Task.FromException<object>(cancellation), inflight.Token);
        check("in-flight cancellation preserves exception instance token and joined-stop partial evidence", ReferenceEquals(cancelled.Error, cancellation)
            && ((OperationCanceledException)cancelled.Error!).CancellationToken == inflight.Token && cancelled.Calls == 1 && Count(cancelled.Summary, "cancelled") == 1
            && cancelled.Summary.GetProperty("cases")[0].GetProperty("activeRunStop").GetString() == "inert joined stop evidence");
        var secondary = await Exercise((_, _) => Task.FromException<object>(firstFailure), writer: _ => throw new IOException("inert summary write failure"));
        check("secondary summary write failure never masks the original owned-case failure", ReferenceEquals(secondary.Error, firstFailure)
            && firstFailure.Data["OwnedQualification.SummaryError"]?.ToString()?.Contains("inert summary write failure", StringComparison.Ordinal) == true);
        var originalOutput = Console.Out;
        (Exception? Error, JsonElement Summary, int Calls) failedOutput;
        try
        {
            Console.SetOut(new FailingOutput());
            failedOutput = await Exercise((_, _) => Task.FromException<object>(cancellation));
        }
        finally { Console.SetOut(originalOutput); }
        check("failed diagnostic output never replaces the original cancellation or partial report", ReferenceEquals(failedOutput.Error, cancellation)
            && failedOutput.Summary.GetProperty("status").GetString() == "Cancelled" && failedOutput.Calls == 1);
        var failedSuccessWrite = await Exercise((index, _) => Task.FromResult(Returned(index)), writer: _ => throw new IOException("inert all-success summary failure"));
        check("all31 successful contracts still fail when durable summary storage fails", failedSuccessWrite.Error is IOException && failedSuccessWrite.Calls == 31);
    }

    private sealed class FailingOutput : TextWriter
    {
        public override System.Text.Encoding Encoding => System.Text.Encoding.UTF8;
        public override void WriteLine(string? value) => throw new IOException("inert unavailable diagnostic output");
    }
}

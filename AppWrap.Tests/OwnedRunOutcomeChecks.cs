using System.Text.Json;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

internal static class OwnedRunOutcomeChecks
{
    internal static async Task RunAsync(Action<string, bool> check)
    {
        var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_inert", new("owned-files", "owned-key", "owned-ipc"));
        var events = new List<object>(); var documents = new List<(string Path, JsonElement Document)>();
        var json = new JsonSerializerOptions { PropertyNamingPolicy = JsonNamingPolicy.CamelCase };
        var recorder = new PortabilizationOwnedChecks.OwnedCaseOutcomeRecorder(new string('1', 32), "c01", "StringPresent", "Prepared", lease, events,
            (path, document) => documents.Add((path, JsonSerializer.SerializeToElement(document, json))));
        var complete = new SandboxRunOutcome(0, false, TimeSpan.FromSeconds(2))
        { CapturedOutput = "private inert output", CoverageIssues = [new("inert", "owned", "retained")], OwnedProcessObservationsTruncated = true };
        recorder.Record("normal-warmup", "owned-image.exe", ["--inert", "private argument"], SandboxCaptureRunPurpose.Exercise, complete, _ => { });
        var doc = documents.Single().Document;
        check("owned actual outcome receipt preserves full private outcome arguments purpose lease and controlled identity",
            documents[0].Path == "outcome-0001.private.json" && doc.GetProperty("caseId").GetString() == "c01"
            && doc.GetProperty("ownedLease").GetProperty("leaseId").GetGuid() == lease.LeaseId
            && doc.GetProperty("arguments")[1].GetString() == "private argument"
            && doc.GetProperty("purpose").GetInt32() == (int)SandboxCaptureRunPurpose.Exercise
            && doc.GetProperty("outcome").GetProperty("capturedOutput").GetString() == complete.CapturedOutput
            && doc.GetProperty("outcome").GetProperty("ownedProcessObservationsTruncated").GetBoolean()
            && doc.GetProperty("outcome").GetProperty("coverageIssues").GetArrayLength() == 1);
        foreach (var invalid in new[] { complete with { ExitCode = 7 }, complete with { TimedOut = true },
            complete with { LifetimeComplete = false }, complete with { ForcedTermination = true } })
        {
            var order = new List<string>(); var primary = new IOException("inert original strict outcome failure"); Exception? observed = null;
            try { PortabilizationOwnedChecks.PersistOwnedRunOutcome(invalid, value => { order.Add("write"); check("owned outcome persisted by identity without normalization", ReferenceEquals(value, invalid)); },
                _ => { order.Add("guard"); throw primary; }); }
            catch (Exception error) { observed = error; }
            check("invalid exit timeout lifetime or force is recorded before unchanged primary guard", ReferenceEquals(observed, primary)
                && order.SequenceEqual(new[] { "write", "guard" }));
        }
        var writeFailure = new IOException("inert receipt write failure " + new string('x', 5000));
        var setupFailure = new IOException("Owned boxed registry fixture setup failed."); Exception? actual = null;
        try { PortabilizationOwnedChecks.PersistOwnedRunOutcome(complete with { ExitCode = 7 }, _ => throw writeFailure, _ => throw setupFailure); }
        catch (Exception error) { actual = error; }
        check("invalid registry setup plus receipt failure preserves original primary and bounded secondary", ReferenceEquals(actual, setupFailure)
            && setupFailure.Data["OwnedQualification.OutcomeWriteError"] is string detail && detail.Length <= 4096);
        actual = null;
        try { PortabilizationOwnedChecks.PersistOwnedRunOutcome(complete, _ => throw writeFailure, _ => { }); }
        catch (Exception error) { actual = error; }
        check("complete runtime with failed receipt stops using the original write exception", ReferenceEquals(actual, writeFailure));
        var deferred = new List<string>(); int deferredGuards = 0;
        var later = new PortabilizationOwnedChecks.OwnedCaseOutcomeRecorder(new string('1', 32), "c01", "StringPresent", "MissingKey", lease, [],
            (_, _) => deferred.Add("receipt"));
        later.RecordBeforeExistingGuard("missing-refusal", "owned-image.exe", [], SandboxCaptureRunPurpose.Exercise, complete, _ => deferredGuards++);
        deferred.Add("snapshot"); deferred.Add("existing combined guard");
        check("successful refusal receipt leaves combined state guard at its existing post-snapshot position", deferredGuards == 0
            && deferred.SequenceEqual(new[] { "receipt", "snapshot", "existing combined guard" }));
        var failedReceiptEvents = new List<object>();
        var failedRecorder = new PortabilizationOwnedChecks.OwnedCaseOutcomeRecorder(new string('1', 32), "c01", "StringPresent", "MissingKey", lease,
            failedReceiptEvents, (_, _) => throw writeFailure);
        var refusalFailure = new IOException("inert runtime refusal guard"); actual = null;
        try { failedRecorder.RecordBeforeExistingGuard("missing-refusal", "owned-image.exe", [], SandboxCaptureRunPurpose.Exercise, complete, _ => throw refusalFailure); }
        catch (Exception error) { actual = error; }
        check("failed refusal receipt consults only known runtime failure and preserves it with actual in-memory outcome", ReferenceEquals(actual, refusalFailure)
            && failedReceiptEvents.Count == 1 && refusalFailure.Data["OwnedQualification.OutcomeWriteError"] != null);
        actual = null;
        try { failedRecorder.RecordBeforeExistingGuard("missing-refusal", "owned-image.exe", [], SandboxCaptureRunPurpose.Exercise, complete with { ExitCode = 7 }, _ => { }); }
        catch (Exception error) { actual = error; }
        check("complete refusal plus failed required receipt stops before unseen snapshot assertions", ReferenceEquals(actual, writeFailure) && failedReceiptEvents.Count == 2);
        recorder.Record("tool-reg", "reg.exe", ["QUERY", "owned-key"], SandboxCaptureRunPurpose.Extraction, complete with { ExitCode = 1 },
            value => { if (value.TimedOut || !value.LifetimeComplete || value.ForcedTermination) throw new IOException(); });
        recorder.Record("instrumented", "owned-image.exe", [], SandboxCaptureRunPurpose.Exercise, complete with { ExitCode = -1, ForcedTermination = true },
            value => { if (value.ExitCode == 0 || value.TimedOut || !value.LifetimeComplete) throw new IOException(); });
        check("query1 and intentional owned interruption retain their distinct existing predicates and sequential receipts", documents.Count == 3
            && documents[2].Path == "outcome-0003.private.json");
        var cancellation = new OperationCanceledException("inert thrown provider task", new CancellationToken(true)); int beforeThrow = documents.Count;
        try
        {
            var nonexistent = await Task.FromException<SandboxRunOutcome>(cancellation);
            recorder.Record("normal-warmup", "owned-image.exe", [], SandboxCaptureRunPurpose.Exercise, nonexistent, _ => { });
        }
        catch (OperationCanceledException error) { check("thrown or cancelled provider task never invents an outcome receipt", ReferenceEquals(error, cancellation) && documents.Count == beforeThrow); }
        var cleanupFailure = new IOException("inert cleanup-only failure");
        cleanupFailure.Data["OwnedQualification.Cleanup"] = new CleanupOutcome("Retained", ["owned-root"], []);
        JsonElement eventDocument = default;
        PortabilizationOwnedChecks.PersistOwnedCaseEvents(cleanupFailure, events, value => eventDocument = JsonSerializer.SerializeToElement(value, json));
        check("case event projection preserves actual outcomes and cleanup-only primary after finalization", cleanupFailure.Data["OwnedQualification.Events"] is object[] captured
            && captured.Length == events.Count && eventDocument.GetProperty("cleanup").GetProperty("status").GetString() == "Retained");
        PortabilizationOwnedChecks.PersistOwnedCaseEvents(cleanupFailure, events, _ => throw writeFailure);
        check("projection failure remains bounded secondary to cleanup or case primary", cleanupFailure.Data["OwnedQualification.EventsWriteError"] is string projectionError
            && projectionError.Length <= 4096);
        actual = null;
        try { PortabilizationOwnedChecks.PersistOwnedCaseEvents(null, events, _ => throw writeFailure); }
        catch (Exception error) { actual = error; }
        check("success cannot escape failed required event projection and retains bounded observed events", ReferenceEquals(actual, writeFailure)
            && writeFailure.Data["OwnedQualification.Events"] is object[]);
        var identities = Enumerable.Range(1, 31).Select(index => new PortabilizationOwnedChecks.OwnedScenarioIdentity("c" + index.ToString("D2"), "inert", "inert")).ToArray();
        async Task<JsonElement> Partial(Exception primary)
        {
            JsonElement summary = default;
            try { await PortabilizationOwnedChecks.RunClaimedCases(identities, (_, _) => Task.FromException<object>(primary),
                value => summary = JsonSerializer.SerializeToElement(value, json), default); }
            catch (Exception error) { check("actual failed projection preserves original exception identity", ReferenceEquals(error, primary)); }
            return summary;
        }
        var retained = await Partial(cleanupFailure);
        check("durable partial report retains case outcomes and bounded secondary receipt or projection failures",
            retained.GetProperty("cases")[0].GetProperty("caseEvents").GetArrayLength() == events.Count
            && retained.GetProperty("cases")[0].GetProperty("eventsWriteError").GetString()!.Length <= 4096);
        foreach (var tooLarge in new IReadOnlyList<object>[] { Enumerable.Repeat<object>("inert", 257).ToArray(),
            new object[] { new { payload = new string('x', 16 * 1024 * 1024 + 1) } } })
        {
            var primary = new IOException("inert original failure before over-budget event evidence"); bool attemptedWrite = false;
            primary.Data["OwnedQualification.Events"] = tooLarge;
            PortabilizationOwnedChecks.PersistOwnedCaseEvents(primary, tooLarge, _ => attemptedWrite = true);
            var partial = await Partial(primary);
            check("over-budget event arrays never enter durable failed projection and preserve bounded primary diagnostics", !attemptedWrite
                && partial.GetProperty("cases")[0].GetProperty("caseEvents").ValueKind == JsonValueKind.Null
                && partial.GetProperty("cases")[0].GetProperty("eventsWriteError").GetString()!.Length <= 4096
                && partial.GetRawText().Length < 20000);
        }
        var boundedEvents = new List<object>(); int receiptCount = 0;
        var bounded = new PortabilizationOwnedChecks.OwnedCaseOutcomeRecorder(new string('1', 32), "c01", "inert", "inert", lease, boundedEvents, (_, _) => receiptCount++);
        for (int index = 0; index < 128; index++) bounded.Record("tool-reg", "reg.exe", [], SandboxCaptureRunPurpose.Extraction, complete, _ => { });
        bool budgetRefused = false;
        try { bounded.Record("tool-reg", "reg.exe", [], SandboxCaptureRunPurpose.Extraction, complete, _ => { }); }
        catch (IOException) { budgetRefused = true; }
        check("per-case outcome count is finite without deleting or truncating existing receipts", budgetRefused && receiptCount == 128 && boundedEvents.Count == 128);
    }
}
